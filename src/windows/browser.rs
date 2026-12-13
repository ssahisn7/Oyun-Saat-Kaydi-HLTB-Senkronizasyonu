mod webview;

use super::{dialog, wide};
use crate::hltb::{edit_id, webview_cookie};
use std::{
    path::Path,
    ptr::null,
    sync::mpsc::{self, Sender},
};
use webview::{Com, Controller};
use windows_sys::Win32::{
    Foundation::*,
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

const READY: u32 = WM_APP + 33;
const DEADLINE: usize = 1;
const STARTUP_TIMEOUT_MS: u32 = 20_000;
const COOKIE_TIMEOUT_MS: u32 = 12_000;
const HOME: usize = 31;
const FOOTER: i32 = 86;
const HLTB: &str = "https://howlongtobeat.com";

enum Event {
    Environment(Result<Com, i32>),
    Controller(Result<Com, i32>),
    Cookies(u64, Result<String, String>),
}

fn publish(window: HWND, sender: &Sender<Event>, event: Event) {
    if sender.send(event).is_ok() {
        unsafe { PostMessageW(window, READY, 0, 0); }
    }
}

pub fn choose(parent: HWND, profile: &Path) -> Result<Option<(u64, String)>, String> {
    let initialized = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    if initialized < 0 {
        return Err(format!("HowLongToBeat giriş penceresi başlatılamadı (0x{:08X}).", initialized as u32));
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) { unsafe { CoUninitialize(); } }
    }
    let _apartment = Apartment;
    let window = dialog::create(parent, "OyunSaat.HowLongToBeat", "HowLongToBeat • howlongtobeat.com",
        1000, 740, Some(window_proc), true);
    if window.is_null() {
        return Err("HowLongToBeat penceresi oluşturulamadı.".into());
    }
    let status = dialog::control(window, "STATIC", "HowLongToBeat açılıyor…",
        0, 0, [12, 6, 940, 22]);
    let bind = dialog::control(window, "BUTTON", "Bu kaydı bağla", WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        IDOK as usize, [12, 42, 142, 30]);
    let home = dialog::control(window, "BUTTON", "HowLongToBeat ana sayfası", WS_TABSTOP,
        HOME, [164, 42, 192, 30]);
    dialog::control(window, "BUTTON", "İptal", WS_TABSTOP, IDCANCEL as usize, [366, 42, 78, 30]);
    unsafe { EnableWindow(bind, 0); EnableWindow(home, 0); }

    let modal = dialog::Modal::open(parent, window);
    let (sender, receiver) = mpsc::channel();
    let events = sender.clone();
    webview::start(profile, move |result| publish(window, &events, Event::Environment(result)))?;
    arm_timeout(window, STARTUP_TIMEOUT_MS)?;
    let mut controller = None::<Controller>;
    let mut collecting = false;
    while let Some(mut message) = modal.next() {
        match (message.hwnd == window, message.message) {
            (true, READY) => {
                while let Ok(event) = receiver.try_recv() {
                    match event {
                        Event::Environment(result) => {
                            let environment = result.map_err(webview::startup_error)?;
                            let events = sender.clone();
                            webview::attach(&environment, window, move |result| {
                                publish(window, &events, Event::Controller(result));
                            }).map_err(|code| error("HowLongToBeat penceresi açılamadı", code))?;
                        }
                        Event::Controller(result) => {
                            let object = result.map_err(|code| error("HowLongToBeat penceresi açılamadı", code))?;
                            let view = Controller::new(object)
                                .map_err(|code| error("HowLongToBeat penceresi açılamadı", code))?;
                            unsafe { KillTimer(window, DEADLINE); }
                            resize(window, status, &view);
                            view.navigate(&format!("{HLTB}/login"))
                                .map_err(|code| error("HowLongToBeat açılmadı", code))?;
                            controller = Some(view);
                            set_status(status, "Giriş yap, profilinde oyunun Düzenle sayfasını aç ve Bu kaydı bağla düğmesine bas.");
                            unsafe { EnableWindow(bind, 1); EnableWindow(home, 1); }
                        }
                        Event::Cookies(record, result) => match result {
                            Ok(cookie) => return Ok(Some((record, cookie))),
                            Err(message) => {
                                unsafe { KillTimer(window, DEADLINE); }
                                collecting = false;
                                set_status(status, &message);
                                unsafe { EnableWindow(bind, 1); EnableWindow(home, 1); }
                            }
                        },
                    }
                }
            }
            (true, dialog::ACTION) if !collecting => {
                let Some(view) = &controller else { continue; };
                let Some(record) = view.source().ok().and_then(|url| edit_id(&url)) else {
                    set_status(status, "Önce HowLongToBeat profilindeki oyunun Düzenle sayfasını aç.");
                    continue;
                };
                let events = sender.clone();
                match view.cookies(record, move |result| {
                    let result = result.map_err(|code| error("Oturum okunamadı", code))
                        .and_then(|data| webview_cookie(&data).map_err(str::to_owned));
                    publish(window, &events, Event::Cookies(record, result));
                }) {
                    Ok(()) => {
                        collecting = true;
                        arm_timeout(window, COOKIE_TIMEOUT_MS)?;
                        set_status(status, "Oturum kontrol ediliyor…");
                        unsafe { EnableWindow(bind, 0); EnableWindow(home, 0); }
                    }
                    Err(code) => set_status(status, &error("Oturum okunamadı", code)),
                }
            }
            (true, WM_TIMER) if message.wParam == DEADLINE => {
                let text = if collecting {
                    "HowLongToBeat oturumu zamanında okunamadı. Bağlantıyı yeniden açıp dene."
                } else if controller.is_none() {
                    "Microsoft WebView2 giriş penceresi 20 saniye içinde açılmadı. WebView2 Runtime’ı kontrol edip tekrar dene."
                } else {
                    continue;
                };
                return Err(text.into());
            }
            (true, WM_APP_CANCEL) => break,
            (true, WM_APP_HOME) => {
                if let Some(view) = &controller {
                    let _ = view.navigate(&format!("{HLTB}/"));
                }
            }
            (true, WM_APP_RESIZE) => {
                if let Some(view) = &controller { resize(window, status, view); }
            }
            _ => modal.dispatch(&mut message),
        }
    }
    Ok(None)
}

fn arm_timeout(window: HWND, delay: u32) -> Result<(), String> {
    if unsafe { SetTimer(window, DEADLINE, delay, None) } == 0 {
        return Err("WebView2 zaman aşımı ayarlanamadı.".into());
    }
    Ok(())
}

fn set_status(control: HWND, text: &str) {
    unsafe { SetWindowTextW(control, wide(text).as_ptr()); }
}

fn resize(window: HWND, label: HWND, view: &Controller) {
    let mut bounds = RECT::default();
    if unsafe { GetClientRect(window, &mut bounds) } != 0 {
        unsafe { MoveWindow(label, 12, 6, (bounds.right - 24).max(0), 36, 1); }
        bounds.top = FOOTER.min(bounds.bottom);
        view.resize(bounds);
    }
}

const WM_APP_HOME: u32 = WM_APP + 34;
const WM_APP_CANCEL: u32 = WM_APP + 35;
const WM_APP_RESIZE: u32 = WM_APP + 36;
unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COMMAND && w & 0xffff == HOME {
        unsafe { PostMessageW(window, WM_APP_HOME, 0, 0); }
        return 0;
    }
    // Close the controller before destroying the window that hosts it.
    if msg == WM_CLOSE || (msg == WM_COMMAND && w & 0xffff == IDCANCEL as usize) {
        unsafe { PostMessageW(window, WM_APP_CANCEL, 0, 0); }
        return 0;
    }
    if msg == WM_SIZE {
        unsafe { PostMessageW(window, WM_APP_RESIZE, 0, 0); }
    }
    if msg == WM_GETMINMAXINFO && l != 0 {
        let info = unsafe { &mut *(l as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = 650;
        info.ptMinTrackSize.y = 420;
    }
    unsafe { dialog::procedure(window, msg, w, l) }
}

fn error(message: &str, code: i32) -> String {
    format!("{message} (0x{:08X}).", code as u32)
}
