use super::*;
use crate::hltb;
use gtk::{
    gdk::{self, Key},
    ResponseType,
};
use std::{os::unix::fs::PermissionsExt, time::{SystemTime, UNIX_EPOCH}};
type Result<T> = std::result::Result<T, String>;

fn startup() -> io::Result<bool> {
    let dir = glib::home_dir().join(".config/autostart");
    let path = dir.join("oyun-saat.desktop");
    if path.try_exists()? { fs::remove_file(path)?; return Ok(false) }
    fs::create_dir_all(dir)?;
    let exe = std::env::current_exe()?;
    let exe = exe.to_str().filter(|s| !s.contains(['\n', '\r'])).ok_or_else(||
        io::Error::other("Dosya yolu desteklenmiyor."))?;
    let mut escaped = String::new();
    for c in exe.chars() {
        if matches!(c,'\\'|'"'|'$'|'`') { escaped.push_str("\\\\") }
        if c == '%' { escaped.push('%') }
        if c == '\\' { escaped.push('\\') }
        escaped.push(c);
    }
    replace(&path,
        format!("[Desktop Entry]\nType=Application\nName=Oyun Saat\nExec=\"{escaped}\" --tray\nIcon={ID}\nX-GNOME-Autostart-enabled=true\n").as_bytes())?;
    Ok(true)
}

fn limited_file(path: &Path, max: u64) -> Result<Vec<u8>> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > max {
        return Err(format!("En fazla {} MB boyutunda bir dosya seç.",max>>20))
    }
    fs::read(path).map_err(|e| e.to_string())
}

impl App {
    fn layout(&self) -> Layout {
        Layout::new(self.area.width().max(MIN_W), self.area.height().max(MIN_H))
    }

    fn select(&self, i: usize) {
        let rows = (self.layout().list.h / ROW_H).max(1) as usize;
        let mut s = self.state.borrow_mut();
        s.index = i.min(s.store.games.len().saturating_sub(1));
        s.first = s.first.min(s.index).max((s.index + 1).saturating_sub(rows));
        self.area.queue_draw();
    }

    fn scroll(&self, delta: i32) {
        let mut s = self.state.borrow_mut();
        let limit = s.store.games.len().saturating_sub((self.layout().list.h / ROW_H) as usize);
        s.first = s.first.saturating_add_signed(delta as isize).min(limit);
        self.area.queue_draw();
    }

    pub(super) fn placement(&self) {
        if !self.window.is_visible() { return }
        let mut s = self.state.borrow_mut();
        let (w, h) = self.window.default_size();
        let rect = WindowRect {
            x: 0, y: 0, w: w.max(MIN_W), h: h.max(MIN_H), maximized: self.window.is_maximized(),
        };
        if s.store.window != Some(rect) {
            s.store.window = Some(rect);
            s.dirty = true;
        }
    }

    pub(super) fn bind(self: &Rc<Self>) {
        let a = self.clone();
        self.area.set_draw_func(move |_, cr, w, h| gfx::draw(cr, w, h, &a.state.borrow(),
            &mut a.images.borrow_mut()));
        let a = self.clone();
        self.area.connect_resize(move |_, _, _| { a.scroll(0); a.placement() });
        let a = self.clone();
        self.window.connect_maximized_notify(move |_| a.placement());
        let a = self.clone();
        self.window.connect_show(move |_| a.covers());
        let a = self.clone();
        self.window.connect_close_request(move |win| {
            a.placement();
            if a.tray.get() {
                win.set_visible(false);
                a.images.replace(Default::default());
                a.state.borrow_mut().save();
                a.notify("Oyun Saat arka planda açık",
                    "Oyun süreleri kaydedilmeye devam ediyor. Tamamen kapatmak için sistem tepsisinden Çıkış’ı seç.");
            } else { a.command(Quit) }
            glib::Propagation::Stop
        });
        let motion = gtk::EventControllerMotion::new();
        let a = self.clone();
        motion.connect_motion(move |_, x, y| {
            let day = a.layout().weekly_day_at(x as i32, y as i32);
            let mut s = a.state.borrow_mut();
            if s.hover != day { s.hover = day; a.area.queue_draw() }
        });
        let a = self.clone();
        motion.connect_leave(move |_| { a.state.borrow_mut().hover = None; a.area.queue_draw() });
        self.area.add_controller(motion);
        let click = gtk::GestureClick::new();
        click.set_button(0);
        let a = self.clone();
        click.connect_pressed(move |gesture, _, x, y| {
            a.area.grab_focus();
            let (x, y) = (x as i32, y as i32);
            let left = gesture.current_button() == 1;
            let right = gesture.current_button() == 3;
            let l = a.layout();
            let mut s = a.state.borrow_mut();
            s.focus = None;
            if gfx::hit(l.list, x, y) {
                if x >= l.list.right() - 10 && s.store.games.len() as i32 * ROW_H > l.list.h {
                    let target = (y - l.list.y) * s.store.games.len() as i32 / l.list.h;
                    drop(s);
                    a.select(target as usize);
                    return
                }
                let i = s.first + ((y - l.list.y) / ROW_H) as usize;
                if i < s.store.games.len() {
                    drop(s);
                    a.select(i);
                    if right { a.popup(x, y, true) }
                    return
                }
            } else if left {
                if let Some(d) = l.weekly_day_at(x, y) {
                    s.pinned = (s.pinned != Some(d)).then_some(d)
                }
                s.pressed = l.buttons.iter().position(|&r|
                    gfx::hit(r, x, y)).filter(|&i| s.enabled(BUTTONS[i].0));
                s.focus = s.pressed;
            } else if right { drop(s); a.popup(x, y, false); }
            a.area.queue_draw()
        });
        let a = self.clone();
        click.connect_released(move |_, _, x, y| {
            let pressed = a.state.borrow_mut().pressed.take();
            if let Some(i) = pressed.filter(|&i| gfx::hit(a.layout().buttons[i], x as i32, y as i32)) {
                a.command(BUTTONS[i].0)
            }
            a.area.queue_draw();
        });
        self.area.add_controller(click);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL
            | gtk::EventControllerScrollFlags::DISCRETE);
        let a = self.clone();
        scroll.connect_scroll(move |_, _, dy| { a.scroll(dy as i32); glib::Propagation::Stop });
        self.area.add_controller(scroll);
        let key = gtk::EventControllerKey::new();
        let a = self.clone();
        key.connect_key_pressed(move |_, k, _, mods| {
            let s = a.state.borrow();
            let (i, focus) = (s.index, s.focus);
            drop(s);
            let l = a.layout();
            match k {
                Key::Up => a.select(i.saturating_sub(1)), Key::Down => a.select(i + 1), Key::Page_Up =>
                    a.select(i.saturating_sub((l.list.h / ROW_H) as usize)),
                Key::Page_Down => a.select(i + (l.list.h / ROW_H) as usize), Key::Home => a.select(0),
                Key::End => a.select(usize::MAX), Key::Menu | Key::F10 =>
                    a.popup(l.list.x + 40, l.list.y + 30, a.state.borrow().selected().is_some()),
                Key::Tab | Key::ISO_Left_Tab => {
                    let mut s = a.state.borrow_mut();
                    let step = if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                        9
                    } else { 1 };
                    let mut n = focus.unwrap_or(9);
                    loop {
                        n = (n + step) % 10;
                        if n == 9 || s.enabled(BUTTONS[n].0) { break }
                    }
                    s.focus = (n < 9).then_some(n);
                    a.area.queue_draw()
                }
                Key::space | Key::Return => if let Some(j) = focus { a.command(BUTTONS[j].0) },
                Key::q if mods.contains(gdk::ModifierType::CONTROL_MASK) => a.command(Quit),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.area.add_controller(key);
    }

    fn popup(self: &Rc<Self>, x: i32, y: i32, row: bool) {
        let popup = gtk::Popover::new();
        popup.set_parent(&self.area);
        popup.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let actions: &[(Action, &str)] = if row {
            &[(Rename, "Adı değiştir…"), (Subtract, "Süreden çıkar…"), (Icon, "Simge seç…"),
                (Reset, "Varsayılan kapak"), (Link, "HLTB bağla…"), (Refresh, "HLTB'den süreyi yenile"),
                (Unlink, "HLTB bağlantısını kes"), (Site, "Siteyi aç")]
        } else { &tray::ITEMS };
        for &(action, label) in actions {
            if action == Unshare && !self.state.borrow().storage.active() { continue }
            let label = if action == Pause && self.state.borrow().paused {
                "Devam"
            } else { label };
            let item = gtk::Button::with_label(label);
            item.set_has_frame(false);
            item.set_sensitive(self.state.borrow().enabled(action));
            let a = self.clone();
            let p = popup.downgrade();
            item.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() { p.popdown() }
                a.command(action)
            });
            list.append(&item)
        }
        popup.set_child(Some(&list));
        popup.connect_closed(|p| p.unparent());
        popup.popup()
    }

    pub(super) fn info(&self, msg: &str) {
        self.show();
        gtk::AlertDialog::builder().message(msg).build().show(Some(&self.window))
    }
    async fn ask(&self, msg: &str, buttons: &[&str]) -> i32 {
        let cancel = buttons.len() as i32 - 1;
        gtk::AlertDialog::builder().message(msg).buttons(buttons).cancel_button(cancel).default_button(cancel).build().choose_future(Some(&self.window)).await.unwrap_or(cancel)
    }
    async fn choose(&self, title: &str, extension: Option<&str>) -> Option<PathBuf> {
        let dialog = gtk::FileDialog::builder().title(title).modal(true).build();
        if let Some(ext) = extension {
            let filter = gtk::FileFilter::new();
            filter.add_suffix(ext);
            filter.set_name(Some(ext));
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            dialog.set_filters(Some(&filters));
            dialog.set_default_filter(Some(&filter));
        }
        dialog.open_future(Some(&self.window)).await.ok()?.path()
    }
    // GtkDialog supplies a modal response future for custom content on GTK 4.
    #[allow(deprecated)]
    async fn edit(&self, index: usize, subtract: bool) -> Option<String> {
        let (title, prompt, ok) = if subtract {
            ("Süreden çıkar", "Çıkarılacak süreyi dakika olarak gir.", "Çıkar")
        } else {
            ("Oyun adını değiştir", "Görünen ad (boş bırakırsan dosya adı kullanılır)", "Kaydet")
        };
        let dialog =
            gtk::Dialog::builder().modal(true).title(title).transient_for(&self.window).default_width(400).build();
        let label = gtk::Label::new(Some(prompt));
        let entry = gtk::Entry::builder().max_length(120).activates_default(true).build();
        if !subtract {
            entry.set_text(self.state.borrow().store.games[index].name())
        }
        let area = dialog.content_area();
        area.set_spacing(10);
        area.set_margin_top(14);
        area.set_margin_bottom(14);
        area.set_margin_start(14);
        area.set_margin_end(14);
        area.append(&label);
        area.append(&entry);
        dialog.add_buttons(&[("İptal", ResponseType::Cancel), (ok, ResponseType::Accept)]);
        dialog.set_default_response(ResponseType::Accept);
        let result = loop {
            entry.grab_focus();
            entry.select_region(0, -1);
            if dialog.run_future().await != ResponseType::Accept {
                break None
            }
            let value = entry.text().trim().to_string();
            if !subtract || value.bytes().all(|b| b.is_ascii_digit()) && value.bytes().any(|b| b != b'0') {
                break Some(value)
            }
            label.set_text("Dakika için sıfırdan büyük bir tam sayı gir.")
        };
        dialog.close();
        result
    }

    pub(super) fn command(self: &Rc<Self>, action: Action) {
        if action == Open { self.show(); return }
        if self.modal.get() || self.state.borrow().quit_after_sync { return }
        if !self.state.borrow().enabled(action) {
            self.info("Listeden uygun bir oyun seç. HowLongToBeat işlemi sürüyorsa bitmesini bekle.");
            return
        }
        self.modal.set(true);
        let a = self.clone();
        glib::spawn_future_local(async move {
            if let Err(e) = a.handle(action).await {
                a.state.borrow_mut().message = e.clone();
                a.info(&e)
            }
            a.modal.set(false);
            a.area.queue_draw();
            a.covers();
        });
    }
    async fn handle(self: &Rc<Self>, action: Action) -> Result<()> {
        let index = self.state.borrow().index;
        match action {
            Add => {
                let Some(path) = self.choose("Oyunun çalıştırılabilir dosyasını seç",
                    None).await else { return Ok(()) };
                let path = path.canonicalize().map_err(|e| e.to_string())?;
                let exe = path.to_str().ok_or("Dosya yolu desteklenmiyor.")?;
                if !path.is_file() || (!tracking::is_exe(exe) && path.metadata().map_err(|e|
                    e.to_string())?.permissions().mode() & 0o111 == 0) {
                    return Err("Çalıştırılabilir bir Linux dosyası veya .exe seç.".into())
                }
                if self.state.borrow().store.games.iter().any(|g| g.locations().any(|p| tracking::same(p, exe))) {
                    self.state.borrow_mut().message = "Bu oyun zaten listede.".into();
                    return Ok(())
                }
                let candidate = self.state.borrow().store.path_candidate(exe);
                if let Some(i) = candidate {
                    let question = format!("Bu dosya {} oyununun Linux yolu olarak eklensin mi?", self.state.borrow().store.games[i].name());
                    match self.ask(&question, &["Evet", "Hayır", "İptal"]).await {
                        0 => {
                            let mut s = self.state.borrow_mut();
                            s.store.games[i].add_path(exe);
                            s.changed("Linux yolu eklendi.");
                            drop(s);
                            self.images.replace(Default::default());
                            self.select(i);
                            return Ok(())
                        }
                        1 => (),
                        _ => return Ok(()),
                    }
                }
                let mut s = self.state.borrow_mut();
                let last = s.store.games.len();
                s.store.games.push(Game { exe:exe.into(), ..Default::default() });
                s.changed("Oyun eklendi. Mevcut kısayolundan açabilirsin.");
                drop(s);
                self.select(last)
            }
            Rename | Subtract => {
                let Some(value) = self.edit(index, action == Subtract).await else { return Ok(()) };
                if action == Rename {
                    let mut s = self.state.borrow_mut();
                    let g = &mut s.store.games[index];
                    g.display_name = (!value.is_empty() && value != g.file_name()).then_some(value);
                    s.changed("Oyun adı güncellendi.");
                } else {
                    self.sample();
                    let mut s = self.state.borrow_mut();
                    let g = &mut s.store.games[index];
                    let removed =
                        g.subtract_ms(value.trim_start_matches('0').parse::<u64>().unwrap_or(u64::MAX).saturating_mul(60000));
                    let send = removed > 0 && g.hltb.is_some();
                    let suffix = if send && s.running() {
                        " HLTB'ye oyunlar kapanınca gönderilecek."
                    } else { "" };
                    if s.changed(&format!("Oyun süresinden {} çıkarıldı.{suffix}",model::format_ms(removed)))
                    && send && !s.running() {
                        drop(s);
                        self.sync(true)
                    }
                }
            }
            Icon | Reset => {
                let dir = self.state.borrow().storage.assets().join("icons");
                let file = if action == Icon {
                    let Some(path) = self.choose("PNG görseli",
                        Some("png")).await else { return Ok(()) };
                    let bytes = limited_file(&path, model::MAX_CUSTOM_ICON_BYTES as u64)?;
                    model::validate_png(&bytes)?;
                    gfx::decode(bytes.clone(), 48, true).ok_or("PNG görseli çözülemedi.")?;
                    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
                    let name = model::unique_icon_filename(index, stamp, &bytes);
                    if !dir.is_dir() { fs::create_dir(&dir).map_err(|e|e.to_string())? }
                    replace(&dir.join(&name),&bytes).map_err(|e|e.to_string())?;
                    Some(name)
                } else { None };
                let mut s = self.state.borrow_mut();
                let old = std::mem::replace(&mut s.store.games[index].custom_icon, file);
                if s.changed(if action == Icon {
                    "Özel oyun simgesi kaydedildi."
                } else { "Varsayılan kapak geri yüklendi." }) {
                    if let Some(old) = old.filter(|n| !s.storage.active() && model::is_safe_icon_filename(n) &&
                        !s.store.games.iter().any(|g| g.custom_icon.as_ref() == Some(n))) {
                        let _ = fs::remove_file(dir.join(old));
                    }
                }
                self.images.replace(Default::default());
            }
            Pause => {
                self.sample();
                let mut s = self.state.borrow_mut();
                s.paused = s.running() && !s.paused;
                drop(s);
                tray::update(self);
            }
            Sync => { self.sample(); self.sync(true) }
            Site => gio::AppInfo::launch_default_for_uri(network::SITE,
                gio::AppLaunchContext::NONE).map_err(|e| e.to_string())?,
            Share | Unshare => {
                self.show();
                let plan = if action == Share {
                    let dialog = gtk::FileDialog::builder().title("Ortak kayıt klasörü").modal(true).build();
                    let Some(dir) = dialog.select_folder_future(Some(&self.window)).await.ok().and_then(|f| f.path()) else { return Ok(()) };
                    let plan = {
                        let s = self.state.borrow();
                        s.storage.plan(&s.store, dir).map_err(|e| e.to_string())?
                    };
                    if self.ask(&plan.question, &["Evet","Hayır"]).await != 0 { return Ok(()) }
                    Some(plan)
                } else { None };
                {
                    let mut s = self.state.borrow_mut();
                    if !s.save() { return Err(s.message.clone()) }
                    let State { storage, store, .. } = &mut *s;
                    if let Some(plan) = plan {
                        storage.enable(store, plan)
                    } else { storage.disable(store) }.map_err(|e|format!("Ortak kayıt ayarı değiştirilemedi. {e}"))?;
                    s.attempted.clear();
                    s.message = "Kayıt klasörü güncellendi.".into();
                }
                self.images.replace(Default::default());
                self.window.set_title(Some(&self.state.borrow().storage.title(TITLE)));
                tray::update(self);
            }
            Startup => {
                let enabled = startup().map_err(|e| e.to_string())?;
                self.info(if enabled {
                    "Başlangıçta çalıştırma açıldı."
                } else { "Başlangıçta çalıştırma kapatıldı." })
            }
            Quit => self.quit().await,
            Link | Har | Refresh | Unlink => {
                self.state.borrow_mut().linking = true;
                let result = self.connection(action, index).await;
                self.state.borrow_mut().linking = false;
                result?;
            }
            Open => self.show(),
        }
        Ok(())
    }
    async fn connection(&self, action: Action, index: usize) -> Result<()> {
        let dir = self.state.borrow().dir.clone();
        let (mut link, title, cookie) = match action {
            Unlink => {
                if self.ask("Seçili oyunun HowLongToBeat bağlantısı kesilsin mi? Yerel süre korunur.",
                    &["Evet", "Hayır"]).await == 0 {
                    let mut s = self.state.borrow_mut();
                    s.store.games[index].hltb = None;
                    s.changed("HowLongToBeat bağlantısı kaldırıldı.");
                    self.images.replace(Default::default());
                }
                return Ok(())
            }
            Refresh => {
                self.sample();
                let link = {
                    let s = self.state.borrow();
                    let game = &s.store.games[index];
                    if game.running {
                        return Err("Süreyi yenilemek için oyunu kapat.".into())
                    }
                    game.hltb.clone().ok_or("Oyun bağlı değil.")?
                };
                self.state.borrow_mut().message = "HLTB süresi okunuyor…".into();
                self.area.queue_draw();
                let seconds = gio::spawn_blocking(move ||
                    network::Session::open(&network::load_cookie(&dir)?)?.read_progress(&link)).await.map_err(|_|
                    "Süre okunamadı.")??;
                self.sample();
                let mut s = self.state.borrow_mut();
                let g = &mut s.store.games[index];
                if g.running {
                    return Err("Süreyi yenilemek için oyunu kapat.".into())
                }
                if let Some(l) = &mut g.hltb {
                    l.rebase(seconds, g.played_ms)
                }
                s.retry_at = 0;
                s.changed(&format!("HLTB süresi yenilendi. {}",model::format_hms(seconds)));
                return Ok(())
            }
            Har => {
                let Some(path) = self.choose("HowLongToBeat ağ kaydı",
                    Some("har")).await else { return Ok(()) };
                let played = self.state.borrow().store.games[index].played_ms;
                let (link, cookie) = gio::spawn_blocking(move || -> Result<_> {
                    let har = serde_json::from_slice(&limited_file(&path,
                        64 << 20)?).map_err(|e| e.to_string())?;
                    Ok(hltb::read_exchange(&har, played)?)
                }).await.map_err(|_| "HAR okunamadı.")??;
                (link, "Profil kaydı".into(), cookie)
            }
            _ => {
                let Some((id, cookie)) = browser::choose(&self.window, &dir).await? else { return Ok(()) };
                self.state.borrow_mut().message = "HowLongToBeat kaydı doğrulanıyor…".into();
                self.area.queue_draw();
                gio::spawn_blocking(move || -> Result<_> {
                    let (link, title) = network::Session::open(&cookie)?.link(id)?;
                    Ok((link, title, cookie))
                }).await.map_err(|_| "Kayıt doğrulanamadı.")??
            }
        };
        let msg =
            format!("Oyun Saat: {}\nHowLongToBeat: {title} (#{}), {}\n\nBu oyunlar eşleştirilsin mi?",self.state.borrow().store.games[index].name(),link.record_id,model::format_hms(link.base_seconds));
        if self.ask(&msg, &["Evet", "Hayır"]).await != 0 {
            self.state.borrow_mut().message = "Takip açık".into();
            return Ok(())
        }
        let mut s = self.state.borrow_mut();
        for (i, g) in s.store.games.iter().enumerate() {
            if index == i { continue }
            if let Some(old) = &g.hltb {
                if old.record_id == link.record_id {
                    return Err("Bu profil kaydı başka bir oyun için kullanılıyor.".into())
                }
                if old.user_id != link.user_id {
                    return Err("Diğer oyunlar başka bir HowLongToBeat hesabına bağlı.".into())
                }
            }
        }
        network::save_cookie(&dir, &cookie)?;
        s.attempted.remove(&link.game_id);
        let g = &mut s.store.games[index];
        link.local_at_link_ms = g.played_ms;
        if !g.hltb.as_ref().is_some_and(|old| old.record_id == link.record_id &&
            old.user_id == link.user_id && old.game_id == link.game_id) {
            g.hltb = Some(link)
        }
        s.retry_at = 0;
        s.changed("HowLongToBeat bağlantısı kaydedildi.");
        self.images.replace(Default::default());
        Ok(())
    }
    async fn quit(self: &Rc<Self>) {
        self.sample();
        let pending = {
            let mut s = self.state.borrow_mut();
            s.quitting = true;
            s.syncing || s.pending() && network::has_cookie(&s.dir)
        };
        let answer = if pending {
            self.ask("HowLongToBeat'e gönderilmeyi bekleyen süre var. Gönderip kapatalım mı? Hayır seçersen süre burada kalır ve sonra gönderilir.",
                &["Evet", "Hayır", "İptal"]).await
        } else { 1 };
        self.state.borrow_mut().quitting = false;
        match answer {
            0 => {
                self.sync(true);
                let mut s = self.state.borrow_mut();
                if s.syncing {
                    s.quit_after_sync = true;
                    s.message = "HLTB'ye gönderiliyor, bitince kapanacak…".into()
                } else if !s.pending() {
                    drop(s);
                    self.finish()
                } else {
                    let msg = s.message.clone();
                    drop(s);
                    self.info(&msg)
                }
            }
            1 => self.finish(),
            _ => (),
        }
    }

    pub(super) fn finish(&self) {
        self.placement();
        self.sample();
        if self.state.borrow_mut().save() {
            if let Some(app) = self.window.application() { app.quit() }
        } else {
            self.info("Süreler diske yazılamadı. Uygulama açık bırakıldı.")
        }
    }
}
