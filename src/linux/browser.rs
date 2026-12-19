// WebKitGTK 6.0 and SoupCookie. GObject references are owned by GTK/glib.
// Async result pointers are boxed once, then consumed by the matching callback.
use super::network::{self, SITE};
use crate::hltb;
use gtk4::{
    self as gtk, gio, glib::{self, translate::*},
    prelude::*, ResponseType as Response,
};
use std::{
    path::Path, ptr::null_mut, ffi::{CStr, CString, c_char, c_void},
    time::Duration,
    io::{self, BufRead, BufReader, Write},
    os::{fd::{AsFd, AsRawFd, OwnedFd}, unix::net::UnixStream},
    process::{Command, Stdio},
};
type Obj = *mut glib::gobject_ffi::GObject;
type Ptr = *mut c_void;
type Callback = gio::ffi::GAsyncReadyCallback;
type Cancel = *mut gio::ffi::GCancellable;
type Async = *mut gio::ffi::GAsyncResult;
type Error = *mut *mut glib::ffi::GError;

#[link(name="webkitgtk-6.0")]
unsafe extern "C" {
    fn webkit_network_session_new(data: *const c_char, cache: *const c_char) -> Obj;
    fn webkit_network_session_get_cookie_manager(session: Obj) -> Obj;
    fn webkit_cookie_manager_set_persistent_storage(manager: Obj,
        path: *const c_char, kind: i32);
    fn webkit_web_view_get_type() -> usize;
    fn webkit_web_view_load_uri(view: Obj, uri: *const c_char);
    fn webkit_web_view_stop_loading(view: Obj);
    fn webkit_web_view_terminate_web_process(view: Obj);
    fn webkit_navigation_policy_decision_get_navigation_action(decision: Obj) -> Ptr;
    fn webkit_navigation_action_get_request(action: Ptr) -> Ptr;
    fn webkit_uri_request_get_uri(request: Ptr) -> *const c_char;
    fn webkit_policy_decision_ignore(decision: Obj);
    fn webkit_cookie_manager_get_cookies(manager: Obj, uri: *const c_char,
        cancel: Cancel, cb: Callback, data: Ptr);
    fn webkit_cookie_manager_get_cookies_finish(manager: Obj, res: Async,
        error: Error) -> *mut glib::ffi::GList;
    fn webkit_cookie_manager_add_cookie(manager: Obj, cookie: Ptr,
        cancel: Cancel, cb: Callback, data: Ptr);
    fn webkit_cookie_manager_add_cookie_finish(manager: Obj, res: Async,
        error: Error) -> i32;
}

#[link(name="soup-3.0")]
unsafe extern "C" {
    fn soup_cookie_new(name: *const c_char, value: *const c_char,
        domain: *const c_char, path: *const c_char, max_age: i32) -> Ptr;
    fn soup_cookie_set_secure(cookie: Ptr, secure: i32);
    fn soup_cookie_set_http_only(cookie: Ptr, http_only: i32);
    fn soup_cookie_get_name(cookie: Ptr) -> *const c_char;
    fn soup_cookie_get_value(cookie: Ptr) -> *const c_char;
    fn soup_cookie_get_domain(cookie: Ptr) -> *const c_char;
    fn soup_cookie_free(cookie: Ptr);
}

unsafe extern "C" fn cookies_ready(manager: Obj, res: Async, data: Ptr) {
    let send = Box::from_raw(data.cast::<gio::GioFutureResult<Vec<serde_json::Value>>>());
    let list = webkit_cookie_manager_get_cookies_finish(manager, res, null_mut());
    let mut cursor = list;
    let mut items = vec![];
    while !cursor.is_null() {
        let cookie = (*cursor).data;
        let text = |s: *const c_char| if s.is_null() {
            String::new()
        } else { CStr::from_ptr(s).to_string_lossy().into_owned() };
        items.push(serde_json::json!({"name":text(soup_cookie_get_name(cookie)),
            "domain":text(soup_cookie_get_domain(cookie)),"value":text(soup_cookie_get_value(cookie))}));
        soup_cookie_free(cookie);
        cursor = (*cursor).next;
    }
    glib::ffi::g_list_free(list);
    send.resolve(items);
}
async fn read(manager: &glib::Object, record: Option<u64>) -> Result<String, &'static str> {
    let mut all = Vec::<serde_json::Value>::new();
    let mut urls = vec![format!("{SITE}/"),format!("{SITE}/api/submit")];
    if let Some(id) = record { urls.push(format!("{SITE}/submit/edit/{id}")) }
    for url in urls {
        let uri = CString::new(url).unwrap();
        let values: Vec<serde_json::Value> = gio::GioFuture::new(manager, move |m, c, send| unsafe {
            webkit_cookie_manager_get_cookies(m.as_ptr(), uri.as_ptr(), c.as_ptr(), Some(cookies_ready),
                Box::into_raw(Box::new(send)).cast());
        }).await;
        all.extend(values);
    }
    hltb::webview_cookie(&serde_json::json!({"cookies":all}).to_string())
}
unsafe extern "C" fn restored(manager: Obj, res: Async, data: Ptr) {
    let send = Box::from_raw(data.cast::<gio::GioFutureResult<bool>>());
    send.resolve(webkit_cookie_manager_add_cookie_finish(manager, res, null_mut()) != 0);
}
async fn restore(manager: &glib::Object, saved: Option<&str>) -> bool {
    if read(manager, None).await.is_ok() { return true }
    let Some(params) = saved.and_then(|v| hltb::restore_cookie_params(v).ok()) else { return false };
    for item in params["cookies"].as_array().into_iter().flatten() {
        let name = CString::new(item["name"].as_str().unwrap()).unwrap();
        let value = CString::new(item["value"].as_str().unwrap()).unwrap();
        let ok: bool = gio::GioFuture::new(manager, move |m, c, send| unsafe {
            let cookie = soup_cookie_new(name.as_ptr(), value.as_ptr(),
                c"howlongtobeat.com".as_ptr(), c"/".as_ptr(), -1);
            if cookie.is_null() { send.resolve(false); return }
            soup_cookie_set_secure(cookie, 1);
            soup_cookie_set_http_only(cookie, 1);
            webkit_cookie_manager_add_cookie(m.as_ptr(), cookie, c.as_ptr(), Some(restored),
                Box::into_raw(Box::new(send)).cast());
            soup_cookie_free(cookie);
        }).await;
        if !ok { return false }
    }
    true
}

fn trusted(url: &str) -> bool {
    url == SITE || url.strip_prefix(SITE).is_some_and(|s| s.starts_with('/'))
}

fn navigate(view: &gtk::Widget, uri: &str) {
    if let Ok(uri) = CString::new(uri) {
        unsafe {
            webkit_web_view_load_uri(view.as_ptr().cast(), uri.as_ptr())
        }
    }
}

fn create(profile: &Path) -> Result<(gtk::Widget, glib::Object, glib::Object), String> {
    std::fs::create_dir_all(profile).map_err(|e| e.to_string())?;
    let path = |p: &Path| CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    let (view, manager, session) = unsafe {
        let session: glib::Object = from_glib_full(webkit_network_session_new(path(profile).as_ptr(),
            path(&profile.join("cache")).as_ptr()));
        let m = webkit_network_session_get_cookie_manager(session.as_ptr());
        webkit_cookie_manager_set_persistent_storage(m, path(&profile.join("cookies.sqlite")).as_ptr(), 1);
        let view =
            glib::Object::builder_with_type(from_glib(webkit_web_view_get_type())).property("network-session",
            &session).build().downcast::<gtk::Widget>().map_err(|_| "WebKit açılamadı.")?;
        (view, from_glib_none(m), session)
    };
    // Like WebView2's NavigationStarting (main frame only): sub-frames such as
    // captcha widgets may load from other hosts, but the page itself stays on HLTB.
    // decide-policy also fires for sub-frames, so the main-frame check is on "uri".
    view.connect_local("decide-policy", false, |args| unsafe {
        let kind = glib::gobject_ffi::g_value_get_enum(args[2].to_glib_none().0);
        if kind != 1 { return Some(false.to_value()) }
        // New-window request: open trusted targets in this view, drop the rest.
        let decision = args[1].get::<glib::Object>().ok()?;
        let action = webkit_navigation_policy_decision_get_navigation_action(decision.as_ptr());
        let uri = webkit_uri_request_get_uri(webkit_navigation_action_get_request(action));
        let url = if uri.is_null() {
            None
        } else {
            CStr::from_ptr(uri).to_str().ok().filter(|s| trusted(s)).map(str::to_owned)
        };
        webkit_policy_decision_ignore(decision.as_ptr());
        if let Some(url) = url {
            let widget = args[0].get::<gtk::Widget>().ok()?;
            navigate(&widget, &url);
        }
        Some(true.to_value())
    });
    view.connect_notify_local(Some("uri"), |view, _| {
        let uri = view.property::<Option<String>>("uri");
        if uri.as_deref().is_some_and(|u| !u.is_empty() && u != "about:blank" && !trusted(u)) {
            unsafe { webkit_web_view_stop_loading(view.as_ptr().cast()) };
            navigate(view, SITE);
        }
    });
    Ok((view, manager, session))
}

type Selection = Result<Option<(u64, String)>, String>;
pub const HELPER: &str = "--hltb-dialog";

// WebKit's process-wide context can keep a network process even after the
// last view is gone. Limit its lifetime to one dialog. Use a private socket
// for the result so session cookies never reach stdout, arguments or a file.
fn launch() -> io::Result<Selection> {
    let (reader, writer) = UnixStream::pair()?;
    let mut child = Command::new(std::env::current_exe()?).arg(HELPER)
        .stdin(Stdio::from(OwnedFd::from(writer))).spawn()?;
    let mut line = String::new();
    let read = BufReader::new(reader).read_line(&mut line);
    if !child.wait()?.success() { return Err(io::Error::other("WebKit kapandı.")) }
    read?;
    Ok(serde_json::from_str(&line)?)
}

pub async fn choose(parent: &gtk::ApplicationWindow) -> Selection {
    parent.set_sensitive(false);
    let result = gio::spawn_blocking(launch).await;
    parent.set_sensitive(true);
    parent.present();
    result.map_err(|_| "Giriş penceresi kapandı.")?
        .map_err(|e| format!("Giriş penceresi açılamadı. {e}"))?
}

pub fn helper() -> io::Result<()> {
    let mut socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    socket.peer_addr()?;
    // Do not orphan a login window if the tracker exits during login.
    glib::unix_fd_add_local(socket.as_raw_fd(), glib::IOCondition::HUP, |_, _| std::process::exit(0));
    let dir = glib::home_dir().join(".local/share/oyun-saat");
    let result = glib::MainContext::default().block_on(dialog(&dir));
    serde_json::to_writer(&mut socket, &result)?;
    socket.write_all(b"\n")
}

// GtkAlertDialog cannot embed a WebKit view.
#[allow(deprecated)]
async fn dialog(dir: &Path) -> Selection {
    let (view, manager, session) = create(&dir.join("hltb-browser"))?;
    let dialog =
        gtk::Dialog::builder().modal(true).title("HowLongToBeat • howlongtobeat.com").default_width(1000).default_height(740).width_request(650).height_request(420).build();
    dialog.connect_close_request(|d| {
        d.response(Response::Cancel);
        glib::Propagation::Stop
    });
    let status = gtk::Label::new(Some("HowLongToBeat açılıyor…"));
    status.set_wrap(true);
    status.set_margin_top(10);
    status.set_margin_bottom(10);
    view.set_vexpand(true);
    dialog.content_area().append(&status);
    dialog.content_area().append(&view);
    let saved = network::load_cookie(dir).ok();
    let home = glib::future_with_timeout(Duration::from_secs(20), restore(&manager,
        saved.as_deref())).await.unwrap_or(saved.is_some());
    let start = |home| {
        status.set_text(if home {
            "Profilinde oyunun Düzenle sayfasını aç ve Bu kaydı bağla düğmesine bas."
        } else {
            "Giriş yap, profilinde oyunun Düzenle sayfasını aç ve Bu kaydı bağla düğmesine bas."
        });
        navigate(&view, &format!("{SITE}/{}",if home{""}else{"login"}));
    };
    dialog.add_buttons(&[("Bu kaydı bağla", Response::Accept),
        ("HowLongToBeat ana sayfası", Response::Other(1)), ("Giriş yap / yenile", Response::Other(2)),
        ("İptal", Response::Cancel)]);
    start(home);
    let result = loop {
        match dialog.run_future().await {
            Response::Other(n) => start(n == 1), Response::Accept => {
                let Some(id) =
                    view.property::<Option<String>>("uri").as_deref().and_then(hltb::edit_id) else {
                    status.set_text("Önce HowLongToBeat profilindeki oyunun Düzenle sayfasını aç.");
                    continue
                };
                status.set_text("Oturum kontrol ediliyor…");
                dialog.set_sensitive(false);
                dialog.set_deletable(false);
                let cookie = glib::future_with_timeout(Duration::from_secs(12),
                    read(&manager, Some(id))).await;
                dialog.set_deletable(true);
                dialog.set_sensitive(true);
                match cookie {
                    Ok(Ok(value)) => break Ok(Some((id, value))),
                    Ok(Err(e)) => status.set_text(e),
                    Err(_) => break
                        Err("HowLongToBeat oturumu zamanında okunamadı.".into()),
                }
            }
            _ => break Ok(None),
        }
    };
    unsafe {
        webkit_web_view_stop_loading(view.as_ptr().cast());
        webkit_web_view_terminate_web_process(view.as_ptr().cast());
    }
    dialog.content_area().remove(&view);
    dialog.destroy();
    drop((view, manager, session));
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_hltb() {
        assert!(super::trusted("https://howlongtobeat.com/login"));
        assert!(!super::trusted("https://howlongtobeat.com.other.net/"));
        assert!(!super::trusted("http://howlongtobeat.com/"));
    }
}
