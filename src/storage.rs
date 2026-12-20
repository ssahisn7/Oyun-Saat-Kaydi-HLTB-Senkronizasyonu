// Local games.json doubles as an offline mirror. Its private metadata and
// window are never serialized into the shared document.
use crate::model::{self, Game, Store};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap, fs, io::{self, Write}, path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "linux")]
mod mount;

pub const WARNING: &str = "Ortak kayıt klasörüne yazılamıyor; süreler yerelde tutuluyor. Windows'ta Hızlı başlatmayı kapat.";
type Replace = fn(&Path, &[u8]) -> io::Result<()>;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Settings {
    #[serde(default = "enabled")]
    auto_update_check: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    update_notified: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    shared_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_uuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_relative: Option<PathBuf>,
}

fn enabled() -> bool { true }
impl Default for Settings {
    fn default() -> Self { Self { auto_update_check: true, update_notified: String::new(), shared_dir: None, shared_id: String::new(),
        shared_uuid: None, shared_label: None, shared_relative: None } }
}

#[derive(Default, Deserialize, Serialize)]
struct Remote {
    games: Vec<Game>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    merged: Vec<model::Merge>,
    #[serde(default)]
    shared_id: String,
    #[serde(default)]
    receipts: BTreeMap<String,String>,
}

#[derive(Default, Deserialize, Serialize)]
struct Local {
    #[serde(flatten)]
    store: Store,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<History>,
}

#[derive(Default, Clone, Deserialize, Serialize)]
struct History {
    client: String,
    bases: BTreeMap<String, Store>,
    // A crash after the remote rename but before the local rename must
    // not cause the same interval to be applied a second time.
    attempt: Option<Attempt>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Attempt {
    shared_id: String,
    nonce: String,
    sent: Store,
}

pub struct Storage {
    local: PathBuf,
    settings: Settings,
    history: Option<History>,
    replace: Replace,
    pub offline: bool,
    retry: u64,
    pub invalidate_images: bool,
    // Modal dialogs and pending link operations hold row indices across polls.
    pub hold_rows: bool,
    #[cfg(target_os = "linux")]
    mount_attempted: bool,
    mount_failed: bool,
}

pub struct Plan {
    dir: PathBuf,
    original: Option<Vec<u8>>,
    pub question: String,
}

fn stamp() -> String {
    format!("{}-{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos(), std::process::id())
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn create(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()
}

fn backup(dir: &Path, data: &[u8]) -> io::Result<()> {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()/86400;
    let date = model::LocalDay::since_epoch(days as i32).key();
    create(&dir.join(format!("games.json.bak-{date}-{}", stamp())), data)
}

fn writable(dir: &Path) -> io::Result<()> {
    fs::OpenOptions::new().write(true).open(dir.join("games.json"))?;
    let probe = dir.join(format!(".oyun-saat-{}", stamp()));
    create(&probe, b"")?;
    fs::remove_file(probe)
}

fn ensure_assets(dir: &Path) -> io::Result<()> {
    // Never create a missing mount point.
    for sub in ["icons","covers"] {
        let path = dir.join(sub);
        if !path.is_dir() { fs::create_dir(path)?; }
    }
    Ok(())
}

fn copy_assets(from: &Path, to: &Path, store: &mut Store, base: Option<&Store>) -> io::Result<()> {
    ensure_assets(to)?;
    if from == to { return Ok(()) }
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for (i, g) in store.games.iter_mut().enumerate() {
        if let Some(link) = &g.hltb {
            let file = format!("covers/{}.png", link.game_id);
            if !to.join(&file).exists() {
                if let Some(bytes) = read(&from.join(&file))? { create(&to.join(file), &bytes)?; }
            }
        }
        let Some(name) = g.custom_icon.as_ref().filter(|n| model::is_safe_icon_filename(n)) else { continue };
        if base.is_some_and(|s| s.find_game(g).is_some_and(|j| s.games[j].custom_icon == g.custom_icon)) {
            continue;
        }
        if let Some(new) = names.get(name) {
            g.custom_icon = Some(new.clone());
            continue;
        }
        let Some(bytes) = read(&from.join("icons").join(name))? else { continue };
        let mut dest = name.clone();
        let dir = to.join("icons");
        if dir.join(name).try_exists()? {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            dest = model::unique_icon_filename(i, nanos, &bytes);
        }
        create(&dir.join(&dest), &bytes)?;
        names.insert(name.clone(), dest.clone());
        g.custom_icon = Some(dest);
    }
    Ok(())
}

impl Storage {
    pub fn update_notified(&self) -> &str { &self.settings.update_notified }
    pub fn mark_update_notified(&mut self, version: &str) -> io::Result<()> {
        let mut next=self.settings.clone(); next.update_notified=version.into();
        (self.replace)(&self.local.join("settings.json"), &serde_json::to_vec(&next)?)?;
        self.settings=next; Ok(())
    }
    pub fn auto_update_check(&self) -> bool { self.settings.auto_update_check }
    pub fn toggle_update_check(&mut self) -> io::Result<()> {
        let mut next = self.settings.clone(); next.auto_update_check = !next.auto_update_check;
        (self.replace)(&self.local.join("settings.json"), &serde_json::to_vec(&next)?)?;
        self.settings = next; Ok(())
    }

    pub fn open(local: &Path, replace: Replace, now: u64) -> io::Result<(Self, Store)> {
        let settings = read(&local.join("settings.json"))?
            .map(|b| serde_json::from_slice(&b)).transpose()?.unwrap_or_default();
        let Local { mut store, history } = read(&local.join("games.json"))?
            .map(|b| serde_json::from_slice(&b)).transpose()?.unwrap_or_default();
        let mut s = Self {
            local: local.into(), settings, history, replace, offline: false, retry: 0,
            invalidate_images: false, hold_rows: false, mount_failed: false,
            #[cfg(target_os = "linux")]
            mount_attempted: false,
        };
        if s.active() {
            s.offline = true;
            if !s.assets().is_absolute() || fs::canonicalize(s.assets()).ok() == Some(fs::canonicalize(local)?) {
                return Err(io::Error::other("Geçersiz ortak kayıt klasörü."));
            }
            s.save(&mut store, now)?;
        }
        Ok((s, store))
    }

    pub fn active(&self) -> bool { self.settings.shared_dir.is_some() }
    pub fn assets(&self) -> &Path { self.settings.shared_dir.as_deref().unwrap_or(&self.local) }

    pub fn title(&self, title: &str) -> String {
        if !self.active() { return title.into() }
        let status = if self.offline && self.mount_failed {
            " (Disk bağlanamadı, yerelde bekliyor)"
        } else if self.offline { " (yerelde bekliyor)" } else { "" };
        format!("{title} — Ortak kayıt{} · {}", status, self.assets().display())
    }

    #[cfg(target_os = "linux")]
    pub fn warning(&self) -> &'static str {
        if self.mount_failed { "Disk bağlanamadı. Süreler yerelde tutuluyor. Diskin takılı olduğunu kontrol et." }
        else { WARNING }
    }

    fn shared_path(&mut self) -> io::Result<PathBuf> {
        let dir = self.assets().to_owned();
        self.mount_failed = false;
        #[cfg(target_os = "linux")]
        if !dir.join("games.json").is_file() {
            if let (Some(uuid), Some(relative)) = (&self.settings.shared_uuid, &self.settings.shared_relative) {
                self.mount_failed = true;
                let new = mount::resolve(uuid, relative, &mut self.mount_attempted)?;
                self.mount_failed = false;
                if fs::canonicalize(&new)? == fs::canonicalize(&self.local)? {
                    return Err(io::Error::other("Geçersiz ortak kayıt klasörü."));
                }
                return Ok(new)
            }
        }
        Ok(dir)
    }

    fn remember(&mut self, dir: PathBuf, id: String, activating: bool) -> io::Result<()> {
        let mut settings = if activating { Settings::default() } else { self.settings.clone() };
        settings.auto_update_check = self.settings.auto_update_check;
        settings.update_notified = self.settings.update_notified.clone();
        settings.shared_dir = Some(dir);
        settings.shared_id = id;
        #[cfg(target_os = "linux")]
        mount::remember(&mut settings);
        if settings != self.settings {
            (self.replace)(&self.local.join("settings.json"), &serde_json::to_vec(&settings)?)?;
            self.settings = settings;
        }
        self.mount_failed = false;
        Ok(())
    }

    pub fn due(&self, now: u64) -> bool { self.offline && now >= self.retry }

    fn local_save(&self, store: &Store) -> io::Result<()> {
        let bytes = if self.history.is_none() {
            serde_json::to_vec(store)?
        } else {
            serde_json::to_vec(&Local { store: store.clone(), history: self.history.clone() })?
        };
        (self.replace)(&self.local.join("games.json"), &bytes)
    }

    fn base(&self, remote: &Remote) -> Option<&Store> {
        let h = self.history.as_ref()?;
        if let Some(attempt) = &h.attempt {
            if attempt.shared_id == remote.shared_id && remote.receipts.get(&h.client) == Some(&attempt.nonce) {
                return Some(&attempt.sent);
            }
        }
        h.bases.get(&remote.shared_id)
    }

    pub fn plan(&self, store: &Store, dir: PathBuf) -> io::Result<Plan> {
        if !dir.is_absolute() || fs::canonicalize(&dir)? == fs::canonicalize(&self.local)? {
            return Err(io::Error::other("Yerel kayıt klasöründen farklı bir klasör seç."));
        }
        let original = read(&dir.join("games.json"))?;
        let remote: Remote = original.as_deref().map(serde_json::from_slice).transpose()?.unwrap_or_default();
        let base = self.base(&remote);
        let counts = model::merge(base, store, &Store { games: remote.games, merged: remote.merged, window: None }).1;
        let policy = if base.is_some() {"Yalnızca son birleştirmeden sonraki farklar aktarılacak."}
            else {"Eşleşen oyunların süreleri ve günlük kayıtları toplanacak."};
        let mut question = format!("{}\n{} oyun birleşecek, {} oyun eklenecek. {}\nMevcut kayıtlar yedeklenecek.",
            dir.display(), counts.matched, counts.added, policy);
        if !counts.conflicts.is_empty() {
            question.push_str(&format!("\nHLTB bağlantıları farklı. Şu oyunlarda ortak bağlantı korunacak\n{}", counts.conflicts.join(", ")));
        }
        question.push_str("\nDevam edilsin mi?");
        Ok(Plan { dir, original, question })
    }

    pub fn enable(&mut self, store: &mut Store, plan: Plan) -> io::Result<()> {
        let Plan { dir, original, .. } = plan;
        if read(&dir.join("games.json"))? != original {
            return Err(io::Error::other("Ortak kayıt değişti. Klasörü tekrar seç."));
        }
        if let Some(bytes) = read(&self.local.join("games.json"))? { backup(&self.local, &bytes)?; }
        if let Some(bytes) = &original { backup(&dir, bytes)?; }
        let id = self.transfer(store, &dir, original.as_deref(), true)?;
        self.remember(dir, id, true)?;
        self.offline = false;
        Ok(())
    }

    pub fn disable(&mut self, store: &mut Store) -> io::Result<()> {
        let mut local = store.clone();
        if self.active() && self.assets().is_dir() {
            copy_assets(self.assets(), &self.local, &mut local, None)?;
        }
        self.local_save(&local)?;
        let settings = Settings { auto_update_check: self.settings.auto_update_check, update_notified: self.settings.update_notified.clone(), ..Settings::default() };
        (self.replace)(&self.local.join("settings.json"), &serde_json::to_vec(&settings)?)?;
        self.settings = settings;
        self.offline = false;
        *store = local;
        Ok(())
    }

    pub fn save(&mut self, store: &mut Store, now: u64) -> io::Result<()> {
        if !self.active() || (self.offline && !self.due(now)) {
            return self.local_save(store);
        }
        let result = self.shared_path().and_then(|dir| {
            let bytes = fs::read(dir.join("games.json"))?;
            let id = self.transfer(store, &dir, Some(&bytes), false)?;
            self.remember(dir, id, false)
        });
        match result {
            Ok(()) => {
                self.invalidate_images |= self.offline;
                self.offline = false;
            }
            Err(error) => {
                eprintln!("Ortak kayıt güncellenemedi. {error}");
                self.offline = true;
                self.retry = now.saturating_add(60_000);
                self.local_save(store)?;
            }
        }
        Ok(())
    }

    fn transfer(&mut self, store: &mut Store, dir: &Path, bytes: Option<&[u8]>, activating: bool) -> io::Result<String> {
        let mut remote: Remote = bytes.map(serde_json::from_slice).transpose()?.unwrap_or_default();
        let new = remote.shared_id.is_empty();
        let expected = &self.settings.shared_id;
        if !activating && !expected.is_empty() {
            if remote.shared_id.is_empty() { remote.shared_id = expected.clone() }
            if &remote.shared_id != expected { return Err(io::Error::other("Ortak kayıt kimliği değişti.")) }
        }
        if remote.shared_id.is_empty() { remote.shared_id = stamp() }
        let id = remote.shared_id.clone();
        let base = self.base(&remote);
        let mut importing;
        let memory = if activating {
            importing = store.clone();
            copy_assets(self.assets(), dir, &mut importing, base)?;
            &importing
        } else {
            &*store
        };
        let disk = Store { games: std::mem::take(&mut remote.games), merged: std::mem::take(&mut remote.merged), window: None };
        if disk.merged.iter().any(|rule| !memory.merged.contains(rule)) &&
            ((self.hold_rows && !activating) || memory.games.iter().any(|g| g.running)) {
            return Err(io::Error::other("Ortak birleştirme oyun veya işlem bitince uygulanacak."));
        }
        let (merged, _) = model::merge(base, memory, &disk);
        // Only persisted fields count. Running/session counters are skipped by serde.
        let changed = merged.merged != disk.merged || serde_json::to_vec(&merged.games)? != serde_json::to_vec(&disk.games)?;
        // A read-only mount can still contain newer games and confirmations.
        // Keep the disk values as baseline, never the unsent merged values.
        if !activating && self.offline {
            if let Err(error) = writable(dir) {
                // Also retain a changed mount point for a readable NTFS volume.
                if dir != self.assets() { self.remember(dir.to_owned(), id.clone(), false)?; }
                self.settings.shared_id = id.clone();
                let history = self.history.get_or_insert_with(|| History { client: stamp(), ..Default::default() });
                history.bases.insert(id, disk);
                history.attempt = None;
                *store = merged;
                self.invalidate_images = true;
                return Err(error);
            }
        }
        // Preserve an acknowledged but interrupted operation before replacing its nonce.
        let prior = base.filter(|_| self.history.as_ref().is_some_and(|h| h.attempt.is_some())).cloned();
        let history = self.history.get_or_insert_with(|| History { client: stamp(), ..Default::default() });
        if activating || new || changed {
            if let Some(b) = prior { history.bases.insert(id.clone(), b); }
            let nonce = stamp();
            remote.receipts.insert(history.client.clone(), nonce.clone());
            history.attempt = Some(Attempt { shared_id: id.clone(), nonce, sent: store.clone() });
            remote.games = merged.games.clone();
            remote.merged = merged.merged.clone();
            self.local_save(store)?;
            if read(&dir.join("games.json"))?.as_deref() != bytes {
                return Err(io::Error::other("Ortak kayıt değişti."));
            }
            (self.replace)(&dir.join("games.json"), &serde_json::to_vec(&remote)?)?;
        }
        self.invalidate_images |= activating || store.merged != merged.merged || store.games.iter().zip(&merged.games).any(|(a, b)| a.custom_icon != b.custom_icon || a.hltb != b.hltb);
        *store = merged;
        let history = self.history.as_mut().unwrap();
        history.attempt = None;
        history.bases.insert(id.clone(), store.clone());
        self.local_save(store)?;
        Ok(id)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
