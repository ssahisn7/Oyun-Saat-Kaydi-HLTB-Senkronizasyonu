// Signed release metadata is verified before any artifact is selected.
use serde::Deserialize;
use ed25519_compact::{PublicKey, Signature};
pub const UPDATE_PUBLIC_KEY: [u8; 32] = [79,217,124,155,117,208,163,184,114,186,173,185,207,120,42,164,203,74,227,0,230,132,30,200,50,203,226,113,69,3,18,30];
pub const LATEST: &str = "https://api.github.com/repos/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/latest";
pub const PAGE: &str = "https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/latest";
const DOWNLOAD: &str = "https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/download/";
pub const MAX_FILE: usize = 64 * 1024 * 1024;
pub const fn version_number(version: &str) -> usize {
    let bytes = version.as_bytes();
    let (mut parts, mut current, mut index) = ([0_usize; 4], 0, 0);
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'.' {
            current += 1;
            if current == 4 { break; }
        } else if byte.is_ascii_digit() {
            parts[current] = parts[current] * 10 + (byte - b'0') as usize;
        } else {
            break;
        }
        index += 1;
    }
    parts[0] * 10_000_000 + parts[1] * 10_000 + parts[2] * 10 + parts[3]
}


#[derive(Clone, Deserialize)]
pub struct Asset { pub name: String, pub browser_download_url: String }
#[derive(Deserialize)]
pub struct Release { pub tag_name: String, pub assets: Vec<Asset> }
#[derive(Clone, Deserialize)]
pub struct File { pub asset: String, pub sha256: String, pub size: u64 }
#[derive(Clone, Deserialize)]
pub struct Manifest { pub version: String, pub windows: Vec<File>, pub linux_deb: File }
#[derive(Clone)]
pub struct Ready { pub manifest: Manifest, pub assets: Vec<Asset> }
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && !s.contains("..") && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn version(s: &str) -> Option<[u32;4]> {
    let mut out = [0;4]; let parts: Vec<_> = s.split('.').collect();
    if !(3..=4).contains(&parts.len()) { return None }
    for (i,p) in parts.iter().enumerate() {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) { return None }
        out[i] = p.parse().ok()?;
    }
    Some(out)
}
pub fn newer(a: &str, b: &str) -> bool { match (version(a),version(b)) { (Some(a),Some(b)) => a>b, _ => false } }
pub fn release(bytes: &[u8]) -> Result<Release,String> {
    if bytes.len()>256*1024 { return Err("Güncelleme yanıtı çok büyük.".into()) }
    serde_json::from_slice(bytes).map_err(|_| "Güncelleme yanıtı okunamadı.".into())
}
pub fn url<'a>(assets: &'a [Asset], name: &str) -> Result<&'a str,String> {
    if !valid_name(name) { return Err("Güncelleme dosya adı geçersiz.".into()) }
    let mut found = assets.iter().filter(|a| a.name==name);
    let a = found.next().ok_or("Güncelleme dosyası bulunamadı.")?;
    if found.next().is_some() || !a.browser_download_url.starts_with(DOWNLOAD)
        || a.browser_download_url.contains(['\r','\n','\\','?','#']) {
        return Err("Güncelleme adresi geçersiz.".into())
    }
    Ok(&a.browser_download_url)
}
pub fn verify(raw: &[u8], sig: &[u8], key: &[u8;32], release: Release, current: &str) -> Result<Ready,String> {
    let bad = || "Güncelleme imzası doğrulanamadı.".to_string();
    if raw.len()>64*1024 || sig.len()>1024 { return Err(bad()) }
    let text = std::str::from_utf8(sig).map_err(|_| bad())?.trim();
    let bytes = hex(text).ok_or_else(bad)?;
    let signature = Signature::from_slice(&bytes).map_err(|_| bad())?;
    PublicKey::from_slice(key).map_err(|_| bad())?.verify(raw,&signature).map_err(|_| bad())?;
    let m: Manifest = serde_json::from_slice(raw).map_err(|_| "Güncelleme bildirimi okunamadı.")?;
    if m.version != release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name) || !newer(&m.version,current) {
        return Err("Güncelleme sürümü geçersiz.".into())
    }
    if m.windows.len()!=2 || !m.windows.iter().any(|f| f.asset=="OyunSaat.exe")
        || !m.windows.iter().any(|f| f.asset=="WebView2Loader.dll") || !m.linux_deb.asset.ends_with("_amd64.deb") {
        return Err("Güncelleme dosya listesi geçersiz.".into())
    }
    for f in m.windows.iter().chain(std::iter::once(&m.linux_deb)) {
        url(&release.assets,&f.asset)?;
        if f.size==0 || f.size>MAX_FILE as u64 || hex(&f.sha256).is_none_or(|h| h.len()!=32) {
            return Err("Güncelleme dosya bilgisi geçersiz.".into())
        }
    }
    Ok(Ready { manifest:m, assets:release.assets })
}
fn hex(s: &str) -> Option<Vec<u8>> {
    if s.len()%2!=0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) { return None }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i+2],16).ok()).collect()
}
pub fn check(get: impl Fn(&str,usize)->Result<Vec<u8>,String>) -> Result<Option<Ready>,String> {
    let r = release(&get(LATEST,256*1024)?)?;
    if version(r.tag_name.strip_prefix('v').unwrap_or(&r.tag_name)).is_none() { return Err("Güncelleme sürümü geçersiz.".into()) }
    if !newer(r.tag_name.strip_prefix('v').unwrap_or(&r.tag_name),env!("APP_VERSION")) { return Ok(None) }
    let raw = get(url(&r.assets,"update-manifest.json")?,64*1024)?;
    let sig = get(url(&r.assets,"update-manifest.json.sig")?,1024)?;
    verify(&raw,&sig,&UPDATE_PUBLIC_KEY,r,env!("APP_VERSION")).map(Some)
}
pub fn validate_file(f: &File, bytes: &[u8], hash: &str) -> Result<(),String> {
    if bytes.len() as u64 != f.size || bytes.len()>MAX_FILE || !f.sha256.eq_ignore_ascii_case(hash) {
        return Err("Güncelleme dosyası doğrulanamadı.".into())
    }
    Ok(())
}

pub enum Event { Checked(Result<Option<Ready>,String>, bool), Installed(Result<(),String>) }
pub struct State {
    pub ready: Option<Ready>,
    pub rx: Option<std::sync::mpsc::Receiver<Event>>,
    pub next: u64,
    pub installing: bool,
    notified: Option<String>,
}
impl State {
    pub fn new(now: u64) -> Self { Self { ready: None, rx: None, installing: false, next: now+60_000, notified: None } }
    pub fn check(&mut self, manual: bool, get: fn(&str,usize)->Result<Vec<u8>,String>) {
        if self.rx.is_some() { return }
        let (tx,rx) = std::sync::mpsc::channel(); self.rx=Some(rx);
        std::thread::spawn(move || { let _ = tx.send(Event::Checked(check(get),manual)); });
    }
    pub fn poll(&mut self) -> Option<Event> {
        match self.rx.as_ref()?.try_recv() {
            Ok(e) => { self.rx=None; self.installing=false; Some(e) }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.rx=None; self.installing=false; Some(Event::Installed(Err("Güncelleme işlemi kesildi.".into())))
            }
            _ => None,
        }
    }
    pub fn notice(&mut self, ready: Ready) -> Option<String> {
        let v = ready.manifest.version.clone(); self.ready=Some(ready);
        if self.notified.as_ref()==Some(&v) { return None }
        self.notified=Some(v.clone());
        Some(format!("Oyun Saat {v} hazır. Güncellemek için menüden Güncelle'yi seç."))
    }
    pub fn install(&mut self, job: impl FnOnce()->Result<(),String> + Send + 'static) {
        if self.rx.is_some() { return }
        let (tx,rx)=std::sync::mpsc::channel(); self.rx=Some(rx); self.installing=true;
        std::thread::spawn(move || { let _=tx.send(Event::Installed(job())); });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};
    fn fixture(version: &str) -> (Vec<u8>,Vec<u8>,[u8;32],Release) {
        let pair=KeyPair::from_seed(Seed::new([7;32]));
        let file=|name: &str| serde_json::json!({"asset":name,"sha256":"ab".repeat(32),"size":123});
        let raw=serde_json::to_vec(&serde_json::json!({"version":version,
            "windows":[file("OyunSaat.exe"),file("WebView2Loader.dll")],
            "linux_deb":file("oyun-saat_0.4.3_amd64.deb")})).unwrap();
        let sig=pair.sk.sign(&raw,None).as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>().into_bytes();
        let assets=["OyunSaat.exe","WebView2Loader.dll","oyun-saat_0.4.3_amd64.deb"].iter().map(|n|
            Asset { name:n.to_string(),browser_download_url:format!("{DOWNLOAD}v{version}/{n}") }).collect();
        (raw,sig,*pair.pk,Release { tag_name:format!("v{version}"),assets })
    }
    #[test] fn valid_signature() {
        let (raw,sig,key,r)=fixture("0.4.3"); assert!(verify(&raw,&sig,&key,r,"0.4.2").is_ok());
    }
    #[test] fn bad_signature() {
        let (mut raw,sig,key,r)=fixture("0.4.3"); raw.push(b' ');
        assert_eq!(verify(&raw,&sig,&key,r,"0.4.2").err().unwrap(),"Güncelleme imzası doğrulanamadı.");
    }
    #[test] fn rollback() {
        let (raw,sig,key,r)=fixture("0.4.3"); assert!(verify(&raw,&sig,&key,r,"0.4.4").is_err());
    }
    #[test] fn tag_mismatch() {
        let (raw,sig,key,mut r)=fixture("0.4.3"); r.tag_name="v0.4.4".into();
        assert!(verify(&raw,&sig,&key,r,"0.4.2").is_err());
    }
    #[test] fn bad_names() {
        for s in ["../a","a..b","a/b","a\\b","","a b","é"] { assert!(!valid_name(s)); }
        assert!(valid_name("oyun-saat_0.4.3_amd64.deb"));
    }
    #[test] fn absent_asset() {
        let (raw,sig,key,mut r)=fixture("0.4.3"); r.assets.pop(); assert!(verify(&raw,&sig,&key,r,"0.4.2").is_err());
    }
    #[test] fn wrong_host() {
        let (raw,sig,key,mut r)=fixture("0.4.3"); r.assets[0].browser_download_url="https://example.com/a".into();
        assert!(verify(&raw,&sig,&key,r,"0.4.2").is_err());
    }
    #[test] fn four_parts() {
        assert!(newer("0.3.7.1","0.3.7")); assert!(!newer("0.3.7","0.3.7.1"));
        assert!(newer("0.4.0","0.3.7.9")); assert!(!newer("0.4.3-rc1","0.4.2"));
        assert_eq!(version_number("0.3.7.1"),30_071);
    }
    #[test] fn file_integrity() {
        let f=File { asset:"a".into(),sha256:"ab".repeat(32),size:2 };
        assert!(validate_file(&f,&[1,2],&"ab".repeat(32)).is_ok());
        assert!(validate_file(&f,&[1],&"ab".repeat(32)).is_err());
        assert!(validate_file(&f,&[1,2],&"cd".repeat(32)).is_err());
    }
}
