use super::*;
use crate::update::{self, Event};

fn install(ready: update::Ready) -> Result<(),String> {
    let dir = glib::user_cache_dir().join("oyun-saat/update");
    fs::create_dir_all(&dir).map_err(|e| format!("Güncelleme klasörü açılamadı. {e}"))?;
    fs::set_permissions(&dir,fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let f = &ready.manifest.linux_deb;
    let path = dir.join(&f.asset);
    let result = (|| {
        let bytes = network::update_get(update::url(&ready.assets,&f.asset)?,f.size as usize)?;
        let hash = glib::Checksum::new(glib::ChecksumType::Sha256).ok_or("SHA-256 açılamadı.")?;
        let mut hash = hash; hash.update(&bytes);
        update::validate_file(f,&bytes,hash.string().as_deref().ok_or("SHA-256 okunamadı.")?)?;
        let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(|e| e.to_string())?;
        out.write_all(&bytes).map_err(|e| e.to_string())?; drop(out);
        let status = std::process::Command::new("pkexec").args(["/usr/bin/apt-get","install","-y"]).arg(&path).status().map_err(|e| e.to_string())?;
        if !status.success() { return Err("Güncelleme iptal edildi veya kurulamadı.".into()) }
        Ok(())
    })();
    let _=fs::remove_file(path); result
}
impl App {
    pub(super) fn update_check(self: &Rc<Self>, manual: bool) {
        self.state.borrow_mut().updates.check(manual,network::update_get);
    }
    pub(super) fn update_install(self: &Rc<Self>) {
        let mut s=self.state.borrow_mut();
        if s.running() || s.busy() { drop(s); self.info("Oyun kapanınca güncelle"); return }
        if s.updates.rx.is_some() { return }
        let Some(ready)=s.updates.ready.clone() else { return };
        s.dirty=true; if !s.save() { return }
        if std::env::current_exe().ok().as_deref()!=Some(Path::new("/usr/bin/oyun-saat")) {
            drop(s); let _=gio::AppInfo::launch_default_for_uri(update::PAGE,gio::AppLaunchContext::NONE); return
        }
        s.updates.install(move || install(ready));
        s.message="Güncelleme kuruluyor…".into();
    }
    pub(super) fn update_poll(self: &Rc<Self>) {
        let mut s=self.state.borrow_mut(); let t=now();
        if t>=s.updates.next && s.storage.auto_update_check() {
            s.updates.next=t+86_400_000; s.updates.check(false,network::update_get);
        }
        let Some(event)=s.updates.poll() else { return };
        match event {
            Event::Checked(Ok(Some(r)),_) => {
                let v=r.manifest.version.clone();
                let seen=s.storage.update_notified()==v;
                if let Some(msg)=s.updates.notice(r) {
                    s.message=format!("Oyun Saat {v} hazır.");
                    if !seen { let _=s.storage.mark_update_notified(&v); }
                    drop(s); if !seen { self.notify("Güncelleme hazır",&msg); } tray::update(self);
                }
            }
            Event::Checked(Ok(None),true) => { drop(s); self.info(&format!("Güncel sürümü kullanıyorsun ({}).",env!("APP_VERSION"))); }
            Event::Checked(Ok(None),false) => (),
            Event::Checked(Err(e),_) | Event::Installed(Err(e)) => { s.message=e.clone(); drop(s); self.info(&e); }
            Event::Installed(Ok(())) => {
                drop(s);
                match std::process::Command::new("/usr/bin/oyun-saat").arg("--after-update").spawn() {
                    Ok(_) => self.finish(), Err(e) => self.info(&format!("Yeni sürüm açılamadı. {e}")),
                }
            }
        }
    }
}
