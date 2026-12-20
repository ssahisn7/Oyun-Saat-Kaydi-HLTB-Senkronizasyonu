use super::*;
use crate::update::{self, Event};
use windows_sys::Win32::{Security::Cryptography::*, Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_COPY_ALLOWED}};

fn hash(bytes: &[u8]) -> Result<String,String> {
    unsafe {
        let mut alg=null_mut();
        if BCryptOpenAlgorithmProvider(&mut alg,BCRYPT_SHA256_ALGORITHM,null(),0)<0 { return Err("SHA-256 açılamadı.".into()) }
        let mut out=[0u8;32];
        let status=BCryptHash(alg,null(),0,bytes.as_ptr(),bytes.len() as u32,out.as_mut_ptr(),32);
        BCryptCloseAlgorithmProvider(alg,0);
        if status<0 { return Err("SHA-256 hesaplanamadı.".into()) }
        Ok(out.iter().map(|b| format!("{b:02x}")).collect())
    }
}
fn mv(from: &Path, to: &Path) -> Result<(),String> {
    if unsafe { MoveFileExW(wide(&from.to_string_lossy()).as_ptr(),wide(&to.to_string_lossy()).as_ptr(),MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED) }==0 {
        Err(format!("Güncelleme dosyası taşınamadı. {}",io::Error::last_os_error()))
    } else { Ok(()) }
}
fn install(ready: update::Ready, cache: PathBuf, target: PathBuf, exe: PathBuf) -> Result<(),String> {
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let result=(|| {
        for f in &ready.manifest.windows {
            let bytes=network::update_get(update::url(&ready.assets,&f.asset)?,f.size as usize)?;
            update::validate_file(f,&bytes,&hash(&bytes)?)?;
            fs::write(cache.join(&f.asset),bytes).map_err(|e| e.to_string())?;
        }
        let mut changed: Vec<(PathBuf,PathBuf,bool)>=Vec::new();
        for f in &ready.manifest.windows {
            // The running exe may have been renamed by the user; replace that file, not a new OyunSaat.exe.
            let dest=if f.asset=="OyunSaat.exe" { exe.clone() } else { target.join(&f.asset) };
            let old=dest.with_file_name(format!("{}.old",dest.file_name().unwrap().to_string_lossy()));
            let existed=dest.exists();
            let step=(|| {
                if existed { mv(&dest,&old)?; }
                changed.push((dest.clone(),old.clone(),existed));
                mv(&cache.join(&f.asset),&dest)
            })();
            if let Err(e)=step {
                let mut rollback=true;
                for (dest,old,existed) in changed.iter().rev() {
                    if *existed { rollback &= mv(old,dest).is_ok(); } else { let _=fs::remove_file(dest); }
                }
                return Err(if rollback { e } else { format!("{e} Önceki dosyalar geri yüklenemedi; indirme sayfasından yeniden kur.") });
            }
        }
        Ok(())
    })();
    for f in &ready.manifest.windows { let _=fs::remove_file(cache.join(&f.asset)); }
    result
}
pub(super) fn check(window: HWND) { let _=window; app(|a| a.updates.check(true,network::update_get)); }
pub(super) fn start(window: HWND) {
    let Some(ready)=app(|a| {
        if a.any_running() || a.sync.is_some() || a.linking.is_some() { return Err("Oyun kapanınca güncelle".to_string()) }
        if a.updates.rx.is_some() { return Ok(None) }
        if !a.save_and_report() { return Ok(None) }
        Ok(a.updates.ready.clone())
    }) else { return };
    let ready=match ready { Ok(Some(r))=>r, Ok(None)=>return, Err(e)=> { info(window,&e); return } };
    let Ok(exe)=std::env::current_exe() else { return }; let Some(target)=exe.parent() else { return };
    let probe=target.join(format!(".oyun-saat-update-{}",std::process::id()));
    if fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_err() {
        unsafe { ShellExecuteW(window,wide("open").as_ptr(),wide(update::PAGE).as_ptr(),null(),null(),SW_SHOWNORMAL); } return
    }
    let _=fs::remove_file(probe);
    let cache=std::env::var_os("LOCALAPPDATA").map(PathBuf::from).map(|p| p.join("OyunSaat"))
        .or_else(|| app(|a| a.dir.clone())).unwrap().join("update");
    let target=target.to_path_buf();
    app(|a| { a.updates.install(move || install(ready,cache,target,exe)); a.activity="Güncelleme indiriliyor…".into(); });
}
pub(super) fn poll(window: HWND) {
    let event=app(|a| {
        let t=awake_ms();
        if t>=a.updates.next && a.storage.auto_update_check() {
            a.updates.next=t+86_400_000; a.updates.check(false,network::update_get);
        }
        a.updates.poll()
    }).flatten();
    match event {
        Some(Event::Checked(Ok(Some(r)),_)) => {
            if let Some(msg)=app(|a| { let v=r.manifest.version.clone(); let seen=a.storage.update_notified()==v;
                let msg=a.updates.notice(r); if msg.is_some() { a.activity=format!("Oyun Saat {v} hazır."); }
                if seen { None } else { let _=a.storage.mark_update_notified(&v); msg } }).flatten() { balloon(window,"Güncelleme hazır",&msg); }
        }
        Some(Event::Checked(Ok(None),true)) => info(window,&format!("Güncel sürümü kullanıyorsun ({}).",env!("APP_VERSION"))),
        Some(Event::Checked(Err(e),_)) | Some(Event::Installed(Err(e))) => info(window,&e),
        Some(Event::Installed(Ok(()))) => {
            if let Ok(exe)=std::env::current_exe() {
                match std::process::Command::new(exe).arg("--after-update").arg(std::process::id().to_string()).spawn() {
                    Ok(_) => quit_now(window), Err(e)=>info(window,&format!("Yeni sürüm açılamadı. {e}")),
                }
            }
        }
        _=>(),
    }
}
pub(super) fn startup() {
    if let Some(pid)=std::env::args().skip_while(|a| a!="--after-update").nth(1).and_then(|v| v.parse::<u32>().ok()) {
        let h=unsafe { OpenProcess(PROCESS_SYNCHRONIZE,0,pid) };
        if !h.is_null() { let h=Handle(h); unsafe { WaitForSingleObject(h.0,15_000); } }
    }
    if let Ok(exe)=std::env::current_exe() {
        if let Some(dir)=exe.parent() {
            // Only files owned by this updater are eligible for cleanup.
            let own=format!("{}.old",exe.file_name().unwrap_or_default().to_string_lossy());
            for name in [own.as_str(),"WebView2Loader.dll.old"] { let _=fs::remove_file(dir.join(name)); }
        }
    }
}
