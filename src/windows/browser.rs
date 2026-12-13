mod webview;

use super::{dialog, wide};
use crate::hltb::{edit_id, restore_cookie_params, webview_cookie};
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
const STARTUP_DEADLINE: usize = 1;
const COOKIE_DEADLINE: usize = 2;
const STARTUP_TIMEOUT_MS: u32 = 20_000;
const COOKIE_TIMEOUT_MS: u32 = 12_000;
const HOME: usize = 31;
const LOGIN: usize = 32;
const FOOTER: i32 = 86;
const HLTB: &str = "https://howlongtobeat.com";

enum Event {
    Environment(Result<Com, i32>),
    Controller(Result<Com, i32>),
    BrowserSession(bool),
    Restored(bool),
    Cookies(u64, Result<String, String>),
}

fn publish(window: HWND, sender: &Sender<Event>, event: Event) {
    if sender.send(event).is_ok() {
        unsafe { PostMessageW(window, READY, 0, 0); }
    }
}

pub fn choose(parent: HWND, profile: &Path, saved_cookie: Option<&str>) -> Result<Option<(u64, String)>, String> {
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
    let login = dialog::control(window, "BUTTON", "Giriş yap / yenile", WS_TABSTOP,
        LOGIN, [366, 42, 132, 30]);
    dialog::control(window, "BUTTON", "İptal", WS_TABSTOP, IDCANCEL as usize, [508, 42, 78, 30]);
    let controls = [bind, home, login];
    enable(&controls, false);

    let modal = dialog::Modal::open(parent, window);
    let (sender, receiver) = mpsc::channel();
    let events = sender.clone();
    webview::start(profile, move |result| publish(window, &events, Event::Environment(result)))?;
    arm_timeout(window, STARTUP_DEADLINE, STARTUP_TIMEOUT_MS)?;
    let mut controller = None::<Controller>;
    let mut collecting = false;
    let mut navigating = false;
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
                            resize(window, status, &view);
                            let events = sender.clone();
                            if view.cookies(None, move |result| {
                                let existing = result.is_ok_and(|data| webview_cookie(&data).is_ok());
                                publish(window, &events, Event::BrowserSession(existing));
                            }).is_err() {
                                publish(window, &sender, Event::BrowserSession(false));
                            }
                            controller = Some(view);
                        }
                        Event::BrowserSession(true) if !navigating => {
                            publish(window, &sender, Event::Restored(true));
                        }
                        Event::BrowserSession(false) if !navigating => {
                            let params = saved_cookie.and_then(|cookie| restore_cookie_params(cookie).ok());
                            let result = controller.as_ref().zip(params).is_some_and(|(view, params)| {
                                let events = sender.clone();
                                view.restore_cookies(&params, move |result| {
                                    publish(window, &events, Event::Restored(devtools_succeeded(result)));
                                }).is_ok()
                            });
                            if !result {
                                publish(window, &sender, Event::Restored(false));
                            }
                        }
                        Event::Restored(restored) if !navigating => {
                            if let Some(view) = &controller {
                                start_page(window, &controls, status, view, restored)?;
                                navigating = true;
                            }
                        }
                        Event::BrowserSession(_) | Event::Restored(_) => {}
                        Event::Cookies(record, result) => match result {
                            Ok(cookie) => return Ok(Some((record, cookie))),
                            Err(message) => {
                                unsafe { KillTimer(window, COOKIE_DEADLINE); }
                                collecting = false;
                                set_status(status, &message);
                                enable(&controls, true);
                            }
                        },
                    }
                }
            }
            (true, dialog::ACTION) if navigating && !collecting => {
                let Some(view) = &controller else { continue; };
                let Some(record) = view.source().ok().and_then(|url| edit_id(&url)) else {
                    set_status(status, "Önce HowLongToBeat profilindeki oyunun Düzenle sayfasını aç.");
                    continue;
                };
                let events = sender.clone();
                match view.cookies(Some(record), move |result| {
                    let result = result.map_err(|code| error("Oturum okunamadı", code))
                        .and_then(|data| webview_cookie(&data).map_err(str::to_owned));
                    publish(window, &events, Event::Cookies(record, result));
                }) {
                    Ok(()) => {
                        collecting = true;
                        arm_timeout(window, COOKIE_DEADLINE, COOKIE_TIMEOUT_MS)?;
                        set_status(status, "Oturum kontrol ediliyor…");
                        enable(&controls, false);
                    }
                    Err(code) => set_status(status, &error("Oturum okunamadı", code)),
                }
            }
            (true, WM_TIMER) if message.wParam == COOKIE_DEADLINE && collecting => {
                return Err("HowLongToBeat oturumu zamanında okunamadı. Bağlantıyı yeniden açıp dene.".into());
            }
            (true, WM_TIMER) if message.wParam == STARTUP_DEADLINE && !navigating => {
                let Some(view) = &controller else {
                    return Err("Microsoft WebView2 giriş penceresi 20 saniye içinde açılmadı. WebView2 Runtime’ı kontrol edip tekrar dene.".into());
                };
                start_page(window, &controls, status, view, saved_cookie.is_some())?;
                navigating = true;
            }
            (true, WM_APP_CANCEL) => break,
            (true, WM_APP_HOME | WM_APP_LOGIN) if navigating && !collecting => {
                if let Some(view) = &controller {
                    let home = message.message == WM_APP_HOME;
                    start_page(window, &controls, status, view, home)?;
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

fn devtools_succeeded(result: Result<String, i32>) -> bool {
    result.is_ok_and(|reply| {
        serde_json::from_str::<serde_json::Value>(&reply)
            .is_ok_and(|value| value.is_object() && value.get("error").is_none())
    })
}

fn enable(controls: &[HWND], enabled: bool) {
    for &control in controls {
        unsafe { EnableWindow(control, i32::from(enabled)); }
    }
}

fn start_page(window: HWND, controls: &[HWND], status: HWND, view: &Controller, home: bool) -> Result<(), String> {
    unsafe { KillTimer(window, STARTUP_DEADLINE); }
    let path = if home { "/" } else { "/login" };
    view.navigate(&format!("{HLTB}{path}")).map_err(|code| error("HowLongToBeat açılmadı", code))?;
    let message = if home {
        "Profilinde oyunun Düzenle sayfasını aç ve Bu kaydı bağla düğmesine bas."
    } else {
        "Giriş yap, profilinde oyunun Düzenle sayfasını aç ve Bu kaydı bağla düğmesine bas."
    };
    set_status(status, message);
    enable(controls, true);
    Ok(())
}

fn arm_timeout(window: HWND, timer: usize, delay: u32) -> Result<(), String> {
    if unsafe { SetTimer(window, timer, delay, None) } == 0 {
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
const WM_APP_LOGIN: u32 = WM_APP + 37;
unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COMMAND {
        let action = match w & 0xffff {
            HOME => WM_APP_HOME,
            LOGIN => WM_APP_LOGIN,
            _ => 0,
        };
        if action != 0 {
            unsafe { PostMessageW(window, action, 0, 0); }
            return 0;
        }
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
