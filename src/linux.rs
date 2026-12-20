mod browser;
mod gfx;
mod icons;
mod network;
mod tracking;
mod tray;
mod ui;
mod updater;

use crate::{
    layout::*, model::{self, Game, Store, Link as HltbLink, WindowRect},
};
use gtk4::{self as gtk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet, fs, io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc, time::Duration,
};

const ID: &str = "io.github.ssahisn7.OyunSaat";
const TITLE: &str = concat!("Oyun Saat ",env!("APP_VERSION"));
const POLL: u64 = 3000;
const CHECKPOINT: u64 = 30000;
const SEND_DELAY: u64 = 600000;
const RETRY: u64 = 300000;
#[derive(Clone,Copy,PartialEq,Eq)]
enum Action {
    CheckUpdate, AutoUpdate, InstallUpdate,
    Open,
    Add,
    AddPath,
    Combine,
    Paths,
    Rename,
    Icon,
    Link,
    Sync,
    Unlink,
    Site,
    Reset,
    Pause,
    Subtract,
    Refresh,
    Startup,
    Share,
    Unshare,
    Har,
    Quit,
}
use Action::*;
const BUTTONS: [(Action, &str); 9] = [(Add, "+ Oyun ekle"), (Rename, "Adı değiştir"),
    (Icon, "Simge seç…"), (Link, "HLTB bağla"), (Sync, "Gönder"), (Unlink, "Bağlantıyı kes"), (Site, "Siteyi aç"),
    (Reset, "Varsayılan kapak"), (Pause, "Duraklat")];

fn now() -> u64 { glib::monotonic_time() as u64 / 1000 }

fn today() -> model::LocalDay {
    let d = glib::DateTime::now_local().expect("Yerel saat");
    model::LocalDay::from_ymd(d.year(), d.month(), d.day_of_month())
}

pub(crate) fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", glib::uuid_string_random()));
    let mut file = fs::File::options().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        fs::File::open(path.parent().unwrap())?.sync_all()
    })();
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result
}

struct State {
    updates: crate::update::State,
    dir: PathBuf,
    store: Store,
    storage: crate::storage::Storage,
    index: usize,
    first: usize,
    hover: Option<usize>,
    pinned: Option<usize>,
    focus: Option<usize>,
    pressed: Option<usize>,
    input: tracking::Input,
    activity: model::InputActivity,
    paused: bool,
    last: u64,
    saved: u64,
    dirty: bool,
    send_after: u64,
    retry_at: u64,
    syncing: bool,
    linking: bool,
    quitting: bool,
    quit_after_sync: bool,
    message: String,
    fetching: bool,
    attempted: HashSet<u64>,
}

impl State {
    fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        let (storage, store) = crate::storage::Storage::open(&dir, replace, now())?;
        let t = now();
        Ok(Self {
            updates: crate::update::State::new(t), dir, store, storage, index: 0, first: 0, hover: None, pinned: None, focus: None, pressed: None,
            input: Default::default(), activity: Default::default(), paused: false, last: t, saved: t,
            dirty: false, send_after: t + SEND_DELAY, retry_at: 0, syncing: false, linking: false,
            quitting: false, quit_after_sync: false, message: "Takip açık".into(), fetching: false,
            attempted: HashSet::new(),
        })
    }

    fn save(&mut self) -> bool {
        if !self.dirty && !self.storage.due(now()) { return true }
        match self.storage.save(&mut self.store, now()) {
            Ok(()) => {
                self.index = self.index.min(self.store.games.len().saturating_sub(1));
                self.first = self.first.min(self.store.games.len().saturating_sub(1));
                self.saved = now();
                self.dirty = false;
                true
            }
            Err(e) => {
                self.message = format!("Yerel kayıt yazılamadı. {e}");
                false
            }
        }
    }

    fn changed(&mut self, msg: &str) -> bool {
        self.dirty = true;
        self.message = msg.into();
        self.save()
    }

    fn selected(&self) -> Option<&Game> { self.store.games.get(self.index) }

    fn running(&self) -> bool { self.store.games.iter().any(|g| g.running) }

    fn status(&self) -> Option<&'static str> {
        if self.paused {
            Some("Duraklatıldı")
        } else if self.activity.afk {
            Some("AFK — süre sayılmıyor")
        } else { None }
    }

    fn pending(&self) -> bool {
        self.store.games.iter().any(|g| g.hltb.as_ref().is_some_and(|l| l.needs_sync(g.played_ms)))
    }

    fn busy(&self) -> bool { self.syncing || self.linking }

    fn activity(&self) -> String {
        let t = now();
        if !self.busy() && !self.running() && t < self.send_after &&
            self.pending() && network::has_cookie(&self.dir) && !self.message.starts_with("Yerel kayıt") {
            format!("HLTB'ye {} dk sonra gönderilecek",(self.send_after-t).div_ceil(60000))
        } else { self.message.clone() }
    }

    fn enabled(&self, a: Action) -> bool {
        let game = self.selected();
        match a {
            Pause => self.running(),
            Reset => game.is_some_and(|g| g.custom_icon.is_some()),
            Refresh | Unlink => !self.busy() && game.is_some_and(|g|
                g.hltb.is_some() && (a == Unlink || !g.running)),
            Har | Action::Link => game.is_some() && !self.busy(),
            Share => !self.busy(),
            Unshare => !self.busy() && self.storage.active(),
            Sync => !self.busy(),
            Combine => game.is_some() && !self.busy() && self.store.games.len() > 1,
            Rename | Icon | Subtract | AddPath | Paths => game.is_some(),
            _ => true,
        }
    }

    fn observe(&mut self, t: u64, tick: u64, last: u64,
        found: Option<&HashSet<usize>>, day: model::LocalDay) -> Vec<(&'static str, String)> {
        let elapsed = t.saturating_sub(self.last).min(POLL + 1000);
        self.last = t;
        let input = self.activity.sample(tick, last, if self.paused { 0 } else { elapsed });
        let was_running = self.running();
        let mut notices = vec![];
        let mut closed = false;
        for (index, g) in self.store.games.iter_mut().enumerate() {
            let before = g.played_ms;
            let running = g.running;
            if input.new_input { g.unverified_ms = 0 }
            if input.entered_afk { g.retract_unverified(); }
            if let Some(found) = found {
                closed |=
                g.observe(found.contains(&index), input.counted_ms, input.unverified_ms, day);
            }
            if !running && g.running {
                notices.push(("Kayıt başladı", format!("{} açıldı, süre kaydediliyor.",g.name())))
            }
            if running && !g.running {
                let more = if g.hltb.is_some() {
                    "\nHLTB'ye 10 dakika sonra gönderilecek."
                } else { "" };
                notices.push(("Oyun kapandı, süre kaydedildi",
                    format!("{}: bu oturum {}, toplam {}.{more}",g.name(),model::format_ms(g.session_ms),model::format_hours_minutes(g.played_ms))));
            }
            self.dirty |= before != g.played_ms;
        }
        if found.is_some() && !self.running() {
            self.paused = false;
            if was_running { self.send_after = t + SEND_DELAY }
        }
        if self.storage.due(t) || closed || input.entered_afk || t.saturating_sub(self.saved) >= CHECKPOINT {
            self.save();
        }
        notices
    }

    fn queue(&mut self, t: u64, force: bool) -> Vec<(HltbLink, u64)> {
        if self.updates.installing || self.busy() || (!force && (t < self.retry_at || t < self.send_after || self.running()
            || self.quitting)) {
            return vec![]
        }
        if !self.pending() {
            if force {
                self.message = "Gönderilmeyi bekleyen bağlı oyun yok.".into()
            }
            return vec![]
        }
        if !network::has_cookie(&self.dir) {
            if force {
                self.message = "HowLongToBeat oturumu kapalı. Önce hesabına giriş yap.".into()
            }
            return vec![]
        }
        if self.storage.active() {
            self.dirty = true;
            if !self.save() { return vec![] }
        }
        let mut jobs = vec![];
        for game in &mut self.store.games {
            if let Some(link) = &mut game.hltb {
                if let Some(seconds) = link.queue_sync(game.played_ms) {
                    jobs.push((link.clone(), seconds));
                }
            }
        }
        if !self.changed("HowLongToBeat güncelleniyor…") { return vec![] }
        self.syncing = true;
        self.retry_at = t + RETRY;
        jobs
    }
}

struct App {
    application: glib::WeakRef<gtk::Application>,
    _hold: gio::ApplicationHoldGuard,
    window: glib::WeakRef<gtk::ApplicationWindow>,
    area: glib::WeakRef<gtk::DrawingArea>,
    state: RefCell<State>,
    images: RefCell<gfx::Images>,
    bus: Option<gio::DBusConnection>,
    tray: Cell<bool>,
    revision: Cell<u32>,
    modal: Cell<bool>,
}

impl App {
    fn show(self: &Rc<Self>) {
        if let Some(window) = self.window.upgrade() {
            window.present();
            return
        }
        let Some(gtkapp) = self.application.upgrade() else { return };
        let area =
            gtk::DrawingArea::builder().focusable(true).width_request(MIN_W).height_request(MIN_H).build();
        let window = gtk::ApplicationWindow::builder().application(&gtkapp).title(self.state.borrow().storage.title(TITLE)).child(&area).build();
        let mut rect = self.state.borrow().store.window.unwrap_or(WindowRect {
            x: 0, y: 0, w: CLIENT_W, h: CLIENT_H, maximized: false,
        });
        if let Some(monitor) = WidgetExt::display(&window).monitors().item(0).and_then(|m|
            m.downcast::<gtk::gdk::Monitor>().ok()) {
            let g = monitor.geometry();
            rect = rect.clamp_to_work_area((0, 0, g.width(), g.height()), (MIN_W, MIN_H));
        }
        window.set_default_size(rect.w, rect.h);
        if rect.maximized { window.maximize() }
        self.window.set(Some(&window));
        self.area.set(Some(&area));
        self.bind(&window, &area);
        window.present();
    }

    fn redraw(&self) {
        if let Some(area) = self.area.upgrade() { area.queue_draw() }
    }

    fn notify(&self, title: &str, text: &str) {
        if self.window.upgrade().is_some_and(|w| w.is_active()) { return }
        if let Some(bus) = &self.bus {
            let hints = std::collections::HashMap::<String, glib::Variant>::new();
            let args = ("Oyun Saat", 0u32, ID, title, glib::markup_escape_text(text).as_str(),
                Vec::<String>::new(), hints, -1i32).to_variant();
            bus.call(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications", "Notify", Some(&args), None,
                gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_| {});
        }
    }

    fn sample(&self) {
        let mut s = self.state.borrow_mut();
        let running = s.running();
        let t = now();
        let (tick, last) = s.input.read(self.bus.as_ref());
        let found = if s.store.games.is_empty() {
            None
        } else { tracking::running(&s.store.games).ok() };
        let notices = s.observe(t, tick, last, found.as_ref(), today());
        if std::mem::take(&mut s.storage.invalidate_images) {
            self.images.replace(Default::default());
            s.attempted.clear();
        }
        let title = s.storage.title(TITLE);
        let changed = running != s.running();
        drop(s);
        if let Some(window) = self.window.upgrade() {
            if window.title().as_deref() != Some(&title) { window.set_title(Some(&title)) }
        }
        if changed { tray::update(self) }
        for (title, msg) in notices { self.notify(title, &msg); }
    }

    fn sync(self: &Rc<Self>, force: bool) {
        let jobs = self.state.borrow_mut().queue(now(), force);
        if jobs.is_empty() { return }
        let dir = self.state.borrow().dir.clone();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let results = gio::spawn_blocking(move || {
                let session = network::load_cookie(&dir).and_then(|c| network::Session::open(&c)).and_then(|s|
                    Ok((s.profile()?, s)));
                jobs.into_iter().map(|(link, seconds)| {
                    let result = match &session {
                        Ok((id, session)) if *id == link.user_id => session.update(&link, seconds),
                        Ok(_) => Err("HowLongToBeat hesabı eşleşmiyor.".into()),
                        Err(e) => Err(e.clone()),
                    };
                    (link.record_id, link.user_id, seconds, result)
                }).collect::<Vec<_>>()
            }).await;
            let mut s = app.state.borrow_mut();
            s.syncing = false;
            let mut sent = vec![];
            let mut error = results.is_err().then(|| "Gönderim kesildi.".to_string());
            for (record, user, seconds, result) in results.unwrap_or_default() {
                if let Err(e) = result { error = Some(e); continue }
                if let Some(game) = s.store.games.iter_mut().find(|g| g.hltb.as_ref().is_some_and(|l|
                    l.record_id == record && l.user_id == user)) {
                    let name = game.name().to_owned();
                    let link = game.hltb.as_mut().unwrap();
                    if link.confirmed_seconds != seconds {
                        sent.push(format!("{name}: {}",model::format_hms(seconds)))
                    }
                    link.confirm_sync(seconds);
                    s.dirty = true;
                }
            }
            if error.is_none() { s.retry_at = 0; }
            s.message = error.clone().unwrap_or_else(|| "HowLongToBeat süreleri güncellendi.".into());
            if !s.save() { error = Some(s.message.clone()) }
            let quit = std::mem::take(&mut s.quit_after_sync);
            drop(s);
            app.redraw();
            if quit {
                if let Some(msg) = error {
                    app.info(&format!("HowLongToBeat'e gönderilemedi. {msg}\nUygulama açık kalıyor, süre bu bilgisayarda duruyor."));
                } else { app.finish(); }
            } else if !force {
                if let Some(e) = error {
                    app.notify("HLTB'ye gönderilemedi", &e)
                } else if !sent.is_empty() {
                    app.notify("HLTB'ye gönderildi", &sent.join("\n"))
                }
            }
        });
    }

    fn covers(self: &Rc<Self>) {
        let mut s = self.state.borrow_mut();
        if s.storage.offline || s.fetching || self.window.upgrade().is_none() { return }
        let Some((id, record, url)) = s.store.games.iter().filter_map(|g| g.hltb.as_ref()).find(|l|
            l.game_id > 0 && !s.attempted.contains(&l.game_id) &&
            !s.storage.assets().join(format!("covers/{}.png",l.game_id)).is_file()).map(|l| (l.game_id, l.record_id,
            l.cover_image.clone())) else { return };
        s.attempted.insert(id);
        s.fetching = true;
        let assets = s.storage.assets().to_owned();
        let dir = s.dir.clone();
        let app = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let (data, url) = network::fetch_cover(&dir, id, record, url.as_deref()).ok()?;
                let png = gfx::decode(data, 96, false)?.save_to_bufferv("png", &[]).ok()?;
                if !assets.join("covers").is_dir() { fs::create_dir(assets.join("covers")).ok()?; }
                replace(&assets.join(format!("covers/{id}.png")), &png).ok()?;
                Some(url)
            }).await;
            let mut s = app.state.borrow_mut();
            s.fetching = false;
            if let Ok(Some(url)) = result {
                for l in s.store.games.iter_mut().filter_map(|g|
                    g.hltb.as_mut()).filter(|l| l.game_id == id) {
                    l.cover_image = Some(url.clone())
                }
                s.dirty = true;
                s.save();
                app.images.replace(Default::default());
                app.redraw();
            }
            drop(s);
            app.covers();
        });
    }
}

fn generation(version: &str) -> u32 {
    crate::update::version_number(version) as u32
}

fn takeover(bus: &gio::DBusConnection) -> bool {
    let call = |method: &str| bus.call_sync(Some(ID), "/OyunSaat", ID, method, None, None,
        gio::DBusCallFlags::NO_AUTO_START, 1000, gio::Cancellable::NONE);
    if std::env::args_os().any(|a| a=="--after-update") {
        for _ in 0..100 {
            if call("Generation").is_err() { return true }
            std::thread::sleep(Duration::from_millis(100));
        }
        return false
    }
    let Ok(reply) = call("Generation") else { return true };
    if reply.get::<(u32,)>().is_none_or(|v| v.0 >= generation(env!("APP_VERSION"))) {
        return true
    }
    let ctx = glib::MainContext::default();
    let ask =
        gtk::AlertDialog::builder().message("Oyun Saat’in eski sürümü açık. Süreleri kaydedip eski sürümü kapatalım ve yeni sürümü açalım mı?").buttons(["Evet",
        "Hayır"]).default_button(1).cancel_button(1).build();
    if ctx.block_on(ask.choose_future(gtk::Window::NONE)) != Ok(0) {
        return false
    }
    if call("Quit").is_ok() {
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            let owner = bus.call_sync(Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some(&(ID,).to_variant()), None,
                gio::DBusCallFlags::NONE, 500, gio::Cancellable::NONE);
            if owner.is_ok_and(|v| v.get::<(bool,)>() == Some((false,))) {
                return true
            }
        }
    }
    let _ =
        ctx.block_on(gtk::AlertDialog::builder().message("Eski Oyun Saat henüz kapanmadı. Sistem tepsisinden Çıkış yapıp tekrar aç.").build().choose_future(gtk::Window::NONE));
    false
}

pub fn run() {
    // Before GTK, GLib or worker threads can read the process environment.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    glib::set_application_name("Oyun Saat");
    if let Err(e) = gtk::init() { eprintln!("GTK açılamadı. {e}"); return }
    if std::env::args_os().nth(1).is_some_and(|a| a == browser::HELPER) {
        if let Err(e) = browser::helper() { eprintln!("Giriş penceresi açılamadı. {e}") }
        return
    }
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        if !takeover(&bus) { return }
    }
    let app = gtk::Application::builder().application_id(ID).register_session(true).build();
    let hidden = std::env::args_os().any(|v| v == "--tray");
    let current = std::cell::OnceCell::<Rc<App>>::new();
    app.connect_activate(move |gtkapp| {
        if let Some(app) = current.get() {
            app.show();
            return
        }
        let state = match State::open(glib::home_dir().join(".local/share/oyun-saat")) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("Oyun Saat verileri açılamadı. {e}");
                eprintln!("{msg}");
                let guard = gtkapp.hold();
                gtk::AlertDialog::builder().message(msg).build().choose(gtk::Window::NONE,
                    gio::Cancellable::NONE, move |_| drop(guard));
                return
            }
        };
        gtk::Window::set_default_icon_name(ID);
        let app = Rc::new(App {
            application: gtkapp.downgrade(), _hold: gtkapp.hold(),
            window: Default::default(), area: Default::default(), bus: gtkapp.dbus_connection(), state: RefCell::new(state),
            images: Default::default(), tray: Cell::new(false), revision: Cell::new(1),
            modal: Cell::new(false),
        });
        let _ = current.set(app.clone());
        tray::register(&app, hidden);
        if app.state.borrow().storage.offline {
            let warning = app.state.borrow().storage.warning();
            app.info(warning)
        }
        let logout = app.clone();
        gtkapp.connect_query_end(move |_| {
            logout.placement();
            logout.sample();
            logout.state.borrow_mut().save();
        });
        let end = app.clone();
        gtkapp.connect_shutdown(move |_| { end.sample(); end.state.borrow_mut().save(); });
        let stop = app.clone();
        glib::unix_signal_add_local_once(15, move || stop.finish());
        glib::timeout_add_local(Duration::from_millis(POLL), move || {
            app.sample();
            app.update_poll();
            if !app.modal.get() { app.sync(false) }
            if app.window.upgrade().is_some() {
                app.redraw();
                app.covers();
            }
            glib::ControlFlow::Continue
        });
    });
    app.run_with_args(&["oyun-saat"]);
}

#[cfg(test)]
mod tests;
