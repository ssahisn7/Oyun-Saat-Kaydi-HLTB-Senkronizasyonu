use super::{replace, wide};
use crate::{hltb, model::Link};
use serde_json::Value;
use std::{fs, path::Path, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Networking::WinHttp::*,
    Security::Cryptography::*,
};

const HOST: &str = "howlongtobeat.com";
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_COVER_RESPONSE: usize = 2 * 1024 * 1024;
const SESSION_FILE: &str = "hltb-session.dat";

struct Http(*mut core::ffi::c_void);

impl Http {
    fn new(handle: *mut core::ffi::c_void) -> Result<Self, String> {
        if handle.is_null() {
            Err("HowLongToBeat bağlantısı açılamadı.".into())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0); }
    }
}

pub struct Session {
    connection: Http,
    _session: Http,
    cookie: String,
}

impl Session {
    pub fn open(cookie: &str) -> Result<Self, String> {
        if cookie.is_empty() || !cookie.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
            return Err("HowLongToBeat oturumu geçersiz.".into());
        }
        let session = Http::new(unsafe {
            WinHttpOpen(wide("Oyun Saat/0.1").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
        })?;
        if unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 8000) } == 0 {
            return Err("Ağ zaman aşımı ayarlanamadı.".into());
        }
        let connection = Http::new(unsafe { WinHttpConnect(session.0, wide(HOST).as_ptr(), 443, 0) })?;
        Ok(Self { connection, _session: session, cookie: cookie.into() })
    }

    pub fn profile(&self) -> Result<u64, String> {
        let response = self.call("GET", "/api/user", "/", &[])?;
        let response = serde_json::from_slice::<Value>(&response)
            .map_err(|_| "HowLongToBeat hesap yanıtı okunamadı.")?;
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
        if current == seconds {
            return Ok(());
        }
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
        let request = Http::new(unsafe {
            WinHttpOpenRequest(self.connection.0, wide(method).as_ptr(), wide(path).as_ptr(),
                null(), null(), null(), WINHTTP_FLAG_SECURE)
        })?;
        let flags = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        if unsafe { WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE,
            (&flags as *const u32).cast(), size_of::<u32>() as u32) } == 0
        {
            return Err("HowLongToBeat bağlantı seçenekleri ayarlanamadı.".into());
        }
        let headers = wide(&format!(
            "Content-Type: application/json\r\nAccept: application/json, text/html\r\nCache-Control: no-cache\r\nOrigin: https://{HOST}\r\nReferer: https://{HOST}{referer}\r\nCookie: {}\r\n",
            self.cookie
        ));
        let length = u32::try_from(body.len()).map_err(|_| "HowLongToBeat isteği çok büyük.")?;
        let data = if body.is_empty() { null() } else { body.as_ptr().cast() };
        let response = unsafe {
            WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, data, length, length, 0) != 0
                && WinHttpReceiveResponse(request.0, null_mut()) != 0
        };
        if !response { return Err("HowLongToBeat ağ isteği başarısız. Süre yerelde duruyor.".into()); }
        let mut status = 0_u32;
        let mut status_size = size_of::<u32>() as u32;
        if unsafe { WinHttpQueryHeaders(request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(),
            (&mut status as *mut u32).cast(), &mut status_size, null_mut()) } == 0
        {
            return Err("HowLongToBeat HTTP yanıtı okunamadı.".into());
        }
        match status {
            200..=299 => {}
            401 | 403 => return Err("HowLongToBeat oturumu kabul edilmedi. Bağlantıyı yenile.".into()),
            _ => return Err(format!("HowLongToBeat HTTP {status} döndürdü. Süre yerelde duruyor.")),
        }
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 8192];
        loop {
            let mut length = 0;
            if unsafe { WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut length) } == 0 {
                return Err("HowLongToBeat yanıtı tamamlanamadı.".into());
            }
            if length == 0 { break; }
            if bytes.len() + length as usize > MAX_RESPONSE {
                return Err("HowLongToBeat yanıtı çok büyük.".into());
            }
            bytes.extend_from_slice(&buffer[..length as usize]);
        }
        Ok(bytes)
    }
}

fn protect(data: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let success = unsafe {
        if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if success == 0 || output.pbData.is_null() {
        return Err("Windows oturum bilgisini şifreleyemedi veya açamadı.".into());
    }
    let result = unsafe {
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = buffer.to_vec();
        for byte in buffer {
            std::ptr::write_volatile(byte, 0);
        }
        LocalFree(output.pbData.cast());
        result
    };
    Ok(result)
}

pub fn save_cookie(dir: &Path, cookie: &str) -> Result<(), String> {
    let protected = protect(cookie.as_bytes(), true)?;
    replace(&dir.join(SESSION_FILE), &protected)
        .map_err(|_| "Şifrelenmiş HowLongToBeat oturumu kaydedilemedi.".into())
}

pub fn load_cookie(dir: &Path) -> Result<String, String> {
    let protected = fs::read(dir.join(SESSION_FILE))
        .map_err(|_| "HowLongToBeat oturumu bulunamadı.".to_string())?;
    let decrypted = protect(&protected, false)?;
    String::from_utf8(decrypted).map_err(|_| "HowLongToBeat oturumu okunamadı.".into())
}


pub fn has_cookie(dir: &Path) -> bool {
    dir.join(SESSION_FILE).is_file()
}

fn get_bytes(path: &str, cookie: Option<&str>, accept: &str, limit: usize) -> Result<Vec<u8>,String> {
    download(HOST,false,path,cookie,accept,limit)
}
pub fn update_get(url: &str, limit: usize) -> Result<Vec<u8>,String> {
    let address = url.strip_prefix("https://").ok_or("Güncelleme adresi geçersiz.")?;
    let (host,path) = address.split_once('/').ok_or("Güncelleme adresi geçersiz.")?;
    if !["github.com","api.github.com"].contains(&host) { return Err("Güncelleme adresi geçersiz.".into()) }
    let accept = if host == "api.github.com" { "application/vnd.github+json" } else { "application/octet-stream" };
    download(host,true,&format!("/{path}"),None,accept,limit)
        .map_err(|e| e.replace("HowLongToBeat", "Güncelleme").replace("Kapak görseli", "Güncelleme yanıtı"))
}
fn download(host: &str, redirects: bool, path: &str, cookie: Option<&str>, accept: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let session = Http::new(unsafe {
        WinHttpOpen(wide("Oyun Saat").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0)
    })?;
    if unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 8000) } == 0 {
        return Err("Ağ zaman aşımı ayarlanamadı.".into());
    }
    let connection = Http::new(unsafe { WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0) })?;
    let request = Http::new(unsafe {
        WinHttpOpenRequest(connection.0, wide("GET").as_ptr(), wide(path).as_ptr(),
            null(), null(), null(), WINHTTP_FLAG_SECURE)
    })?;
    let flags = if redirects { WINHTTP_DISABLE_COOKIES } else { WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES };
    if unsafe { WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE,
        (&flags as *const u32).cast(), size_of::<u32>() as u32) } == 0
    {
        return Err("Bağlantı seçenekleri ayarlanamadı.".into());
    }
    let mut header_text = format!("Accept: {accept}\r\nReferer: https://{HOST}/\r\n");
    if let Some(cookie) = cookie {
        if !cookie.is_empty() && cookie.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            header_text.push_str(&format!("Cookie: {cookie}\r\n"));
        }
    }
    let headers = wide(&header_text);
    let response = unsafe {
        WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(request.0, null_mut()) != 0
    };
    if !response {
        return Err("HowLongToBeat görsel isteği başarısız.".into());
    }
    let mut status = 0_u32;
    let mut status_size = size_of::<u32>() as u32;
    if unsafe { WinHttpQueryHeaders(request.0,
        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(),
        (&mut status as *mut u32).cast(), &mut status_size, null_mut()) } == 0
    {
        return Err("HowLongToBeat HTTP yanıtı okunamadı.".into());
    }
    if !(200..=299).contains(&status) {
        return Err(format!("HowLongToBeat HTTP {status} döndürdü."));
    }
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let mut length = 0;
        if unsafe { WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut length) } == 0 {
            return Err("Yanıt tamamlanamadı.".into());
        }
        if length == 0 { break; }
        if bytes.len() + length as usize > max_bytes {
            return Err("Kapak görseli çok büyük.".into());
        }
        bytes.extend_from_slice(&buffer[..length as usize]);
    }
    Ok(bytes)
}

/// Fetch a validated HowLongToBeat cover image over HTTPS from `howlongtobeat.com`.
pub fn fetch_cover(
    dir: &Path,
    game_id: u64,
    record_id: u64,
    known_url: Option<&str>,
) -> Result<(Vec<u8>, String), String> {
    let mut cover_url = known_url.and_then(hltb::validate_cover_url);
    if cover_url.is_none() && record_id > 0 {
        if let Ok(cookie) = load_cookie(dir) {
            if let Ok(bytes) = get_bytes(&format!("/submit/edit/{record_id}"), Some(&cookie), "text/html", MAX_RESPONSE) {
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
