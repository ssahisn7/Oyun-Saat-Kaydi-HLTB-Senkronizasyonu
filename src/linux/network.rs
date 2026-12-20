use crate::{hltb, model::Link};
use gtk4::{
    gio, glib::{self, translate::*},
    prelude::*,
};
use serde_json::Value;
use std::{
    ffi::{c_char, CString},
    fs, path::Path, ptr::null_mut,
};
type Object = *mut glib::gobject_ffi::GObject;

#[link(name="soup-3.0")]
unsafe extern "C" {
    fn soup_session_new() -> Object;
    fn soup_session_set_timeout(session: Object, timeout: u32);
    fn soup_session_set_user_agent(session: Object, agent: *const c_char);
    fn soup_message_new(method: *const c_char, url: *const c_char) -> Object;
    fn soup_message_add_flags(message: Object, flags: u32);
    fn soup_message_get_response_headers(message: Object) -> *mut std::ffi::c_void;
    fn soup_message_headers_get_one(headers: *mut std::ffi::c_void, name: *const c_char) -> *const c_char;
    fn soup_message_get_request_headers(message: Object) -> *mut std::ffi::c_void;
    fn soup_message_headers_replace(headers: *mut std::ffi::c_void,
        name: *const c_char, value: *const c_char);
    fn soup_message_set_request_body_from_bytes(message: Object,
        mime: *const c_char, body: *mut glib::ffi::GBytes);
    fn soup_session_send(session: Object, message: Object,
        cancellable: *mut gio::ffi::GCancellable,
        error: *mut *mut glib::ffi::GError) -> *mut gio::ffi::GInputStream;
    fn soup_message_get_status(message: Object) -> u32;
}
pub const SITE: &str = "https://howlongtobeat.com";
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_COVER_RESPONSE: usize = 2 * 1024 * 1024;
const SESSION_FILE: &str = "hltb-session.dat";
pub struct Session {
    http: glib::Object,
    cookie: String,
}

impl Session {
    pub fn open(cookie: &str) -> Result<Self, String> {
        if cookie.is_empty() || !cookie.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Err("HowLongToBeat oturumu geçersiz.".into())
        }
        Ok(Self { http: new_session(false), cookie: cookie.into() })
    }

    pub fn profile(&self) -> Result<u64, String> {
        let response = self.call("GET", "/api/user", "/", &[])?;
        let response = serde_json::from_slice::<Value>(&response).map_err(|_|
            "HowLongToBeat hesap yanıtı okunamadı.")?;
        hltb::user_id(&response).ok_or_else(|| "HowLongToBeat oturumu doğrulanamadı.".into())
    }

    pub fn link(&self, record_id: u64) -> Result<(Link, String), String> {
        let user = self.profile()?;
        let path = format!("/submit/edit/{record_id}");
        let response = self.call("GET", &path, &path, &[])?;
        let html = std::str::from_utf8(&response).map_err(|_| "HowLongToBeat sayfası okunamadı.")?;
        let (link, title) = hltb::new_link(html, record_id, 0)?;
        if link.user_id != user {
            return Err("HowLongToBeat kaydı giriş yaptığın hesaba ait değil.".into());
        }
        Ok((link, title))
    }

    fn edit_page(&self, path: &str, link: &Link) -> Result<Value, String> {
        let response = self.call("GET", path, path, &[])?;
        let html = std::str::from_utf8(&response).map_err(|_| "HowLongToBeat sayfası okunamadı.")?;
        Ok(hltb::read_edit_page(html, link)?)
    }

    pub fn read_progress(&self, link: &Link) -> Result<u64, String> {
        if self.profile()? != link.user_id {
            return Err("HowLongToBeat hesabı eşleşmiyor.".into());
        }
        let path = format!("/submit/edit/{}", link.record_id);
        hltb::progress(&self.edit_page(&path, link)?).ok_or_else(|| "Profildeki süre okunamadı.".into())
    }

    pub fn update(&self, link: &Link, seconds: u64) -> Result<(), String> {
        let path = format!("/submit/edit/{}", link.record_id);
        let live = self.edit_page(&path, link)?;
        let current = hltb::progress(&live).ok_or("Profildeki süre okunamadı.")?;
        if current == seconds { return Ok(()); }
        if current != link.confirmed_seconds {
            return Err("Profildeki süre değişmiş. Oyun menüsünden “HLTB'den süreyi yenile”yi seç.".into());
        }
        let body = hltb::request_body(live, seconds);
        let bytes = serde_json::to_vec(&body).map_err(|_| "HowLongToBeat isteği hazırlanamadı.")?;
        self.call("POST", "/api/submit", &path, &bytes)?;
        if hltb::progress(&self.edit_page(&path, link)?) == Some(seconds) {
            Ok(())
        } else {
            Err("HowLongToBeat kaydı onaylamadı. Süre yerelde duruyor.".into())
        }
    }

    fn call(&self, method: &str, path: &str, referer: &str, body: &[u8]) -> Result<Vec<u8>, String> {
        request(&self.http, method, path, &[("Content-Type", "application/json"),
            ("Accept", "application/json, text/html"), ("Cache-Control", "no-cache"), ("Origin", SITE),
            ("Referer", &format!("{SITE}{referer}")), ("Cookie", &self.cookie)], body, MAX_RESPONSE)
    }
}

fn new_session(cover: bool) -> glib::Object {
    // New SoupSession has no cookie jar. All calls run on a worker.
    unsafe {
        let session = soup_session_new();
        soup_session_set_timeout(session, 8);
        soup_session_set_user_agent(session,
            if cover { c"Oyun Saat/0.3" } else { c"Oyun Saat/0.1" }.as_ptr());
        from_glib_full(session)
    }
}

fn request(session: &glib::Object, method: &str, path: &str,
    headers: &[(&str, &str)], body: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    request_redirect(session,method,path,headers,body,limit,0)
}
fn request_redirect(session: &glib::Object, method: &str, path: &str,
    headers: &[(&str,&str)], body: &[u8], limit: usize, redirects: u8) -> Result<Vec<u8>,String> {
    let external = path.starts_with("https://");
    let url = CString::new(if external { path.to_string() } else { format!("{SITE}{path}") }).map_err(|_| "Geçersiz adres.")?;
    let method = CString::new(method).map_err(|_| "Geçersiz yöntem.")?;
    // Soup takes copies of the headers and a reference to GBytes. Keep
    // session and message alive until the returned stream has been drained.
    let (stream, status, _message) = unsafe {
        let raw = soup_message_new(method.as_ptr(), url.as_ptr());
        if raw.is_null() { return Err("Geçersiz adres.".into()) }
        let message: glib::Object = from_glib_full(raw);
        soup_message_add_flags(raw, 2); // SOUP_MESSAGE_NO_REDIRECT
        let dest = soup_message_get_request_headers(raw);
        for (key, value) in headers {
            let key = CString::new(*key).map_err(|_| "Geçersiz başlık.")?;
            let value = CString::new(*value).map_err(|_| "Geçersiz başlık.")?;
            soup_message_headers_replace(dest, key.as_ptr(), value.as_ptr());
        }
        if !body.is_empty() {
            let bytes = glib::Bytes::from(body);
            soup_message_set_request_body_from_bytes(raw,
                c"application/json".as_ptr(), bytes.to_glib_none().0);
        }
        // Soup has one socket timeout (8s). Bound connection setup and
        // request transmission separately; stop the watchdog on wrote-body.
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let sent = Arc::new(AtomicBool::new(false));
        let wrote = sent.clone();
        message.connect("wrote-body", false, move |_| {
            wrote.store(true, Ordering::Release);
            None
        });
        let cancel = gio::Cancellable::new();
        let timer_cancel = cancel.clone();
        glib::timeout_add_once(std::time::Duration::from_secs(5), move || {
            if !sent.load(Ordering::Acquire) { timer_cancel.cancel(); }
        });
        let input = soup_session_send(session.as_ptr(), raw, cancel.as_ptr(), null_mut());
        if input.is_null() {
            return Err("HowLongToBeat ağ isteği başarısız. Süre yerelde duruyor.".into())
        }
        let stream: gio::InputStream = from_glib_full(input);
        (stream, soup_message_get_status(raw), message)
    };
    if external && (300..=399).contains(&status) {
        if redirects>=8 { return Err("Çok fazla güncelleme yönlendirmesi.".into()) }
        let location = unsafe { soup_message_headers_get_one(soup_message_get_response_headers(_message.as_ptr()),c"Location".as_ptr()) };
        if location.is_null() { return Err("Güncelleme yönlendirmesi geçersiz.".into()) }
        let location=unsafe { std::ffi::CStr::from_ptr(location) }.to_string_lossy().into_owned();
        if !location.starts_with("https://") { return Err("Güncelleme yönlendirmesi güvenli değil.".into()) }
        drop(stream); drop(_message);
        return request_redirect(session,method.to_str().map_err(|_| "Geçersiz yöntem.")?,&location,headers,body,limit,redirects+1)
    }
    match status {
        200..=299 => (),
        401 | 403 => return Err("HowLongToBeat oturumu kabul edilmedi. Bağlantıyı yenile.".into()),
        _ => return Err(format!("HowLongToBeat HTTP {status} döndürdü. Süre yerelde duruyor.")),
    }
    let mut bytes = Vec::new();
    loop {
        let chunk = stream.read_bytes(8192, gio::Cancellable::NONE).map_err(|_|
            "HowLongToBeat yanıtı tamamlanamadı.")?;
        if chunk.is_empty() { return Ok(bytes) }
        if bytes.len() + chunk.len() > limit {
            return Err("HowLongToBeat yanıtı çok büyük.".into())
        }
        bytes.extend_from_slice(&chunk);
    }
}

// The HLTB session cookie lives in the desktop keyring (Secret Service, e.g. GNOME
// Keyring), encrypted with the login password, like DPAPI on Windows. It is never
// written to disk in plain text; a file left by v0.4.2 or older is moved and deleted.
pub fn save_cookie(dir: &Path, cookie: &str) -> Result<(), String> {
    keyring::store(cookie).map_err(|e| format!("HowLongToBeat oturumu anahtarlığa kaydedilemedi. {e}"))?;
    let _ = fs::remove_file(dir.join(SESSION_FILE));
    keyring::set_known(true);
    Ok(())
}

pub fn load_cookie(dir: &Path) -> Result<String, String> {
    migrate(dir);
    let value = keyring::lookup()?.ok_or("HowLongToBeat oturumu bulunamadı.")?;
    Ok(hltb::session_cookie(value.split(';').filter_map(|s| s.trim().split_once('=')))?)
}

pub fn has_cookie(dir: &Path) -> bool {
    if let Some(known) = keyring::known() { return known }
    migrate(dir);
    let found = keyring::lookup().ok().flatten().is_some();
    keyring::set_known(found);
    found
}

fn migrate(dir: &Path) {
    // WebKit cookie store of v0.4.2 and older (plain text); the login window is ephemeral now.
    let _ = fs::remove_dir_all(dir.join("hltb-browser"));
    let file = dir.join(SESSION_FILE);
    let Ok(old) = fs::read_to_string(&file) else { return };
    if keyring::store(old.trim()).is_ok() {
        // Overwrite before unlinking so the plain text does not linger in the file's blocks.
        let _ = fs::write(&file, vec![0u8; old.len()]);
        let _ = fs::remove_file(&file);
    }
}

#[cfg(not(test))]
mod keyring {
    use gtk4::glib;
    use std::{ffi::{c_char, c_void, CStr}, ptr::{null, null_mut},
        sync::atomic::{AtomicU8, Ordering}};

    #[repr(C)]
    struct Attribute { name: *const c_char, kind: i32 }
    #[repr(C)]
    struct Schema {
        name: *const c_char, flags: i32, attributes: [Attribute; 32],
        reserved: i32, reserved_ptr: [*mut c_void; 7],
    }
    type Error = *mut glib::ffi::GError;

    #[link(name="secret-1")]
    unsafe extern "C" {
        fn secret_password_store_sync(schema: *const Schema, collection: *const c_char,
            label: *const c_char, password: *const c_char, cancellable: *mut c_void,
            error: *mut Error, ...) -> i32;
        fn secret_password_lookup_sync(schema: *const Schema, cancellable: *mut c_void,
            error: *mut Error, ...) -> *mut c_char;
        fn secret_password_free(password: *mut c_char);
    }

    fn schema() -> Schema {
        let mut attributes: [Attribute; 32] = std::array::from_fn(|_| Attribute { name: null(), kind: 0 });
        attributes[0] = Attribute { name: c"service".as_ptr(), kind: 0 };
        Schema { name: c"io.github.ssahisn7.OyunSaat".as_ptr(), flags: 0, attributes,
            reserved: 0, reserved_ptr: [null_mut(); 7] }
    }

    fn take_error(error: Error) -> String {
        if error.is_null() { return "Anahtarlık (GNOME Keyring) bulunamadı.".into() }
        let text = unsafe { CStr::from_ptr((*error).message).to_string_lossy().into_owned() };
        unsafe { glib::ffi::g_error_free(error) };
        text
    }

    pub fn store(cookie: &str) -> Result<(), String> {
        let value = std::ffi::CString::new(cookie).map_err(|_| "Geçersiz oturum.")?;
        let mut error: Error = null_mut();
        let ok = unsafe { secret_password_store_sync(&schema(), c"default".as_ptr(),
            c"Oyun Saat – HowLongToBeat oturumu".as_ptr(), value.as_ptr(), null_mut(), &mut error,
            c"service".as_ptr(), c"howlongtobeat".as_ptr(), null::<c_char>()) };
        if ok != 0 { Ok(()) } else { Err(take_error(error)) }
    }

    pub fn lookup() -> Result<Option<String>, String> {
        let mut error: Error = null_mut();
        let raw = unsafe { secret_password_lookup_sync(&schema(), null_mut(), &mut error,
            c"service".as_ptr(), c"howlongtobeat".as_ptr(), null::<c_char>()) };
        if raw.is_null() {
            return if error.is_null() { Ok(None) } else { Err(take_error(error)) }
        }
        let value = unsafe { CStr::from_ptr(raw).to_string_lossy().into_owned() };
        unsafe { secret_password_free(raw) };
        Ok(Some(value))
    }

    // 0 = not looked up yet, 1 = absent, 2 = present. has_cookie runs on every UI refresh.
    static KNOWN: AtomicU8 = AtomicU8::new(0);
    pub fn known() -> Option<bool> {
        match KNOWN.load(Ordering::Relaxed) { 0 => None, v => Some(v == 2) }
    }
    pub fn set_known(found: bool) { KNOWN.store(if found { 2 } else { 1 }, Ordering::Relaxed) }
}

// Tests must not touch the user's real keyring.
#[cfg(test)]
mod keyring {
    use std::{cell::RefCell};
    thread_local! { static VALUE: RefCell<Option<String>> = const { RefCell::new(None) }; }
    pub fn store(cookie: &str) -> Result<(), String> {
        VALUE.with(|v| *v.borrow_mut() = Some(cookie.into())); Ok(())
    }
    pub fn lookup() -> Result<Option<String>, String> { Ok(VALUE.with(|v| v.borrow().clone())) }
    pub fn known() -> Option<bool> { None }
    pub fn set_known(_: bool) {}
}

fn get_bytes(path: &str, cookie: Option<&str>, accept: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut headers = vec![("Accept",accept),("Referer","https://howlongtobeat.com/")];
    if let Some(cookie) = cookie { headers.push(("Cookie", cookie)) }
    request(&new_session(true), "GET", path, &headers, &[], max_bytes)
}
/// Fetch a validated HowLongToBeat cover image over HTTPS from `howlongtobeat.com`.
pub fn fetch_cover(dir: &Path, game_id: u64, record_id: u64,
    known_url: Option<&str>) -> Result<(Vec<u8>, String), String> {
    let mut cover_url = known_url.and_then(hltb::validate_cover_url);
    if cover_url.is_none() && record_id > 0 {
        if let Ok(cookie) = load_cookie(dir) {
            if let Ok(bytes) = get_bytes(&format!("/submit/edit/{record_id}"),
                Some(&cookie), "text/html", MAX_RESPONSE) {
                if let Ok(html) = std::str::from_utf8(&bytes) {
                    cover_url = hltb::extract_cover_url(html);
                }
            }
        }
    }
    if cover_url.is_none() && game_id > 0 {
        if let Ok(bytes) = get_bytes(&format!("/game/{game_id}"), None, "text/html", MAX_RESPONSE) {
            if let Ok(html) = std::str::from_utf8(&bytes) {
                cover_url = hltb::extract_cover_url(html);
            }
        }
    }
    let cover_url = cover_url.ok_or_else(|| "Kapak görseli bulunamadı.".to_string())?;
    let path = hltb::cover_path(&cover_url).ok_or("Kapak adresi geçersiz.")?;
    let bytes = get_bytes(path, None, "image/jpeg, image/png, image/*;q=0.8", MAX_COVER_RESPONSE)?;
    Ok((bytes, cover_url))
}

// No cookies are attached; redirects are followed only over HTTPS.
pub fn update_get(url: &str, limit: usize) -> Result<Vec<u8>,String> {
    if !url.starts_with("https://") { return Err("Güncelleme adresi geçersiz.".into()) }
    let session = new_session(false);
    unsafe { soup_session_set_user_agent(session.as_ptr(), c"Oyun Saat".as_ptr()); }
    let accept = if url.starts_with("https://api.github.com/") { "application/vnd.github+json" } else { "application/octet-stream" };
    request(&session,"GET",url,&[("Accept",accept)],&[],limit)
        .map_err(|e| format!("Güncelleme indirilemedi. {}",e.replace("HowLongToBeat", "Güncelleme").replace("Süre yerelde duruyor.", "")))
}
