mod browser;
mod dialog;
mod gfx;
mod network;
mod updater;

use crate::{hltb, model::{self, Game, Link, Store, WindowRect}};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{mpsc::{self, Receiver}, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, ScreenToClient, PAINTSTRUCT,
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::{Diagnostics::ToolHelp::*, LibraryLoader::GetModuleHandleW, Registry::*,
        SystemInformation::{GetLocalTime, GetTickCount64},
        WindowsProgramming::QueryUnbiasedInterruptTime, Threading::*},
    Storage::FileSystem::*,
    UI::{
        Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODT_BUTTON, ODT_LISTBOX, WM_MOUSELEAVE},
        Controls::Dialogs::*,
        Input::{
            KeyboardAndMouse::{EnableWindow, GetLastInputInfo, IsWindowEnabled, LASTINPUTINFO,
                TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
            XboxController::{XInputGetState, XINPUT_GAMEPAD, XINPUT_STATE},
        },
        Shell::*,
        WindowsAndMessaging::*,
    },
};

const TITLE: &str = concat!("Oyun Saat ", env!("APP_VERSION"));
const CLASS: &str = "OyunSaat.Main";
const TRAY: u32 = WM_APP + 1;
const WM_APP_COVER_READY: u32 = WM_APP + 2;
const INSTANCE_VERSION: u32 = WM_APP + 40;
/// Answer to INSTANCE_VERSION, derived from the app version (0.3.7.1 → 30071) so every
/// release outranks older ones without a manual bump. Releases up to 0.3.3 answered 4–6,
/// 0.3.4–0.3.7 answered 3004–3007; every new number is larger than those.
const INSTANCE_GENERATION: usize = version_number(env!("APP_VERSION"));

use crate::update::version_number;

// Checked at compile time: new versions must outrank every released generation (≤ 3007).
const _: () = assert!(version_number("0.3.7") == 30_070 && version_number("0.3.7.1") == 30_071
    && version_number("1.12.0") == 10_120_000 && INSTANCE_GENERATION > 3_007);
const OPEN: usize = 100;
pub(super) const ADD: usize = 101;
const LINK: usize = 102;
const SYNC: usize = 103;
const STARTUP: usize = 104;
const QUIT: usize = 105;
const SITE: usize = 106;
const UNLINK: usize = 107;
const RENAME: usize = 108;
const LINK_HAR: usize = 109;
const SET_ICON: usize = 110;
const RESET_ICON: usize = 111;
const PAUSE: usize = 112;
const SUBTRACT_TIME: usize = 113;
const REFRESH_HLTB: usize = 114;
const SHARE: usize = 115;
const UNSHARE: usize = 116;
const ADD_PATH: usize = 117;
const MERGE_GAME: usize = 118;
const SHOW_PATHS: usize = 119;
const LIST_ID: usize = 200;
const WINDOW_STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
const BUTTONS: [(usize, &str); 9] = [
    (ADD, "+ Oyun ekle"), (RENAME, "Adı değiştir"), (SET_ICON, "Simge seç…"),
    (LINK, "HLTB bağla"), (SYNC, "Gönder"), (UNLINK, "Bağlantıyı kes"),
    (SITE, "Siteyi aç"), (RESET_ICON, "Varsayılan kapak"), (PAUSE, "Duraklat"),
];
const BROWSER_PROFILE: &str = "hltb-browser";
const POLL_MS: u32 = 3_000;
const CHECKPOINT_MS: u64 = 30_000;
const RETRY_MS: u64 = 300_000;
const SEND_DELAY_MS: u64 = 600_000;

static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

struct App {
    updates: crate::update::State,
    store: Store,
    storage: crate::storage::Storage,
    dir: PathBuf,
    window: HWND,
    list: HWND,
    reset_btn: HWND,
    pause_btn: HWND,
    started: u64,
    saved: u64,
    retry_at: u64,
    send_after: u64,
    input_reader: InputReader,
    input: model::InputActivity,
    paused: bool,
    week_hover: Option<usize>,
    /// Tray balloons (title, text) shown after the App borrow ends.
    notices: Vec<(String, String)>,
    sync_auto: bool,
    sync_error: Option<String>,
    quit_after_sync: bool,
    week_pinned: Option<usize>,
    dirty: bool,
    sizing: bool,
    activity: String,
    sync: Option<Receiver<Vec<SyncResult>>>,
    linking: Option<Receiver<Result<LinkResult, String>>>,
    ui: Option<gfx::UiResources>,
    cover_rx: Option<Receiver<CoverFetchResult>>,
    cover_attempted: HashSet<u64>,
}

struct CoverFetchResult {
    game_id: u64,
    cover_url: Option<String>,
    saved: bool,
}

struct PendingLink {
    index: usize,
    link: Link,
    title: String,
    cookie: String,
}

enum LinkResult {
    Connect(PendingLink),
    Refresh { index: usize, seconds: u64 },
}

struct SyncResult {
    record_id: u64,
    user_id: u64,
    seconds: u64,
    result: Result<(), String>,
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0); }
    }
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().chain([0]).collect()
    }
    #[cfg(not(windows))]
    wide(&path.to_string_lossy())
}

fn path_from_wide(buffer: &[u16]) -> PathBuf {
    let end = buffer.iter().position(|unit| *unit == 0).unwrap_or(buffer.len());
    #[cfg(windows)]
    {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        PathBuf::from(OsString::from_wide(&buffer[..end]))
    }
    #[cfg(not(windows))]
    PathBuf::from(String::from_utf16_lossy(&buffer[..end]))
}

fn app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|slot| slot.borrow_mut().as_mut().map(f))
}

/// For paint callbacks that Windows may send synchronously while `app` is already
/// borrowed (e.g. LB_SETCURSEL redraws a row at once). Returns `Err(())` when busy
/// instead of panicking; the caller invalidates so the frame is painted again later.
fn try_app<T>(f: impl FnOnce(&mut App) -> T) -> Result<Option<T>, ()> {
    APP.with(|slot| slot.try_borrow_mut().map(|mut app| app.as_mut().map(f)).map_err(|_| ()))
}

fn info(window: HWND, text: &str) {
    unsafe { MessageBoxW(window, wide(text).as_ptr(), wide(TITLE).as_ptr(), MB_OK); }
}

fn local_day() -> model::LocalDay {
    let mut time = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut time); }
    model::LocalDay::from_ymd(time.wYear.into(), time.wMonth.into(), time.wDay.into())
}

fn awake_ms() -> u64 {
    let mut ticks = 0;
    unsafe { QueryUnbiasedInterruptTime(&mut ticks); }
    ticks / 10_000
}

#[derive(Default)]
struct InputReader {
    keyboard_tick: Option<u32>,
    controllers: [Option<XINPUT_GAMEPAD>; 4],
    last_input: Option<u64>,
}

impl InputReader {
    fn read(&mut self) -> (u64, u64) {
        let mut controller_input = false;
        for (index, previous) in self.controllers.iter_mut().enumerate() {
            let mut state = XINPUT_STATE::default();
            let connected = unsafe { XInputGetState(index as u32, &mut state) } == ERROR_SUCCESS;
            let pad = connected.then_some(state.Gamepad);
            // Packet numbers also change on stick drift, so compare with a dead zone instead.
            controller_input |= match (pad, previous.as_ref()) {
                (Some(pad), Some(old)) => gamepad_moved(&pad, old),
                (Some(_), None) => true,
                _ => false,
            };
            *previous = pad;
        }

        let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let keyboard_available = unsafe { GetLastInputInfo(&mut info) } != 0;
        let now = unsafe { GetTickCount64() };
        if keyboard_available && self.keyboard_tick != Some(info.dwTime) {
            self.keyboard_tick = Some(info.dwTime);
            // LASTINPUTINFO only carries the low 32 bits of the system tick.
            let idle = u64::from((now as u32).wrapping_sub(info.dwTime));
            let keyboard_input = now.saturating_sub(idle);
            self.last_input = Some(self.last_input.map_or(keyboard_input, |last| last.max(keyboard_input)));
        }
        if controller_input {
            self.last_input = Some(now);
        }
        let last_input = *self.last_input.get_or_insert(now);
        (now, last_input)
    }
}

fn gamepad_moved(new: &XINPUT_GAMEPAD, old: &XINPUT_GAMEPAD) -> bool {
    const STICK: i32 = 6000;
    const TRIGGER: i32 = 40;
    let stick = |a: i16, b: i16| (i32::from(a) - i32::from(b)).abs() > STICK;
    let trigger = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() > TRIGGER;
    new.wButtons != old.wButtons
        || trigger(new.bLeftTrigger, old.bLeftTrigger) || trigger(new.bRightTrigger, old.bRightTrigger)
        || stick(new.sThumbLX, old.sThumbLX) || stick(new.sThumbLY, old.sThumbLY)
        || stick(new.sThumbRX, old.sThumbRX) || stick(new.sThumbRY, old.sThumbRY)
}

fn data_dir() -> io::Result<PathBuf> {
    let dir = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA bulunamadı."))?;
    let dir = PathBuf::from(dir).join("OyunSaat");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut file = File::create(&temporary)?;
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    if unsafe { MoveFileExW(wide_path(&temporary).as_ptr(), wide_path(path).as_ptr(),
        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl App {
    fn open() -> io::Result<Self> {
        let dir = data_dir()?;
        let (storage, store) = crate::storage::Storage::open(&dir, replace, awake_ms())?;
        let now = awake_ms();
        Ok(Self {
            store, storage, dir, window: null_mut(), list: null_mut(), reset_btn: null_mut(), pause_btn: null_mut(),
            started: now, saved: now, retry_at: 0, send_after: now + SEND_DELAY_MS,
            input_reader: InputReader::default(), input: model::InputActivity::default(), paused: false,
            week_hover: None, week_pinned: None,
            notices: Vec::new(), sync_auto: false, sync_error: None, quit_after_sync: false,
            dirty: false, sizing: false,
            activity: "Takip açık".into(), sync: None, linking: None,
            updates: crate::update::State::new(awake_ms()), ui: None, cover_rx: None, cover_attempted: HashSet::new(),
        })
    }

    fn save(&mut self) -> io::Result<()> {
        if self.dirty || self.storage.due(awake_ms()) {
            let offline = self.storage.offline;
            self.storage.hold_rows = self.linking.is_some() ||
                (!self.window.is_null() && unsafe { IsWindowEnabled(self.window) } == 0);
            self.storage.save(&mut self.store,awake_ms())?;
            if offline != self.storage.offline {
                unsafe { SetWindowTextW(self.window, wide(&self.storage.title(TITLE)).as_ptr()); }
            }
            if std::mem::take(&mut self.storage.invalidate_images) {
                self.cover_attempted.clear();
                if let Some(ui) = &mut self.ui { ui.clear_covers() }
            }
            self.dirty = false;
            self.saved = awake_ms();
        }
        Ok(())
    }

    fn save_and_report(&mut self) -> bool {
        match self.save() {
            Ok(()) => true,
            Err(error) => {
                self.activity = format!("Yerel kayıt yazılamadı. {error}");
                false
            }
        }
    }

    fn selected(&self) -> Option<usize> {
        if self.list.is_null() {
            return None;
        }
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
        usize::try_from(index).ok().filter(|index| *index < self.store.games.len())
    }

    fn ensure_ui(&mut self) {
        if self.ui.is_none() {
            self.ui = gfx::UiResources::new();
        }
        self.start_next_cover_fetch();
    }

    fn release_ui(&mut self) {
        self.ui = None;
    }

    fn sync_list_count(&self) {
        if self.list.is_null() {
            return;
        }
        let target = self.store.games.len();
        unsafe {
            let current = SendMessageW(self.list, LB_GETCOUNT, 0, 0).max(0) as usize;
            if current != target {
                SendMessageW(self.list, WM_SETREDRAW, 0, 0);
                if current < target {
                    let blank = wide("");
                    for _ in current..target {
                        SendMessageW(self.list, LB_ADDSTRING, 0, blank.as_ptr() as isize);
                    }
                } else {
                    for index in (target..current).rev() {
                        SendMessageW(self.list, LB_DELETESTRING, index, 0);
                    }
                }
                if target > 0 && SendMessageW(self.list, LB_GETCURSEL, 0, 0) < 0 {
                    SendMessageW(self.list, LB_SETCURSEL, 0, 0);
                }
                SendMessageW(self.list, WM_SETREDRAW, 1, 0);
            }
            ShowWindow(self.list, if target > 0 { SW_SHOW } else { SW_HIDE });
        }
    }

    fn any_running(&self) -> bool {
        self.store.games.iter().any(|game| game.running)
    }

    fn tracking_status(&self) -> Option<&'static str> {
        if self.paused {
            Some("Duraklatıldı")
        } else if self.input.afk {
            Some("AFK — süre sayılmıyor")
        } else {
            None
        }
    }

    fn pause_label(&self) -> &'static str {
        if self.paused { "Devam" } else { "Duraklat" }
    }

    fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            unsafe {
                SetWindowTextW(self.pause_btn, wide(self.pause_label()).as_ptr());
                InvalidateRect(self.pause_btn, null(), 0);
            }
        }
    }

    fn hero_game(&self) -> (&'static str, Option<usize>) {
        let selected = self.selected();
        if let Some(selected) = selected {
            if self.store.games[selected].running {
                return ("Oynanıyor", Some(selected));
            }
        }
        if let Some(running) = self.store.games.iter().position(|g| g.running) {
            return ("Oynanıyor", Some(running));
        }
        if let Some(selected) = selected {
            return ("Seçili oyun", Some(selected));
        }
        if let Some((played, _)) = self
            .store
            .games
            .iter()
            .enumerate()
            .filter(|(_, g)| g.played_ms > 0)
            .max_by_key(|(_, g)| g.played_ms)
        {
            return ("Son oynanan", Some(played));
        }
        if !self.store.games.is_empty() {
            return ("Seçili oyun", Some(0));
        }
        ("Oyun yok", None)
    }

    fn refresh(&mut self) {
        if self.window.is_null() || unsafe { IsWindowVisible(self.window) } == 0 {
            return;
        }
        self.ensure_ui();
        self.sync_list_count();
        let has_custom = self
            .selected()
            .and_then(|i| self.store.games.get(i))
            .is_some_and(|g| g.custom_icon.is_some());
        if !self.reset_btn.is_null() {
            unsafe {
                EnableWindow(self.reset_btn, i32::from(has_custom));
                InvalidateRect(self.reset_btn, null(), 0);
            }
        }
        unsafe {
            EnableWindow(self.pause_btn, i32::from(self.any_running()));
            InvalidateRect(self.window, null(), 0);
            if !self.list.is_null() && !self.store.games.is_empty() {
                InvalidateRect(self.list, null(), 0);
            }
        }
    }

    fn start_next_cover_fetch(&mut self) {
        if self.storage.offline || self.cover_rx.is_some()
            || self.window.is_null()
            || unsafe { IsWindowVisible(self.window) } == 0
        {
            return;
        }
        let Some((game_id, record_id, known_url)) = self.store.games.iter().find_map(|game| {
            let link = game.hltb.as_ref()?;
            if link.game_id == 0 || self.cover_attempted.contains(&link.game_id) {
                return None;
            }
            let cached = self.storage.assets().join("covers").join(format!("{}.png", link.game_id));
            if cached.is_file() {
                return None;
            }
            Some((link.game_id, link.record_id, link.cover_image.clone()))
        }) else {
            return;
        };

        self.cover_attempted.insert(game_id);
        let dir = self.dir.clone();
        let assets = self.storage.assets().to_owned();
        let hwnd_val = self.window as usize;
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::Builder::new().name("hltb-cover".into()).spawn(move || {
            let result = match network::fetch_cover(&dir, game_id, record_id, known_url.as_deref()) {
                Ok((bytes, url)) => {
                    let dest = assets.join("covers").join(format!("{game_id}.png"));
                    let saved = gfx::save_cover_thumbnail(&bytes, &dest).is_ok();
                    CoverFetchResult {
                        game_id,
                        cover_url: Some(url),
                        saved,
                    }
                }
                Err(_) => CoverFetchResult {
                    game_id,
                    cover_url: None,
                    saved: false,
                },
            };
            let _ = sender.send(result);
            unsafe { PostMessageW(hwnd_val as HWND, WM_APP_COVER_READY, 0, 0); }
        });
        if worker.is_ok() {
            self.cover_rx = Some(receiver);
        }
    }

    fn finish_cover_fetch(&mut self) {
        let Some(receiver) = &self.cover_rx else { return; };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.cover_rx = None;
                return;
            }
        };
        self.cover_rx = None;
        if let Some(url) = result.cover_url {
            for game in &mut self.store.games {
                if let Some(link) = game.hltb.as_mut() {
                    if link.game_id == result.game_id && link.cover_image.as_deref() != Some(&url) {
                        link.cover_image = Some(url.clone());
                        self.dirty = true;
                    }
                }
            }
            if self.dirty {
                self.save_and_report();
            }
        }
        if result.saved {
            if let Some(ui) = &mut self.ui {
                ui.clear_covers();
            }
        }
        self.start_next_cover_fetch();
    }

    fn sample(&mut self, now: u64) -> bool {
        // Cap delayed samples, for example if a modal dialog temporarily stalls the UI.
        let elapsed = now.saturating_sub(self.started).min(u64::from(POLL_MS) + 1000);
        self.started = now;
        let (tick, last_input) = self.input_reader.read();
        let input = self.input.sample(tick, last_input, if self.paused { 0 } else { elapsed });
        if self.store.games.is_empty() {
            return false;
        }
        let was_running = self.any_running();
        let running = running_games(&self.store.games);
        let today = local_day();
        let mut closed = false;
        // Notify unless the user is looking at Oyun Saat itself.
        let hidden = self.window.is_null() || unsafe { GetForegroundWindow() } != self.window;
        for (index, game) in self.store.games.iter_mut().enumerate() {
            let before = game.played_ms;
            let was_running = game.running;
            if input.new_input {
                game.unverified_ms = 0;
            }
            if input.entered_afk {
                game.retract_unverified();
            }
            if let Ok(running) = &running {
                closed |= game.observe(running.contains(&index), input.counted_ms, input.unverified_ms, today);
            }
            if hidden && !was_running && game.running {
                self.notices.push(("Kayıt başladı".into(), format!("{} açıldı, süre kaydediliyor.", game.name())));
            }
            if hidden && was_running && !game.running {
                let hltb = if game.hltb.is_some() { "\nHLTB'ye 10 dakika sonra gönderilecek." } else { "" };
                self.notices.push(("Oyun kapandı, süre kaydedildi".into(), format!("{}: bu oturum {}, toplam {}.{hltb}",
                    game.name(), model::format_ms(game.session_ms), model::format_hours_minutes(game.played_ms))));
            }
            self.dirty |= game.played_ms != before;
        }
        if running.is_ok() && !self.any_running() {
            self.set_paused(false);
            if was_running {
                self.send_after = now + SEND_DELAY_MS;
            }
        }
        closed || input.entered_afk
    }

    fn sync_pending(&self) -> bool {
        self.store.games.iter().any(|game| {
            game.hltb.as_ref().is_some_and(|link| link.needs_sync(game.played_ms))
        })
    }

    fn sync_wait_ms(&self, now: u64) -> Option<u64> {
        (now < self.send_after && self.sync.is_none() && self.linking.is_none()
            && !self.any_running() && self.sync_pending() && network::has_cookie(&self.dir))
            .then(|| self.send_after - now)
    }

    fn can_refresh_hltb(&self, game: &Game) -> bool {
        !game.running && game.hltb.is_some() && self.sync.is_none() && self.linking.is_none()
    }

    fn apply_hltb_refresh(&mut self, index: usize, seconds: u64) -> Result<(), String> {
        let game = &mut self.store.games[index];
        if game.running {
            return Err("HLTB süresini yenilemek için oyunu kapatıp tekrar dene.".into());
        }
        let Some(link) = game.hltb.as_mut() else { return Ok(()); };
        link.rebase(seconds, game.played_ms);
        self.dirty = true;
        self.retry_at = 0;
        self.activity = format!("HLTB süresi yenilendi. {}", model::format_hms(seconds));
        self.save_and_report();
        Ok(())
    }

    fn finish_sync(&mut self) {
        let Some(receiver) = &self.sync else { return; };
        let outcome = match receiver.try_recv() {
            Ok(results) => results,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.sync = None;
                self.activity = "HowLongToBeat işlemi kesildi. Süreler yerelde duruyor.".into();
                return;
            }
        };
        self.sync = None;
        let mut error = None;
        let mut sent = Vec::new();
        for entry in outcome {
            match entry.result {
                Ok(()) => {
                    if let Some(game) = self.store.games.iter_mut().find(|game| game.hltb.as_ref()
                        .is_some_and(|link| link.record_id == entry.record_id && link.user_id == entry.user_id))
                    {
                        let name = game.name().to_owned();
                        if let Some(link) = game.hltb.as_mut() {
                            if link.confirmed_seconds != entry.seconds {
                                sent.push(format!("{name}: {}", model::format_hms(entry.seconds)));
                            }
                            link.confirm_sync(entry.seconds);
                        }
                        self.dirty = true;
                    }
                }
                Err(message) => error = Some(message),
            }
        }
        if error.is_none() {
            self.retry_at = 0;
        }
        if self.sync_auto && !self.quit_after_sync {
            if let Some(error) = &error {
                self.notices.push(("HLTB'ye gönderilemedi".into(), error.clone()));
            } else if !sent.is_empty() {
                self.notices.push(("HLTB'ye gönderildi".into(), sent.join("\n")));
            }
        }
        self.sync_error = error.clone();
        self.activity = error.unwrap_or_else(|| "HowLongToBeat süreleri güncellendi.".into());
        self.save_and_report();
    }

    fn start_sync(&mut self, now: u64, force: bool) {
        if self.updates.installing || self.sync.is_some() || self.linking.is_some() {
            return;
        }
        if !force && (now < self.retry_at || now < self.send_after || self.any_running()) {
            return;
        }
        if !self.sync_pending() {
            if force { self.activity = "Gönderilmeyi bekleyen bağlı oyun yok.".into(); }
            return;
        }
        if !network::has_cookie(&self.dir) {
            if force { self.activity = "HowLongToBeat oturumu kapalı. Önce hesabına giriş yap.".into(); }
            return;
        }
        if self.storage.active() {
            self.dirty = true;
            if !self.save_and_report() { return }
        }
        let mut jobs = Vec::new();
        for game in &mut self.store.games {
            let Some(link) = game.hltb.as_mut() else { continue; };
            let previous = link.pending_seconds;
            if let Some(pending) = link.queue_sync(game.played_ms) {
                // A saved pending value can already be on the server after an interrupted response.
                self.dirty |= previous.is_none();
                jobs.push((link.clone(), pending));
            }
        }
        if !self.save_and_report() {
            return;
        }
        self.retry_at = now + RETRY_MS;
        let dir = self.dir.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::Builder::new().name("hltb".into()).spawn(move || {
            let session = network::load_cookie(&dir)
                .and_then(|cookie| network::Session::open(&cookie))
                .and_then(|session| Ok((session.profile()?, session)));
            let results = jobs.into_iter().map(|(link, seconds)| {
                let result = match &session {
                    Ok((user, session)) if *user == link.user_id => session.update(&link, seconds),
                    Ok(_) => Err("HowLongToBeat hesabı eşleşmiyor.".into()),
                    Err(error) => Err(error.clone()),
                };
                SyncResult { record_id: link.record_id, user_id: link.user_id, seconds, result }
            }).collect();
            let _ = sender.send(results);
        });
        match worker {
            Ok(_) => {
                self.sync = Some(receiver);
                self.sync_auto = !force;
                self.sync_error = None;
                self.activity = "HowLongToBeat güncelleniyor…".into();
            }
            Err(_) => self.activity = "HowLongToBeat işlemi başlatılamadı.".into(),
        }
    }
}

fn running_games(games: &[Game]) -> io::Result<HashSet<usize>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE { return Err(io::Error::last_os_error()); }
    let snapshot = Handle(snapshot);
    let mut row = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..unsafe { zeroed() } };
    let names: Vec<_> = games.iter().flat_map(Game::locations).filter(|p| model::windows_path(p))
        .map(|p| p.rsplit(['/', '\\']).next().unwrap_or_default().encode_utf16().collect::<Vec<_>>()).collect();
    let mut found = HashSet::new();
    let mut path = [0_u16; 32768];
    let mut available = unsafe { Process32FirstW(snapshot.0, &mut row) };
    if available == 0 { return Err(io::Error::last_os_error()); }
    while available != 0 {
        let image_end = row.szExeFile.iter().position(|&unit| unit == 0).unwrap_or(row.szExeFile.len());
        let image_name = &row.szExeFile[..image_end];
        if names.iter().any(|name| ord_eq(image_name, name)) {
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.th32ProcessID) };
            if !process.is_null() {
                let process = Handle(process);
                let mut length = path.len() as u32;
                if unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length) } != 0 {
                    for (index, game) in games.iter().enumerate() {
                        if game.locations().filter(|p| model::windows_path(p)).any(|p| {
                            let exe = wide(&p.replace('/', "\\"));
                            ord_eq(&path[..length as usize], &exe[..exe.len() - 1])
                        }) {
                            found.insert(index);
                        }
                    }
                }
            }
        }
        available = unsafe { Process32NextW(snapshot.0, &mut row) };
    }
    Ok(found)
}

fn ord_eq(left: &[u16], right: &[u16]) -> bool {
    // Windows' comparison matches the case-insensitive executable paths.
    use windows_sys::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
    unsafe { CompareStringOrdinal(left.as_ptr(), left.len() as i32, right.as_ptr(), right.len() as i32, 1) == CSTR_EQUAL as i32 }
}

fn merge_game(window: HWND) {
    let Some((from, choices)) = app(|a| a.selected().map(|i| (i, a.store.merge_choices(i)))).flatten()
        else { return };
    if choices.is_empty() { return info(window, "Listede başka oyun yok.") }
    let Some(into) = dialog::merge_target(window, &choices) else { return };
    let question = app(|a| {
        a.sample(awake_ms());
        a.store.merge_question(from, into)
    });
    let question = match question {
        Some(Ok(q)) => q,
        Some(Err(msg)) => return info(window, msg),
        None => return,
    };
    if unsafe { MessageBoxW(window, wide(&question).as_ptr(), wide(TITLE).as_ptr(), MB_YESNO | MB_DEFBUTTON2) } != IDYES {
        return
    }
    if let Some(Err(msg)) = app(|a| {
        if a.sync.is_some() || a.linking.is_some() { return Err("HowLongToBeat işleminin bitmesini bekle.") }
        a.sample(awake_ms());
        let row = a.store.merge_into(from, into)?;
        a.dirty = true;
        a.activity = "Oyunlar birleştirildi.".into();
        a.save_and_report();
        if let Some(ui) = &mut a.ui { ui.clear_covers() }
        a.sync_list_count();
        unsafe { SendMessageW(a.list, LB_SETCURSEL, row, 0); }
        a.refresh();
        Ok(())
    }) { info(window, msg) }
}

fn add_game(window: HWND, explicit: bool) {
    let selected = app(|a| a.selected()).flatten();
    if explicit && selected.is_none() { return }
    let Some(path) = choose_file(window, "Oyun programı\0*.exe\0") else { return; };
    let Some(path) = path.to_str() else {
        return info(window, "Bu dosya yolu desteklenmiyor.");
    };
    if !Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
        return info(window, "Oyunun .exe dosyasını seç.");
    }
    let exe = wide(path);
    if app(|a| a.store.games.iter().any(|g| g.locations().any(|p| {
        let previous = wide(p);
        model::same_path(p, path) || ord_eq(&previous[..previous.len()-1], &exe[..exe.len()-1])
    }))) == Some(true) {
        if explicit { return info(window, "Bu dosya zaten bir oyuna kayıtlı.") }
        app(|a| { a.activity = "Bu oyun zaten listede.".into(); a.refresh() });
        return;
    }
    let target = if explicit {
        selected
    } else if let Some((index, name)) = app(|a| a.store.path_candidate(path)
        .map(|i| (i, a.store.games[i].name().to_owned()))).flatten() {
        let question = format!("Bu dosya {name} oyununun Windows yolu olarak eklensin mi?");
        match unsafe { MessageBoxW(window, wide(&question).as_ptr(), wide(TITLE).as_ptr(), MB_YESNOCANCEL | MB_DEFBUTTON3) } {
            IDYES => Some(index),
            IDNO => None,
            _ => return,
        }
    } else { None };
    if let Some(index) = target {
        app(|a| {
            a.store.games[index].add_path(path);
            a.dirty = true;
            a.activity = "Windows yolu eklendi.".into();
            a.save_and_report();
            if let Some(ui) = &mut a.ui { ui.clear_covers() }
            unsafe { SendMessageW(a.list, LB_SETCURSEL, index, 0); }
            a.refresh();
        });
        return
    }
    app(|app| {
        app.store.games.push(Game { exe: path.into(), ..Default::default() });
        app.dirty = true;
        app.activity = "Oyun eklendi. Mevcut kısayolundan açabilirsin.".into();
        app.save_and_report();
        app.sync_list_count();
        let last = app.store.games.len().saturating_sub(1);
        unsafe { SendMessageW(app.list, LB_SETCURSEL, last, 0); }
        app.refresh();
    });
}

fn cleanup_unused_icon(dir: &Path, games: &[Game], old_name: Option<String>) {
    let Some(name) = old_name else { return; };
    if !model::is_safe_icon_filename(&name) {
        return;
    }
    if games.iter().any(|g| g.custom_icon.as_deref() == Some(name.as_str())) {
        return;
    }
    let _ = fs::remove_file(dir.join("icons").join(name));
}

fn pick_custom_icon(window: HWND) {
    let Some((index, dir)) = app(|app| app.selected().map(|i| (i, app.storage.assets().to_owned()))).flatten() else {
        return info(window, "Simge seçmek için listeden bir oyun seç.");
    };
    let Some(path) = choose_file(window, "PNG görseli\0*.png\0") else { return; };
    let metadata = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) => return info(window, &format!("Dosya okunamadı. {error}")),
    };
    if metadata.len() > model::MAX_CUSTOM_ICON_BYTES as u64 {
        return info(window, "PNG dosyası 5 MB sınırını aşıyor.");
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => return info(window, &format!("Dosya okunamadı. {error}")),
    };
    if let Err(msg) = model::validate_png(&bytes) {
        return info(window, msg);
    }
    if !gfx::validate_png_with_gdiplus(&bytes) {
        return info(window, "PNG görseli çözülemedi.");
    }
    let icons_dir = dir.join("icons");
    if let Err(error) = fs::create_dir(&icons_dir).or_else(|e| if icons_dir.is_dir() {Ok(())} else {Err(e)}) {
        return info(window, &format!("Simge klasörü oluşturulamadı. {error}"));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let filename = model::unique_icon_filename(index, stamp, &bytes);
    if let Err(error) = replace(&icons_dir.join(&filename), &bytes) {
        return info(window, &format!("Simge kaydedilemedi. {error}"));
    }
    app(|app| {
        if index < app.store.games.len() {
            let old = app.store.games[index].custom_icon.replace(filename);
            if !app.storage.active() { cleanup_unused_icon(&app.dir, &app.store.games, old); }
            app.dirty = true;
            app.activity = "Özel oyun simgesi kaydedildi.".into();
            if let Some(ui) = &mut app.ui {
                ui.clear_covers();
            }
            app.save_and_report();
        }
        app.refresh();
    });
}

fn reset_custom_icon(window: HWND) {
    let Some(index) = app(|app| app.selected()).flatten() else {
        return info(window, "Varsayılan kapağa dönmek için listeden bir oyun seç.");
    };
    let has_custom = app(|app| app.store.games.get(index).is_some_and(|g| g.custom_icon.is_some())).unwrap_or(false);
    if !has_custom {
        return info(window, "Seçili oyunda özel simge yok.");
    }
    app(|app| {
        let old = app.store.games[index].custom_icon.take();
        if !app.storage.active() { cleanup_unused_icon(&app.dir, &app.store.games, old); }
        app.dirty = true;
        app.activity = "Varsayılan kapak geri yüklendi.".into();
        if let Some(ui) = &mut app.ui {
            ui.clear_covers();
        }
        app.save_and_report();
        app.refresh();
    });
}

fn choose_file(window: HWND, filter: &str) -> Option<PathBuf> {
    let mut path = [0_u16; 32768];
    let filter = wide(filter);
    let file = &mut OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32, hwndOwner: window,
        lpstrFile: path.as_mut_ptr(), nMaxFile: path.len() as u32, lpstrFilter: filter.as_ptr(),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR, ..unsafe { zeroed() }
    };
    (unsafe { GetOpenFileNameW(file) } != 0).then(|| path_from_wide(&path))
}

fn rename_game(window: HWND) {
    let Some((index, name)) = app(|app| {
        app.selected().map(|index| {
            let game = &app.store.games[index];
            (index, game.name().to_owned())
        })
    }).flatten() else {
        return info(window, "Adını değiştirmek için listeden bir oyun seç.");
    };
    let Some(name) = dialog::rename(window, &name) else { return; };
    app(|app| {
        let game = &mut app.store.games[index];
        game.display_name = name.filter(|name| name != game.file_name());
        app.dirty = true;
        app.activity = "Oyun adı güncellendi.".into();
        app.save_and_report();
        app.refresh();
    });
}

fn subtract_game_time(window: HWND) {
    let Some(index) = app(|app| app.selected()).flatten() else { return; };
    let Some(minutes) = dialog::subtract_minutes(window) else { return; };
    app(|app| {
        app.sample(awake_ms());
        let removed = app.store.games[index].subtract_ms(minutes.saturating_mul(60_000));
        app.dirty |= removed > 0;
        app.activity = format!("Oyun süresinden {} çıkarıldı.", model::format_ms(removed));
        let send = removed > 0 && app.store.games[index].hltb.is_some();
        if app.save_and_report() && send {
            // The correction is the user's decision, so it skips the post-close wait.
            if app.any_running() {
                app.activity = format!("Oyun süresinden {} çıkarıldı. HLTB'ye oyunlar kapanınca gönderilecek.",
                    model::format_ms(removed));
            } else {
                app.start_sync(awake_ms(), true);
            }
        }
        app.refresh();
    });
}

fn refresh_hltb(window: HWND) {
    let error = app(|app| -> Result<(), String> {
        if app.sample(awake_ms()) {
            app.save_and_report();
        }
        let (index, link) = app.selected().and_then(|index| {
            let game = &app.store.games[index];
            app.can_refresh_hltb(game).then_some(())?;
            Some((index, game.hltb.clone()?))
        }).ok_or("Süreyi yenilemek için kapalı ve HLTB'ye bağlı bir oyun seç. Sürmekte olan işlemin bitmesini bekle.")?;
        let dir = app.dir.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new().name("hltb-refresh".into()).spawn(move || {
            let result = network::load_cookie(&dir)
                .and_then(|cookie| network::Session::open(&cookie))
                .and_then(|session| session.read_progress(&link))
                .map(|seconds| LinkResult::Refresh { index, seconds });
            let _ = sender.send(result);
        }).map_err(|_| "HLTB süre yenileme işlemi başlatılamadı.")?;
        app.linking = Some(receiver);
        app.activity = "HLTB süresi okunuyor…".into();
        app.refresh();
        Ok(())
    });
    if let Some(Err(error)) = error { info(window, &error); }
}

fn link_game(window: HWND) {
    let Some((index, dir)) = app(|app| {
        app.selected().filter(|_| app.sync.is_none() && app.linking.is_none())
            .map(|index| (index, app.dir.clone()))
    }).flatten() else {
        return info(window, "Listeden bir oyun seç. Gönderim veya bağlantı sürüyorsa bitmesini bekle.");
    };
    let saved_cookie = network::load_cookie(&dir).ok();
    let (record, cookie) = match browser::choose(window, &dir.join(BROWSER_PROFILE), saved_cookie.as_deref()) {
        Ok(Some(value)) => value,
        Ok(None) => return,
        Err(error) => return info(window, &error),
    };
    let (sender, receiver) = mpsc::channel();
    let worker = std::thread::Builder::new().name("hltb-connect".into()).spawn(move || {
        let result = network::Session::open(&cookie)
            .and_then(|session| session.link(record))
            .map(|(link, title)| LinkResult::Connect(PendingLink { index, link, title, cookie }));
        let _ = sender.send(result);
    });
    if worker.is_err() {
        return info(window, "HowLongToBeat bağlantı işlemi başlatılamadı.");
    }
    app(|app| {
        app.linking = Some(receiver);
        app.activity = "HowLongToBeat kaydı doğrulanıyor…".into();
        app.refresh();
    });
}

fn link_game_from_har(window: HWND) {
    let Some((index, played_ms)) = app(|app| {
        app.selected().filter(|_| app.sync.is_none() && app.linking.is_none()).map(|index| (index, app.store.games[index].played_ms))
    }).flatten() else {
        return info(window, "Listeden oyun seç. Gönderim sürüyorsa bitmesini bekle.");
    };
    let Some(path) = choose_file(window, "HowLongToBeat ağ kaydı\0*.har\0") else { return; };
    let load = || -> Result<(Link, String), Box<dyn std::error::Error>> {
        let metadata = fs::metadata(&path)?;
        if metadata.len() > 64 * 1024 * 1024 { return Err("HAR dosyası çok büyük.".into()); }
        let har = serde_json::from_slice(&fs::read(path)?)?;
        Ok(hltb::read_exchange(&har, played_ms)?)
    };
    let (link, cookie) = match load() {
        Ok(value) => value,
        Err(error) => return info(window, &format!("Bağlantı kurulamadı. {error}")),
    };
    confirm_link(window, PendingLink { index, link, title: "Profil kaydı".into(), cookie });
}

fn confirm_link(window: HWND, pending: PendingLink) {
    let PendingLink { index, mut link, title, cookie } = pending;
    let game = app(|app| {
        app.store.games.get(index).map(|game| game.name().to_owned())
    }).flatten();
    let Some(game) = game else { return; };
    let seconds = link.base_seconds;
    let text = format!(
        "Oyun Saat: {game}\nHowLongToBeat: {title} (#{}), {:02}:{:02}:{:02}\n\nBu oyunlar eşleştirilsin mi?",
        link.record_id, seconds / 3600, seconds / 60 % 60, seconds % 60
    );
    let result = unsafe {
        MessageBoxW(window, wide(&text).as_ptr(), wide(TITLE).as_ptr(), MB_YESNO | MB_DEFBUTTON2)
    };
    if result != IDYES { return; }
    let error = app(|app| -> Result<(), String> {
        if app.sync.is_some() || app.linking.is_some() {
            return Err("HowLongToBeat işlemi sürüyor. Bitmesini bekle.".into());
        }
        if app.store.games.iter().enumerate().any(|(other, game)| {
            other != index && game.hltb.as_ref().is_some_and(|previous| previous.record_id == link.record_id)
        }) {
            return Err("Bu profil kaydı başka bir oyun için kullanılıyor.".into());
        }
        if app.store.games.iter().enumerate().any(|(other, game)| {
            other != index && game.hltb.as_ref().is_some_and(|previous| previous.user_id != link.user_id)
        }) {
            return Err("Diğer oyunlar başka bir HowLongToBeat hesabına bağlı.".into());
        }
        network::save_cookie(&app.dir, &cookie)?;
        let game = &mut app.store.games[index];
        link.local_at_link_ms = game.played_ms;
        let game_id = link.game_id;
        let current = &mut game.hltb;
        let same_link = current.as_ref().is_some_and(|previous| {
            previous.record_id == link.record_id && previous.user_id == link.user_id
                && previous.game_id == link.game_id
        });
        if !same_link {
            *current = Some(link);
            app.dirty = true;
        }
        app.cover_attempted.remove(&game_id);
        if let Some(ui) = &mut app.ui {
            ui.clear_covers();
        }
        app.retry_at = 0;
        app.activity = "HowLongToBeat bağlantısı kaydedildi.".into();
        app.save_and_report();
        app.refresh();
        Ok(())
    });
    if let Some(Err(error)) = error { info(window, &error); }
}

fn unlink_game(window: HWND) {
    let Some(index) = app(|app| app.selected().filter(|_| app.sync.is_none() && app.linking.is_none())).flatten() else {
        return info(window, "Listeden bir oyun seç. Gönderim sürüyorsa bitmesini bekle.");
    };
    if !app(|app| app.store.games[index].hltb.is_some()).unwrap_or(false) {
        return info(window, "Seçili oyunun HowLongToBeat bağlantısı yok.");
    }
    let question = "Seçili oyunun HowLongToBeat bağlantısı kesilsin mi? Yerel süre korunur.";
    if unsafe { MessageBoxW(window, wide(question).as_ptr(), wide(TITLE).as_ptr(), MB_YESNO | MB_DEFBUTTON2) } != IDYES {
        return;
    }
    app(|app| {
        if app.sync.is_none() && app.linking.is_none() {
            app.store.games[index].hltb = None;
            app.dirty = true;
            app.activity = "HowLongToBeat bağlantısı kaldırıldı.".into();
            if let Some(ui) = &mut app.ui {
                ui.clear_covers();
            }
            app.save_and_report();
            app.refresh();
        }
    });
}

fn toggle_startup(window: HWND) {
    let result = (|| -> io::Result<bool> {
        let path = std::env::current_exe()?;
        let command = wide(&format!("\"{}\" --tray", path.display()));
        let mut key = null_mut();
        let result = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run").as_ptr(), 0,
            KEY_QUERY_VALUE | KEY_SET_VALUE, &mut key) };
        if result != 0 { return Err(io::Error::from_raw_os_error(result as i32)); }
        let name = wide("OyunSaat");
        let mut size = 0;
        let existing = unsafe { RegQueryValueExW(key, name.as_ptr(), null(), null_mut(), null_mut(), &mut size) };
        let enabling = existing == ERROR_FILE_NOT_FOUND;
        let result = unsafe {
            let result = match existing {
                ERROR_SUCCESS => RegDeleteValueW(key, name.as_ptr()),
                ERROR_FILE_NOT_FOUND => RegSetValueExW(key, name.as_ptr(), 0, REG_SZ,
                    command.as_ptr().cast(), (command.len() * 2) as u32),
                error => error,
            };
            RegCloseKey(key);
            result
        };
        if result == 0 { Ok(enabling) } else { Err(io::Error::from_raw_os_error(result as i32)) }
    })();
    let message = match result {
        Ok(true) => "Windows ile başlatma açıldı.".into(),
        Ok(false) => "Windows ile başlatma kapatıldı.".into(),
        Err(error) => format!("Başlangıç ayarı değiştirilemedi. {error}"),
    };
    info(window, &message);
}

fn tray_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..unsafe { zeroed() }
    }
}

/// The app icon embedded by build.rs (resource id 1), at the given size; falls back to
/// the stock application icon. LR_SHARED: the system owns the handle, so repeated calls do not leak.
fn app_icon(size: i32) -> HICON {
    let icon = unsafe {
        LoadImageW(GetModuleHandleW(null()), 1 as _, IMAGE_ICON, size, size, LR_DEFAULTCOLOR | LR_SHARED)
    };
    if icon.is_null() { unsafe { LoadIconW(null_mut(), IDI_APPLICATION) } } else { icon as HICON }
}

fn tray(window: HWND, operation: u32) -> bool {
    let mut data = tray_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TRAY;
    data.hIcon = app_icon(unsafe { GetSystemMetrics(SM_CXSMICON) });
    let title = wide(TITLE);
    data.szTip[..title.len()].copy_from_slice(&title);
    unsafe { Shell_NotifyIconW(operation, &data) != 0 }
}

fn notify_background(window: HWND) {
    balloon(window, "Oyun Saat arka planda açık",
        "Oyun süreleri kaydedilmeye devam ediyor. Tamamen kapatmak için sistem tepsisindeki Oyun Saat simgesine sağ tıklayıp Çıkış’ı seç.");
}

/// Copy `text` into a fixed UTF-16 buffer, cut to fit and always NUL-terminated.
fn copy_wide(target: &mut [u16], text: &str) {
    let text: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..text.len()].copy_from_slice(&text);
    target[text.len()] = 0;
}

/// Show a tray balloon (a toast on Windows 10/11).
fn balloon(window: HWND, title: &str, text: &str) {
    let mut data = tray_data(window);
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    copy_wide(&mut data.szInfoTitle, title);
    copy_wide(&mut data.szInfo, text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data); }
}

fn show(window: HWND) {
    let maximized = app(|app| app.store.window.is_some_and(|r| r.maximized)).unwrap_or(false);
    unsafe {
        ShowWindow(window, if maximized { SW_SHOWMAXIMIZED } else { SW_RESTORE });
        SetForegroundWindow(window);
    }
    app(|app| app.refresh());
}

fn choose_folder(window: HWND) -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, CoTaskMemFree, COINIT_APARTMENTTHREADED };
    let title = wide("Ortak kayıt klasörü");
    let mut display = [0u16;260];
    let mut path = [0u16;32768];
    unsafe {
        let initialized = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let item = SHBrowseForFolderW(&BROWSEINFOW {
            hwndOwner: window, pszDisplayName: display.as_mut_ptr(), lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX, ..Default::default()
        });
        let ok = !item.is_null() && SHGetPathFromIDListEx(item, path.as_mut_ptr(), path.len() as u32, GPFIDL_DEFAULT) != 0;
        CoTaskMemFree(item.cast());
        if initialized >= 0 { CoUninitialize(); }
        ok.then(|| path_from_wide(&path))
    }
}

fn sharing(window: HWND, enable: bool) {
    if app(|a| a.sync.is_some() || a.linking.is_some()) == Some(true) {
        return info(window,"HowLongToBeat işleminin bitmesini bekle.");
    }
    let plan = if enable {
        let Some(dir) = choose_folder(window) else { return };
        let plan = match app(|a| a.storage.plan(&a.store, dir)) {
            Some(Ok(plan)) => plan,
            Some(Err(e)) => return info(window, &format!("Klasör açılamadı. {e}")),
            None => return,
        };
        if unsafe { MessageBoxW(window, wide(&plan.question).as_ptr(), wide(TITLE).as_ptr(), MB_YESNO | MB_DEFBUTTON2) } != IDYES { return }
        Some(plan)
    } else { None };
    let result = app(|a| -> io::Result<()> {
        a.save()?;
        if let Some(plan) = plan { a.storage.enable(&mut a.store, plan)?; }
        else { a.storage.disable(&mut a.store)? }
        a.cover_attempted.clear();
        if let Some(ui) = &mut a.ui { ui.clear_covers() }
        a.activity = "Kayıt klasörü güncellendi.".into();
        unsafe { SetWindowTextW(window, wide(&a.storage.title(TITLE)).as_ptr()); }
        a.refresh();
        Ok(())
    });
    if let Some(Err(e)) = result { info(window, &format!("Ortak kayıt ayarı değiştirilemedi. {e}")); }
}

unsafe fn update_menu(popup: HMENU) {
    AppendMenuW(popup,MF_STRING,120,wide("Güncellemeleri denetle").as_ptr());
    AppendMenuW(popup,MF_STRING | if app(|a| a.storage.auto_update_check())==Some(true) { MF_CHECKED } else { 0 },121,wide("Otomatik güncelleme denetimi").as_ptr());
    if let Some(v)=app(|a| a.updates.ready.as_ref().map(|r| r.manifest.version.clone())).flatten() {
        AppendMenuW(popup,MF_STRING,122,wide(&format!("Güncelle ({v})")).as_ptr());
    }
}

fn menu(window: HWND) {
    let Some((pause_label, has_running)) = app(|app| (app.pause_label(), app.any_running())) else { return; };
    unsafe {
        let popup = CreatePopupMenu();
        if popup.is_null() { return; }
        for (id, text) in [
            (OPEN, "Oyun Saat'i aç"), (PAUSE, pause_label), (SYNC, "HLTB'ye gönder"),
            (STARTUP, "Windows ile başlatmayı değiştir"),
            (SHARE, "Ortak kayıt klasörü…"), (UNSHARE, "Ortak kaydı kapat"),
            (LINK_HAR, "Seçili oyunu HAR dosyasıyla bağla"), (QUIT, "Çıkış")
        ] {
            if id == UNSHARE && app(|a| a.storage.active()) != Some(true) { continue }
            if id == QUIT { update_menu(popup); }
            let flags = MF_STRING | if id == PAUSE && !has_running { MF_GRAYED } else { 0 };
            AppendMenuW(popup, flags, id, wide(text).as_ptr());
        }
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(window);
        let id = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x, point.y, 0, window, null());
        DestroyMenu(popup);
        PostMessageW(window, WM_NULL, 0, 0);
        if id != 0 { command(window, id as usize); }
    }
}

fn row_context_menu(window: HWND, lparam: LPARAM) {
    let Some((list, count)) = app(|app| (app.list, app.store.games.len())) else { return; };
    if list.is_null() || count == 0 {
        return;
    }
    let mut pt = POINT {
        x: (lparam & 0xffff) as i16 as i32,
        y: ((lparam >> 16) & 0xffff) as i16 as i32,
    };
    unsafe {
        if pt.x == -1 && pt.y == -1 {
            let mut rc: RECT = zeroed();
            GetWindowRect(list, &mut rc);
            pt = POINT { x: rc.left + 40, y: rc.top + 30 };
        } else {
            let mut client_pt = pt;
            ScreenToClient(list, &mut client_pt);
            let packed = ((client_pt.y as u16 as u32) << 16) | (client_pt.x as u16 as u32);
            let hit = SendMessageW(list, LB_ITEMFROMPOINT, 0, packed as isize) as u32;
            let outside = (hit >> 16) != 0;
            let row = (hit & 0xffff) as usize;
            if outside || row >= count {
                return;
            }
            SendMessageW(list, LB_SETCURSEL, row, 0);
            app(|app| app.refresh());
        }
    }
    let Some((has_custom, has_hltb, can_refresh)) = app(|app| {
        app.selected().and_then(|i| app.store.games.get(i))
            .map(|g| (g.custom_icon.is_some(), g.hltb.is_some(), app.can_refresh_hltb(g)))
    }).flatten() else {
        return;
    };
    unsafe {
        let popup = CreatePopupMenu();
        if popup.is_null() { return; }
        AppendMenuW(popup, MF_STRING, ADD_PATH, wide("Bu oyuna başka dosya ekle…").as_ptr());
        AppendMenuW(popup, MF_STRING, MERGE_GAME, wide("Başka oyunla birleştir…").as_ptr());
        AppendMenuW(popup, MF_STRING, SHOW_PATHS, wide("Kayıtlı yollar…").as_ptr());
        AppendMenuW(popup, MF_SEPARATOR, 0, null());
        AppendMenuW(popup, MF_STRING, RENAME, wide("Adı değiştir…").as_ptr());
        AppendMenuW(popup, MF_STRING, SUBTRACT_TIME, wide("Süreden çıkar…").as_ptr());
        AppendMenuW(popup, MF_STRING, SET_ICON, wide("Simge seç…").as_ptr());
        AppendMenuW(popup, MF_STRING | if has_custom { 0 } else { MF_GRAYED }, RESET_ICON, wide("Varsayılan kapak").as_ptr());
        AppendMenuW(popup, MF_SEPARATOR, 0, null());
        AppendMenuW(popup, MF_STRING, LINK, wide("HLTB bağla…").as_ptr());
        AppendMenuW(popup, MF_STRING | if can_refresh { 0 } else { MF_GRAYED },
            REFRESH_HLTB, wide("HLTB'den süreyi yenile").as_ptr());
        AppendMenuW(popup, MF_STRING | if has_hltb { 0 } else { MF_GRAYED }, UNLINK, wide("HLTB bağlantısını kes").as_ptr());
        AppendMenuW(popup, MF_STRING, SITE, wide("Siteyi aç").as_ptr());
        let id = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, window, null());
        DestroyMenu(popup);
        if id != 0 {
            command(window, id as usize);
        }
    }
}

fn quit_now(window: HWND) {
    let saved = app(|app| {
        app.sample(awake_ms());
        app.finish_sync();
        app.save_and_report()
    }).unwrap_or(false);
    if saved { unsafe { DestroyWindow(window); } }
    else { info(window, "Süreler diske yazılamadı. Uygulama açık bırakıldı."); }
}

/// Quit, but first offer to send times HLTB has not received yet.
fn quit(window: HWND) {
    let Some((pending, waiting)) = app(|app| {
        if app.quit_after_sync { return (false, true); }
        app.sample(awake_ms());
        app.finish_sync();
        (app.sync.is_some() || (app.sync_pending() && network::has_cookie(&app.dir)), false)
    }) else { return; };
    if waiting {
        return;
    }
    if !pending {
        quit_now(window);
        return;
    }
    let answer = unsafe {
        MessageBoxW(window,
            wide("HowLongToBeat'e gönderilmeyi bekleyen süre var.\n\nEvet: gönderip kapat\nHayır: göndermeden kapat (süre bu bilgisayarda kalır, sonra gönderilir)\nİptal: açık kalsın").as_ptr(),
            wide(TITLE).as_ptr(), MB_YESNOCANCEL | MB_ICONQUESTION)
    };
    match answer {
        IDYES => {
            app(|app| {
                app.quit_after_sync = true;
                if app.save_and_report() {
                    app.start_sync(awake_ms(), true);
                }
                if app.sync.is_some() {
                    app.activity = "HLTB'ye gönderiliyor, bitince kapanacak…".into();
                }
                app.refresh();
            });
        }
        IDNO => quit_now(window),
        _ => {}
    }
}

fn command(window: HWND, id: usize) {
    if id != OPEN && app(|a| a.updates.installing)==Some(true) { info(window,"Güncelleme işleminin bitmesini bekle."); return }
    match id {
        120 => updater::check(window),
        121 => { if let Some(Err(e))=app(|a| a.storage.toggle_update_check()) { info(window,&format!("Ayar kaydedilemedi. {e}")); } },
        122 => updater::start(window),
        OPEN => show(window),
        ADD | ADD_PATH => add_game(window, id == ADD_PATH),
        MERGE_GAME => merge_game(window),
        SHOW_PATHS => {
            if let Some(paths) = app(|a| a.selected().map(|i|
                a.store.games[i].locations().collect::<Vec<_>>().join("\n"))).flatten() {
                info(window, &paths)
            }
        }
        LINK => link_game(window),
        LINK_HAR => link_game_from_har(window),
        RENAME => rename_game(window),
        SUBTRACT_TIME => subtract_game_time(window),
        REFRESH_HLTB => refresh_hltb(window),
        SET_ICON => pick_custom_icon(window),
        RESET_ICON => reset_custom_icon(window),
        UNLINK => unlink_game(window),
        PAUSE => {
            app(|app| {
                let save_now = app.sample(awake_ms());
                app.set_paused(app.any_running() && !app.paused);
                if save_now { app.save_and_report(); }
                app.refresh();
            });
        }
        SYNC => {
            app(|app| {
                let now = awake_ms();
                if !app.sample(now) || app.save_and_report() {
                    app.start_sync(now, true);
                }
                app.refresh();
            });
        }
        SHARE | UNSHARE => sharing(window, id==SHARE),
        STARTUP => toggle_startup(window),
        SITE => unsafe {
            ShellExecuteW(window, wide("open").as_ptr(), wide("https://howlongtobeat.com/").as_ptr(),
                null(), null(), SW_SHOWNORMAL);
        },
        QUIT => quit(window),
        _ => {}
    }
}

fn outer_size(w: i32, h: i32) -> (i32, i32) {
    let mut rc = RECT { left: 0, top: 0, right: w, bottom: h };
    unsafe { AdjustWindowRectEx(&mut rc, WINDOW_STYLE, 0, 0); }
    (rc.right - rc.left, rc.bottom - rc.top)
}

fn monitor_info(rc: &RECT) -> Option<MONITORINFO> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromRect(rc, MONITOR_DEFAULTTONEAREST) };
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info)
}

fn startup_rect(saved: Option<WindowRect>) -> WindowRect {
    if let Some(r) = saved {
        let rc = RECT { left: r.x, top: r.y, right: r.x.saturating_add(r.w.max(1)),
            bottom: r.y.saturating_add(r.h.max(1)) };
        if let Some(info) = monitor_info(&rc) {
            let a = info.rcWork;
            return r.clamp_to_work_area((a.left, a.top, a.right, a.bottom),
                outer_size(gfx::MIN_W, gfx::MIN_H));
        }
    }
    let (w, h) = outer_size(gfx::CLIENT_W, gfx::CLIENT_H);
    WindowRect { x: CW_USEDEFAULT, y: CW_USEDEFAULT, w, h, maximized: false }
}

fn save_placement(window: HWND) {
    if unsafe { IsIconic(window) != 0 || IsWindowVisible(window) == 0 } {
        return;
    }
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default()
    };
    if unsafe { GetWindowPlacement(window, &mut placement) } == 0 {
        return;
    }
    // rcNormalPosition uses workspace coordinates for top-level non-tool windows.
    let rc = placement.rcNormalPosition;
    let Some(info) = monitor_info(&rc) else { return };
    let rect = WindowRect {
        x: rc.left + (info.rcWork.left - info.rcMonitor.left),
        y: rc.top + (info.rcWork.top - info.rcMonitor.top),
        w: rc.right - rc.left, h: rc.bottom - rc.top,
        maximized: unsafe { IsZoomed(window) != 0 },
    };
    app(|app| {
        if app.store.window != Some(rect) {
            app.store.window = Some(rect);
            app.dirty = true;
            app.save_and_report();
        }
    });
}

fn mouse_x(l: LPARAM) -> i32 {
    (l & 0xffff) as i16 as i32
}

fn mouse_y(l: LPARAM) -> i32 {
    ((l >> 16) & 0xffff) as i16 as i32
}

fn invalidate_weekly(window: HWND) {
    if let Some(r) = client_layout(window).weekly {
        let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
        unsafe { InvalidateRect(window, &rc, 0); }
    }
}

fn client_layout(window: HWND) -> gfx::Layout {
    let mut rc = RECT::default();
    unsafe { GetClientRect(window, &mut rc); }
    gfx::Layout::new(rc.right, rc.bottom)
}

fn resize_ui(window: HWND) {
    let layout = client_layout(window);
    let controls = std::iter::once((LIST_ID, layout.list))
        .chain(BUTTONS.map(|(id, _)| id).into_iter().zip(layout.buttons));
    unsafe {
        let mut batch = BeginDeferWindowPos((BUTTONS.len() + 1) as i32);
        for (id, r) in controls {
            if batch.is_null() { break; }
            let child = GetDlgItem(window, id as i32);
            batch = DeferWindowPos(batch, child, null_mut(), r.x, r.y, r.w, r.h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS);
        }
        if !batch.is_null() { EndDeferWindowPos(batch); }
        InvalidateRect(window, null(), 0);
        let list = GetDlgItem(window, LIST_ID as i32);
        if !list.is_null() { InvalidateRect(list, null(), 0); }
    }
}

fn make_ui(window: HWND) {
    let layout = client_layout(window);
    let create = |class: &str, text: &str, flags: u32, id: usize, r: gfx::Rect| {
        unsafe {
            CreateWindowExW(0, wide(class).as_ptr(), wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | flags, r.x, r.y, r.w, r.h, window, id as HMENU,
                GetModuleHandleW(null()), null())
        }
    };
    let list = create(
        "LISTBOX",
        "",
        WS_VSCROLL | WS_TABSTOP | LBS_OWNERDRAWFIXED as u32 | LBS_NOINTEGRALHEIGHT as u32 | LBS_NOTIFY as u32,
        LIST_ID,
        layout.list,
    );
    for ((id, label), rect) in BUTTONS.into_iter().zip(layout.buttons) {
        create("BUTTON", label, WS_TABSTOP | BS_OWNERDRAW as u32, id, rect);
    }
    let reset_btn = unsafe { GetDlgItem(window, RESET_ICON as i32) };
    let pause_btn = unsafe { GetDlgItem(window, PAUSE as i32) };

    app(|app| {
        app.window = window;
        app.list = list;
        app.reset_btn = reset_btn;
        app.pause_btn = pause_btn;
        app.sync_list_count();
    });
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        INSTANCE_VERSION => INSTANCE_GENERATION as LRESULT,
        WM_GETMINMAXINFO if l != 0 => {
            let info = unsafe { &mut *(l as *mut MINMAXINFO) };
            let (x, y) = outer_size(gfx::MIN_W, gfx::MIN_H);
            info.ptMinTrackSize = POINT { x, y };
            0
        }
        WM_ENTERSIZEMOVE => {
            app(|app| app.sizing = true);
            0
        }
        WM_EXITSIZEMOVE => {
            app(|app| app.sizing = false);
            save_placement(window);
            0
        }
        WM_SIZE => {
            if w as u32 != SIZE_MINIMIZED {
                resize_ui(window);
                if !app(|app| app.sizing).unwrap_or(true) {
                    save_placement(window);
                }
            }
            0
        }
        WM_CREATE => {
            make_ui(window);
            unsafe { SetTimer(window, 1, POLL_MS, None); }
            0
        }
        WM_MEASUREITEM if l != 0 => {
            let mis = unsafe { &mut *(l as *mut MEASUREITEMSTRUCT) };
            if mis.CtlID == LIST_ID as u32 {
                mis.itemHeight = gfx::ROW_H as u32;
                return 1;
            }
            0
        }
        WM_DRAWITEM if l != 0 => {
            let dis = unsafe { &*(l as *const DRAWITEMSTRUCT) };
            if dis.CtlType == ODT_LISTBOX && dis.CtlID == LIST_ID as u32 {
                if dis.itemID != u32::MAX {
                    let drawn = try_app(|app| {
                        let idx = dis.itemID as usize;
                        if idx < app.store.games.len() {
                            let selected = app.selected() == Some(idx);
                            app.ensure_ui();
                            if let (Some(ui), Some(game)) = (&mut app.ui, app.store.games.get(idx)) {
                                ui.draw_list_item(dis, app.storage.assets(), game, selected);
                            }
                        }
                    });
                    if drawn.is_err() {
                        unsafe { InvalidateRect(dis.hwndItem, &dis.rcItem, 0); }
                    }
                }
                return 1;
            }
            if dis.CtlType == ODT_BUTTON {
                let drawn = try_app(|app| {
                    app.ensure_ui();
                    if let Some(ui) = &mut app.ui {
                        ui.draw_button(dis);
                    }
                });
                if drawn.is_err() {
                    unsafe { InvalidateRect(dis.hwndItem, null(), 0); }
                }
                return 1;
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let day = client_layout(window).weekly_day_at(mouse_x(l), mouse_y(l));
            let changed = app(|app| {
                let changed = app.week_hover != day;
                app.week_hover = day;
                changed
            }).unwrap_or(false);
            if changed {
                if day.is_some() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut track); }
                }
                invalidate_weekly(window);
            }
            0
        }
        WM_MOUSELEAVE => {
            if app(|app| app.week_hover.take().is_some()).unwrap_or(false) {
                invalidate_weekly(window);
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(day) = client_layout(window).weekly_day_at(mouse_x(l), mouse_y(l)) {
                app(|app| {
                    app.week_pinned = if app.week_pinned == Some(day) { None } else { Some(day) };
                });
                invalidate_weekly(window);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { zeroed() };
            let hdc = unsafe { BeginPaint(window, &mut ps) };
            if !hdc.is_null() && unsafe { IsWindowVisible(window) } != 0 {
                let mut rc: RECT = unsafe { zeroed() };
                unsafe { GetClientRect(window, &mut rc); }
                let cw = (rc.right - rc.left).max(1);
                let ch = (rc.bottom - rc.top).max(1);
                let painted = try_app(|app| {
                    app.ensure_ui();
                    let any_running = app.any_running();
                    let (eyebrow, hero) = app.hero_game();
                    let hero = hero.map(|index| &app.store.games[index]);
                    let tracking_status = app.tracking_status();
                    let activity = app.sync_wait_ms(awake_ms()).map(|ms| {
                        format!("HLTB'ye {} dk sonra gönderilecek", ms.div_ceil(60_000))
                    });
                    if let Some(ui) = &mut app.ui {
                        ui.week_day = app.week_hover.or(app.week_pinned);
                        ui.paint_window(hdc, cw, ch, eyebrow, hero, any_running, tracking_status,
                            &app.store.games, local_day(), activity.as_deref().unwrap_or(&app.activity));
                    }
                });
                if painted.is_err() {
                    unsafe { InvalidateRect(window, null(), 0); }
                }
            }
            unsafe { EndPaint(window, &ps); }
            0
        }
        WM_CTLCOLORLISTBOX => {
            try_app(|app| app.ui.as_ref().map(|ui| ui.br_cream as LRESULT))
                .ok().flatten().flatten()
                .unwrap_or_else(|| unsafe { DefWindowProcW(window, msg, w, l) })
        }
        WM_SHOWWINDOW => {
            if w != 0 {
                app(|app| app.refresh());
            } else if l == 0 {
                app(|app| app.release_ui());
            }
            unsafe { DefWindowProcW(window, msg, w, l) }
        }
        WM_CONTEXTMENU => {
            let target = w as HWND;
            let is_list = app(|app| !app.list.is_null() && target == app.list).unwrap_or(false);
            if is_list {
                row_context_menu(window, l);
                return 0;
            }
            unsafe { DefWindowProcW(window, msg, w, l) }
        }
        WM_COMMAND => {
            let id = w & 0xffff;
            let notify = (w >> 16) as u32;
            if id == LIST_ID {
                if notify == LBN_SELCHANGE {
                    app(|app| app.refresh());
                }
            } else if notify == 0 {
                command(window, id);
            }
            0
        }
        WM_APP_COVER_READY => {
            app(|app| {
                app.finish_cover_fetch();
                if unsafe { IsWindowVisible(window) } != 0 {
                    app.refresh();
                }
            });
            0
        }
        TRAY => {
            match l as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show(window),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
                _ => {}
            }
            0
        }
        WM_TIMER => {
            updater::poll(window);
            let visible = unsafe { IsWindowVisible(window) } != 0;
            let available = unsafe { IsWindowEnabled(window) } != 0;
            let linked = app(|app| {
                let now = awake_ms();
                let save_now = app.sample(now);
                app.finish_sync();
                app.finish_cover_fetch();
                if app.storage.due(now) || save_now || now.saturating_sub(app.saved) >= CHECKPOINT_MS {
                    app.save_and_report();
                }
                let linked = match app.linking.as_ref().filter(|_| available).map(Receiver::try_recv) {
                    Some(Ok(Ok(LinkResult::Refresh { index, seconds }))) => {
                        app.linking = None;
                        app.apply_hltb_refresh(index, seconds).err().map(Err)
                    }
                    Some(Ok(Ok(LinkResult::Connect(link)))) => {
                        app.linking = None;
                        app.activity = "Takip açık".into();
                        Some(Ok(link))
                    }
                    Some(Ok(Err(error))) => {
                        app.linking = None;
                        Some(Err(error))
                    }
                    Some(Err(mpsc::TryRecvError::Disconnected)) => {
                        app.linking = None;
                        Some(Err("HowLongToBeat bağlantı işlemi kesildi.".into()))
                    }
                    _ => None,
                };
                if let Some(Err(error)) = &linked {
                    app.activity = error.clone();
                } else if linked.is_none() && available {
                    app.start_sync(now, false);
                }
                if visible { app.refresh(); }
                linked
            }).flatten();
            for (title, text) in app(|app| std::mem::take(&mut app.notices)).unwrap_or_default() {
                balloon(window, &title, &text);
            }
            let quit_state = app(|app| {
                if !app.quit_after_sync || app.sync.is_some() { return None; }
                app.quit_after_sync = false;
                Some(app.sync_error.take())
            }).flatten();
            match quit_state {
                Some(None) => { quit_now(window); return 0; }
                Some(Some(error)) => info(window, &format!(
                    "HowLongToBeat'e gönderilemedi: {error}\n\nUygulama açık kalıyor, süre bu bilgisayarda duruyor.")),
                None => {}
            }
            match linked {
                Some(Ok(link)) => confirm_link(window, link),
                Some(Err(error)) => info(window, &error),
                None => {}
            }
            0
        }
        WM_CLOSE => {
            if tray(window, NIM_MODIFY) {
                unsafe { ShowWindow(window, SW_HIDE); }
                app(|app| app.release_ui());
                notify_background(window);
            } else {
                command(window, QUIT);
            }
            0
        }
        WM_ENDSESSION if w != 0 => {
            app(|app| { app.sample(awake_ms()); app.save_and_report(); });
            0
        }
        WM_DESTROY => {
            app(|app| app.release_ui());
            tray(window, NIM_DELETE);
            unsafe { PostQuitMessage(0); }
            0
        }
        _ => {
            if msg != 0 && TASKBAR_CREATED.get() == Some(&msg) {
                tray(window, NIM_ADD);
                return 0;
            }
            unsafe { DefWindowProcW(window, msg, w, l) }
        }
    }
}

fn instance_lock() -> io::Result<(Handle, bool)> {
    let mutex = unsafe { CreateMutexW(null(), 0, wide("Local\\OyunSaat.SingleInstance").as_ptr()) };
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    Ok((Handle(mutex), existing))
}

fn resolve_running_instance() -> bool {
    let window = unsafe { FindWindowW(wide(CLASS).as_ptr(), null()) };
    if window.is_null() {
        info(null_mut(), "Oyun Saat zaten çalışıyor veya başlatılıyor.");
        return false;
    }
    let mut generation = 0;
    let answered = unsafe {
        SendMessageTimeoutW(window, INSTANCE_VERSION, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK,
            1_000, &mut generation)
    };
    if answered == 0 {
        info(null_mut(), "Açık Oyun Saat yanıt vermedi. Sistem tepsisinden Çıkış yapıp tekrar dene.");
        return false;
    }
    if generation >= INSTANCE_GENERATION {
        unsafe { PostMessageW(window, WM_COMMAND, OPEN, 0); }
        return false;
    }

    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process_id); }
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, process_id) };
    if process.is_null() {
        info(null_mut(), "Eski Oyun Saat’i sistem tepsisinden kapatıp yeni sürümü tekrar aç.");
        return false;
    }
    let process = Handle(process);
    let question = "Oyun Saat’in eski sürümü sistem tepsisinde açık. Süreleri kaydedip eski sürümü kapatalım ve yeni sürümü açalım mı?";
    let answer = unsafe {
        MessageBoxW(null_mut(), wide(question).as_ptr(), wide(TITLE).as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_SETFOREGROUND)
    };
    if answer != IDYES {
        return false;
    }
    unsafe { PostMessageW(window, WM_COMMAND, QUIT, 0); }
    if unsafe { WaitForSingleObject(process.0, 5_000) } == WAIT_OBJECT_0 {
        return true;
    }
    info(null_mut(), "Eski Oyun Saat henüz kapanmadı. Sistem tepsisinden Çıkış yapıp yeni sürümü tekrar aç.");
    false
}

pub fn run() {
    updater::startup();
    let Ok((mutex, existing)) = instance_lock() else {
        return info(null_mut(), "Oyun Saat başlatılamadı.");
    };
    let _mutex = if existing {
        drop(mutex);
        if !resolve_running_instance() {
            return;
        }
        match instance_lock() {
            Ok((mutex, false)) => mutex,
            _ => return info(null_mut(), "Yeni Oyun Saat için yeniden açmayı dene."),
        }
    } else {
        mutex
    };
    let state = match App::open() {
        Ok(state) => state,
        Err(error) => return info(null_mut(), &format!("Oyun Saat verileri açılamadı. {error}")),
    };
    let rect = startup_rect(state.store.window);
    let title = wide(&state.storage.title(TITLE));
    let warn = state.storage.offline;
    APP.with(|app| *app.borrow_mut() = Some(state));
    TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
    let class = wide(CLASS);
    let instance = unsafe { GetModuleHandleW(null()) };
    let definition = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc), hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hIcon: app_icon(unsafe { GetSystemMetrics(SM_CXICON) }),
        hIconSm: app_icon(unsafe { GetSystemMetrics(SM_CXSMICON) }),
        hbrBackground: null_mut(),
        ..unsafe { zeroed() }
    };
    if unsafe { RegisterClassExW(&definition) } == 0 { return info(null_mut(), "Pencere kaydedilemedi."); }
    let window = unsafe { CreateWindowExW(0, class.as_ptr(), title.as_ptr(),
        WINDOW_STYLE, rect.x, rect.y, rect.w, rect.h, null_mut(), null_mut(), instance, null()) };
    if window.is_null() { return info(null_mut(), "Pencere oluşturulamadı."); }
    let in_tray = tray(window, NIM_ADD);
    if !std::env::args_os().any(|arg| arg == "--tray") || !in_tray {
        show(window);
    }
    if warn { info(window,crate::storage::WARNING) }
    let mut message: MSG = unsafe { zeroed() };
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        unsafe {
            if IsDialogMessageW(window, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
