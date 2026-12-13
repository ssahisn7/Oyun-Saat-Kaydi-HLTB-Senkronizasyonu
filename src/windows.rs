mod browser;
mod dialog;
mod network;

use crate::{hltb, model::{Game, Link, Store}};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{mpsc::{self, Receiver}, OnceLock};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{GetStockObject, InvalidateRect, DEFAULT_GUI_FONT},
    System::{Diagnostics::ToolHelp::*, LibraryLoader::GetModuleHandleW, Registry::*,
        WindowsProgramming::QueryUnbiasedInterruptTime, Threading::*},
    Storage::FileSystem::*,
    UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::IsWindowEnabled, Shell::*, WindowsAndMessaging::*},
};

const TITLE: &str = concat!("Oyun Saat ", env!("CARGO_PKG_VERSION"));
const CLASS: &str = "OyunSaat.Main";
const TRAY: u32 = WM_APP + 1;
const INSTANCE_VERSION: u32 = WM_APP + 40;
const INSTANCE_GENERATION: usize = 4;
const OPEN: usize = 100;
const ADD: usize = 101;
const LINK: usize = 102;
const SYNC: usize = 103;
const STARTUP: usize = 104;
const QUIT: usize = 105;
const SITE: usize = 106;
const UNLINK: usize = 107;
const RENAME: usize = 108;
const LINK_HAR: usize = 109;
const BROWSER_PROFILE: &str = "hltb-browser";
const POLL_MS: u32 = 3_000;
const CHECKPOINT_MS: u64 = 30_000;
const RETRY_MS: u64 = 300_000;

static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

struct App {
    store: Store,
    dir: PathBuf,
    list: HWND,
    status: HWND,
    started: u64,
    saved: u64,
    retry_at: u64,
    dirty: bool,
    activity: String,
    sync: Option<Receiver<Vec<SyncResult>>>,
    linking: Option<Receiver<Result<PendingLink, String>>>,
}

struct PendingLink {
    index: usize,
    link: Link,
    title: String,
    cookie: String,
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

fn info(window: HWND, text: &str) {
    unsafe { MessageBoxW(window, wide(text).as_ptr(), wide(TITLE).as_ptr(), MB_OK); }
}

fn awake_ms() -> u64 {
    let mut ticks = 0;
    unsafe { QueryUnbiasedInterruptTime(&mut ticks); }
    ticks / 10_000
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
        let store = match fs::read(dir.join("games.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Store::default(),
            Err(error) => return Err(error),
        };
        let now = awake_ms();
        Ok(Self {
            store, dir, list: null_mut(), status: null_mut(),
            started: now, saved: now, retry_at: 0, dirty: false,
            activity: "Takip açık".into(), sync: None, linking: None,
        })
    }

    fn save(&mut self) -> io::Result<()> {
        if self.dirty {
            replace(&self.dir.join("games.json"), &serde_json::to_vec(&self.store)?)?;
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
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
        usize::try_from(index).ok().filter(|index| *index < self.store.games.len())
    }

    fn refresh(&self) {
        let selected = self.selected();
        unsafe {
            SendMessageW(self.list, WM_SETREDRAW, 0, 0);
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
            for game in &self.store.games {
                let seconds = game.played_ms / 1000;
                let active = if game.running { "   • Oynanıyor" } else { "" };
                let sync = match &game.hltb {
                    Some(link) if link.target(game.played_ms) > link.confirmed_seconds => "   • HLTB bekliyor",
                    Some(_) => "   • HLTB bağlı",
                    None => "",
                };
                let text = format!("{}   {:02}:{:02}:{:02}{active}{sync}", game.name(),
                    seconds / 3600, seconds / 60 % 60, seconds % 60);
                SendMessageW(self.list, LB_ADDSTRING, 0, wide(&text).as_ptr() as isize);
            }
            if let Some(selected) = selected {
                SendMessageW(self.list, LB_SETCURSEL, selected, 0);
            }
            SendMessageW(self.list, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.list, null(), 1);
            SetWindowTextW(self.status, wide(&self.activity).as_ptr());
        }
    }

    fn sample(&mut self, now: u64) -> bool {
        if self.store.games.is_empty() {
            self.started = now;
            return false;
        }
        let snapshot = running_games(&self.store.games);
        // Cap delayed samples, for example if a modal dialog temporarily stalls the UI.
        let elapsed = now.saturating_sub(self.started).min(u64::from(POLL_MS) + 1000);
        self.started = now;
        let Ok(running) = snapshot else {
            for game in &mut self.store.games {
                game.running = false;
            }
            return false;
        };
        let mut closed = false;
        for (index, game) in self.store.games.iter_mut().enumerate() {
            let before = game.played_ms;
            closed |= game.observe(running.contains(&index), elapsed);
            self.dirty |= game.played_ms != before;
        }
        closed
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
        for entry in outcome {
            match entry.result {
                Ok(()) => {
                    if let Some(link) = self.store.games.iter_mut()
                        .filter_map(|game| game.hltb.as_mut())
                        .find(|link| link.record_id == entry.record_id && link.user_id == entry.user_id)
                    {
                        link.confirmed_seconds = entry.seconds;
                        link.pending_seconds = None;
                        self.dirty = true;
                    }
                }
                Err(message) => error = Some(message),
            }
        }
        if error.is_none() {
            self.retry_at = 0;
        }
        self.activity = error.unwrap_or_else(|| "HowLongToBeat süreleri güncellendi.".into());
        self.save_and_report();
    }

    fn start_sync(&mut self, now: u64, force: bool) {
        if self.sync.is_some() || self.linking.is_some() || (!force && now < self.retry_at) {
            return;
        }
        if self.store.games.iter().any(|game| game.running) {
            if force {
                self.activity = "Gönderim, açık oyunlar kapandıktan sonra yapılır.".into();
            }
            return;
        }
        if !self.store.games.iter().any(|game| game.hltb.as_ref().is_some_and(|link| {
            link.target(game.played_ms) > link.confirmed_seconds
        })) {
            if force { self.activity = "Gönderilmeyi bekleyen bağlı oyun yok.".into(); }
            return;
        }
        if !network::has_cookie(&self.dir) {
            if force { self.activity = "HowLongToBeat oturumu kapalı. Önce hesabına giriş yap.".into(); }
            return;
        }
        let mut jobs = Vec::new();
        for game in &mut self.store.games {
            let Some(link) = game.hltb.as_mut() else { continue; };
            let target = link.target(game.played_ms);
            if target > link.confirmed_seconds && link.pending_seconds.is_none() {
                link.pending_seconds = Some(target);
                self.dirty = true;
            }
            if let Some(pending) = link.pending_seconds {
                jobs.push((link.clone(), pending));
            }
        }
        if jobs.is_empty() {
            if force { self.activity = "Gönderilmeyi bekleyen bağlı oyun yok.".into(); }
            return;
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
    let names: Vec<_> = games.iter().map(|game| game.file_name().encode_utf16().collect::<Vec<_>>()).collect();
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
                        let exe = wide(&game.exe);
                        if ord_eq(&path[..length as usize], &exe[..exe.len() - 1]) {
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

fn add_game(window: HWND) {
    let Some(path) = choose_file(window, "Oyun programı\0*.exe\0") else { return; };
    let Some(path) = path.to_str() else {
        return info(window, "Bu dosya yolu desteklenmiyor.");
    };
    if !Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
        return info(window, "Oyunun .exe dosyasını seç.");
    }
    let exe = wide(path);
    app(|app| {
        if app.store.games.iter().any(|game| {
            let previous = wide(&game.exe);
            ord_eq(&previous[..previous.len() - 1], &exe[..exe.len() - 1])
        }) {
            app.activity = "Bu oyun zaten listede.".into();
        } else {
            app.store.games.push(Game { exe: path.into(), display_name: None, played_ms: 0, hltb: None, running: false });
            app.dirty = true;
            app.activity = "Oyun eklendi. Mevcut kısayolundan açabilirsin.".into();
            app.save_and_report();
        }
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
            .map(|(link, title)| PendingLink { index, link, title, cookie });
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
        if app.sync.is_some() {
            return Err("Gönderim sürüyor. Bitmesini bekle.".into());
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
        let current = &mut game.hltb;
        let same_link = current.as_ref().is_some_and(|previous| {
            previous.record_id == link.record_id && previous.user_id == link.user_id
                && previous.game_id == link.game_id
        });
        if !same_link {
            *current = Some(link);
            app.dirty = true;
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
        if app.sync.is_none() {
            app.store.games[index].hltb = None;
            app.dirty = true;
            app.activity = "HowLongToBeat bağlantısı kaldırıldı.".into();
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

fn tray(window: HWND, operation: u32) -> bool {
    let mut data = tray_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TRAY;
    data.hIcon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
    let title = wide(TITLE);
    data.szTip[..title.len()].copy_from_slice(&title);
    unsafe { Shell_NotifyIconW(operation, &data) != 0 }
}

fn notify_background(window: HWND) {
    let mut data = tray_data(window);
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    let title = wide("Oyun Saat arka planda açık");
    let message = wide("Oyun süreleri kaydedilmeye devam ediyor. Tamamen kapatmak için sistem tepsisindeki Oyun Saat simgesine sağ tıklayıp Çıkış’ı seç.");
    data.szInfoTitle[..title.len()].copy_from_slice(&title);
    data.szInfo[..message.len()].copy_from_slice(&message);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data); }
}

fn show(window: HWND) {
    unsafe {
        ShowWindow(window, SW_RESTORE);
        SetForegroundWindow(window);
    }
}

fn menu(window: HWND) {
    unsafe {
        let popup = CreatePopupMenu();
        if popup.is_null() { return; }
        for (id, text) in [
            (OPEN, "Oyun Saat'i aç"), (SYNC, "HowLongToBeat'e gönder"),
            (STARTUP, "Windows ile başlatmayı değiştir"),
            (LINK_HAR, "Seçili oyunu HAR dosyasıyla bağla"), (QUIT, "Çıkış")
        ] {
            AppendMenuW(popup, MF_STRING, id, wide(text).as_ptr());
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

fn command(window: HWND, id: usize) {
    match id {
        OPEN => show(window),
        ADD => add_game(window),
        LINK => link_game(window),
        LINK_HAR => link_game_from_har(window),
        RENAME => rename_game(window),
        UNLINK => unlink_game(window),
        SYNC => { app(|app| { app.start_sync(awake_ms(), true); app.refresh(); }); }
        STARTUP => toggle_startup(window),
        SITE => unsafe {
            ShellExecuteW(window, wide("open").as_ptr(), wide("https://howlongtobeat.com/").as_ptr(),
                null(), null(), SW_SHOWNORMAL);
        },
        QUIT => {
            let saved = app(|app| {
                app.sample(awake_ms());
                app.finish_sync();
                app.save_and_report()
            }).unwrap_or(false);
            if saved { unsafe { DestroyWindow(window); } }
            else { info(window, "Süreler diske yazılamadı. Uygulama açık bırakıldı."); }
        }
        _ => {}
    }
}

fn make_ui(window: HWND) {
    let create = |class: &str, text: &str, flags: u32, id: usize, x: i32, y: i32, width: i32, height: i32| {
        unsafe {
            let control = CreateWindowExW(0, wide(class).as_ptr(), wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | flags, x, y, width, height, window, id as HMENU,
                GetModuleHandleW(null()), null());
            SendMessageW(control, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
            control
        }
    };
    let list = create("LISTBOX", "", WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOINTEGRALHEIGHT as u32,
        0, 12, 44, 568, 232);
    create("BUTTON", "Oyun ekle…", WS_TABSTOP, ADD, 12, 10, 88, 26);
    create("BUTTON", "Adı değiştir…", WS_TABSTOP, RENAME, 106, 10, 92, 26);
    create("BUTTON", "HLTB bağla…", WS_TABSTOP, LINK, 204, 10, 94, 26);
    create("BUTTON", "Gönder", WS_TABSTOP, SYNC, 304, 10, 62, 26);
    create("BUTTON", "Siteyi aç", WS_TABSTOP, SITE, 372, 10, 66, 26);
    create("BUTTON", "HLTB bağlantısını kes", WS_TABSTOP, UNLINK, 444, 10, 136, 26);
    let status = create("STATIC", "", 0, 0, 12, 287, 568, 35);
    app(|app| {
        app.list = list;
        app.status = status;
        app.refresh();
    });
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        INSTANCE_VERSION => INSTANCE_GENERATION as LRESULT,
        WM_CREATE => {
            make_ui(window);
            unsafe { SetTimer(window, 1, POLL_MS, None); }
            0
        }
        WM_COMMAND => { command(window, w & 0xffff); 0 }
        TRAY => {
            match l as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show(window),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
                _ => {}
            }
            0
        }
        WM_TIMER => {
            let visible = unsafe { IsWindowVisible(window) } != 0;
            let available = unsafe { IsWindowEnabled(window) } != 0;
            let linked = app(|app| {
                let now = awake_ms();
                let closed = app.sample(now);
                app.finish_sync();
                if closed || now.saturating_sub(app.saved) >= CHECKPOINT_MS {
                    app.save_and_report();
                }
                let linked = match app.linking.as_ref().filter(|_| available).map(Receiver::try_recv) {
                    Some(Ok(result)) => {
                        app.linking = None;
                        Some(result)
                    }
                    Some(Err(mpsc::TryRecvError::Disconnected)) => {
                        app.linking = None;
                        Some(Err("HowLongToBeat bağlantı işlemi kesildi.".into()))
                    }
                    _ => None,
                };
                if linked.is_some() {
                    app.activity = "Takip açık".into();
                } else if available {
                    app.start_sync(now, false);
                }
                if visible { app.refresh(); }
                linked
            }).flatten();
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
    APP.with(|app| *app.borrow_mut() = Some(state));
    TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
    let class = wide(CLASS);
    let instance = unsafe { GetModuleHandleW(null()) };
    let definition = WNDCLASSW {
        lpfnWndProc: Some(window_proc), hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hIcon: unsafe { LoadIconW(null_mut(), IDI_APPLICATION) },
        hbrBackground: (windows_sys::Win32::Graphics::Gdi::COLOR_WINDOW as usize + 1) as _,
        ..unsafe { zeroed() }
    };
    if unsafe { RegisterClassW(&definition) } == 0 { return info(null_mut(), "Pencere kaydedilemedi."); }
    let window = unsafe { CreateWindowExW(0, class.as_ptr(), wide(TITLE).as_ptr(),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, CW_USEDEFAULT, CW_USEDEFAULT,
        608, 364, null_mut(), null_mut(), instance, null()) };
    if window.is_null() { return info(null_mut(), "Pencere oluşturulamadı."); }
    let in_tray = tray(window, NIM_ADD);
    if !std::env::args_os().any(|arg| arg == "--tray") || !in_tray {
        show(window);
    }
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
