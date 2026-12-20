use super::*;
use crate::{linux::replace, model::WindowRect};
use std::os::unix::fs::PermissionsExt;

struct Fixture { root: PathBuf, a: PathBuf, b: PathBuf, shared: PathBuf }
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("oyun-saat-{}", gtk4::glib::uuid_string_random()));
        let a = root.join("windows");
        let b = root.join("linux");
        let shared = root.join("shared");
        for dir in [&a, &b, &shared] { fs::create_dir_all(dir).unwrap() }
        for (dir, exe, ms) in [(&a,r"D:\Games\x.exe", 3000), (&b,"/mnt/d/games/X.exe", 2000)] {
            let mut s = Store::default();
            s.games.push(Game { exe: exe.into(), played_ms: ms, daily: BTreeMap::from([("2026-12-19".into(), ms)]), ..Default::default() });
            s.window = Some(WindowRect { x: ms as i32, y: 0, w: 800, h: 900, maximized: false });
            write(dir, &s);
        }
        Self { root, a, b, shared }
    }
    fn enable(&self, local: &Path) -> (Storage, Store) {
        let (mut s, mut m) = open(local);
        let plan = s.plan(&m, self.shared.clone()).unwrap();
        s.enable(&mut m, plan).unwrap();
        (s, m)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.shared, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn open(dir: &Path) -> (Storage, Store) { Storage::open(dir, replace, 100).unwrap() }
fn write(dir: &Path, store: &Store) { replace(&dir.join("games.json"), &serde_json::to_vec(store).unwrap()).unwrap() }
fn load(dir: &Path) -> Store { serde_json::from_slice(&fs::read(dir.join("games.json")).unwrap()).unwrap() }
fn add(m: &mut Store, ms: u64) {
    let g = &mut m.games[0];
    g.played_ms += ms;
    *g.daily.get_mut("2026-12-19").unwrap() += ms;
}
fn check(dir: &Path, ms: u64) {
    let m = load(dir);
    assert_eq!(m.games.len(), 1);
    assert_eq!(m.games[0].played_ms, ms);
    assert_eq!(m.games[0].daily["2026-12-19"], ms);
}
fn backups(dir: &Path)->Vec<PathBuf> {
    fs::read_dir(dir).unwrap().flatten().filter(|e|e.file_name().to_string_lossy().starts_with("games.json.bak-")).map(|e|e.path()).collect()
}

#[test]
fn two_clients_keep_local_windows_and_backups_and_rejoin_once() {
    let f = Fixture::new();
    let original = fs::read(f.a.join("games.json")).unwrap();
    f.enable(&f.a);
    assert_eq!(fs::read(&backups(&f.a)[0]).unwrap(), original);
    let before = fs::read(f.shared.join("games.json")).unwrap();
    let (mut linux, mut m) = f.enable(&f.b);
    assert_eq!(fs::read(&backups(&f.shared)[0]).unwrap(), before);
    assert_eq!(backups(&f.b).len(), 1);
    check(&f.shared, 5000);
    assert_eq!(m.window.unwrap().x, 2000);
    assert_eq!(open(&f.a).1.window.unwrap().x, 3000);
    assert!(load(&f.shared).window.is_none());
    linux.disable(&mut m).unwrap();
    let (mut off, mut m) = open(&f.b);
    assert!(!off.active());
    add(&mut m, 77);
    off.save(&mut m, 200).unwrap();
    check(&f.shared, 5000);
    f.enable(&f.b);
    check(&f.shared, 5077);
    f.enable(&f.b);
    check(&f.shared, 5077);
    assert_eq!(open(&f.a).1.games[0].paths, ["/mnt/d/games/X.exe"]);
}

#[test]
fn offline_restart_merges_only_unsent_changes_with_newer_disk() {
    let f = Fixture::new();
    f.enable(&f.a);
    f.enable(&f.b);
    let hidden = f.root.join("unmounted");
    fs::rename(&f.shared, &hidden).unwrap();
    let (mut offline, mut m) = open(&f.b);
    assert!(offline.offline);
    add(&mut m, 1000);
    offline.save(&mut m, 200).unwrap();
    check(&f.b, 6000);
    let (mut offline, mut m) = open(&f.b);
    add(&mut m, 300);
    offline.save(&mut m, 500).unwrap();
    assert!(!f.shared.exists());
    fs::rename(hidden, &f.shared).unwrap();
    let (mut other, mut other_m) = open(&f.a);
    add(&mut other_m, 200);
    other.save(&mut other_m, 600).unwrap();
    assert!(!offline.due(60_099));
    assert!(offline.due(60_100));
    offline.save(&mut m, 60_100).unwrap();
    assert!(!offline.offline);
    check(&f.shared, 6500);
    check(&f.b, 6500);
    open(&f.b);
    open(&f.a);
    check(&f.shared, 6500);
}

#[test]
fn read_only_directory_loads_newer_disk_and_retries_without_double_counting() {
    let f = Fixture::new();
    f.enable(&f.a);
    f.enable(&f.b);
    fs::set_permissions(&f.shared, fs::Permissions::from_mode(0o500)).unwrap();
    let (mut s, mut m) = open(&f.a);
    assert_eq!(m.games[0].played_ms, 5000);
    // Root may still write a mode-0500 directory.
    if fs::File::create_new(f.shared.join("probe")).is_err() { assert!(s.offline) }
    add(&mut m, 100);
    s.save(&mut m, 110).unwrap();
    if s.offline { check(&f.shared, 5000) }
    check(&f.a, 5100);
    fs::set_permissions(&f.shared, fs::Permissions::from_mode(0o700)).unwrap();
    s.save(&mut m, 60_110).unwrap();
    check(&f.shared, 5100);
    open(&f.a);
    check(&f.shared, 5100);
}

#[test]
fn ack_survives_interruption_between_atomic_replaces() {
    let f = Fixture::new();
    let (mut s, mut m) = f.enable(&f.a);
    add(&mut m, 10);
    // Capture the durable local document at the exact moment of remote commit.
    fn capture(path: &Path, bytes: &[u8])->io::Result<()> {
        if path.ends_with("shared/games.json") {
            let root = path.parent().unwrap().parent().unwrap();
            fs::copy(root.join("windows/games.json"), root.join("interrupted"))?;
        }
        replace(path, bytes)
    }
    s.replace = capture;
    s.save(&mut m, 200).unwrap();
    fs::rename(f.root.join("interrupted"), f.a.join("games.json")).unwrap();
    f.enable(&f.b);
    check(&f.shared, 5010);
    open(&f.a);
    check(&f.shared, 5010);
}

#[test]
fn changed_or_invalid_file_is_never_blindly_replaced() {
    let f = Fixture::new();
    let (mut s, mut m) = open(&f.a);
    let plan = s.plan(&m, f.shared.clone()).unwrap();
    let path = f.shared.join("games.json");
    fs::write(&path, b"broken").unwrap();
    assert!(s.enable(&mut m, plan).is_err());
    assert!(s.plan(&m, f.shared.clone()).is_err());
    assert!(s.plan(&m, f.a.clone()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"broken");
    fs::remove_file(&path).unwrap();
    let (mut s, mut m) = f.enable(&f.a);
    let mut external = load(&f.shared);
    add(&mut external, 1000);
    write(&f.shared, &external);
    add(&mut m, 400);
    s.save(&mut m, 300).unwrap();
    check(&f.shared, 4400);
    fs::write(&path, b"{").unwrap();
    add(&mut m, 1);
    s.save(&mut m, 500).unwrap();
    assert!(s.offline);
    assert_eq!(fs::read(&path).unwrap(), b"{");
    check(&f.a, 4401);
}

#[test]
fn conflicting_icon_name_is_copied_safely_without_session_files() {
    let f = Fixture::new();
    ensure_assets(&f.shared).unwrap();
    ensure_assets(&f.a).unwrap();
    fs::write(f.a.join("icons/test.png"), b"mine").unwrap();
    fs::write(f.shared.join("icons/test.png"), b"old").unwrap();
    fs::write(f.a.join("hltb-session.dat"), b"private").unwrap();
    fs::create_dir(f.a.join("hltb-browser")).unwrap();
    let mut m = load(&f.a);
    m.games[0].custom_icon = Some("test.png".into());
    write(&f.a, &m);
    f.enable(&f.a);
    let m = load(&f.shared);
    let name = m.games[0].custom_icon.as_ref().unwrap();
    assert_ne!(name,"test.png");
    assert_eq!(fs::read(f.shared.join("icons").join(name)).unwrap(), b"mine");
    assert_eq!(fs::read(f.shared.join("icons/test.png")).unwrap(), b"old");
    assert!(!f.shared.join("hltb-session.dat").exists());
    assert!(!f.shared.join("hltb-browser").exists());
}

#[test]
fn failed_replace_leaves_local_delta_for_restart() {
    let f = Fixture::new();
    let (mut s, mut m) = f.enable(&f.a);
    fn fail_shared(path: &Path, bytes: &[u8])->io::Result<()> {
        if path.ends_with("shared/games.json") { return Err(io::ErrorKind::PermissionDenied.into()) }
        replace(path, bytes)
    }
    s.replace = fail_shared;
    add(&mut m, 120);
    s.save(&mut m, 200).unwrap();
    assert!(s.offline);
    check(&f.a, 3120);
    check(&f.shared, 3000);
    f.enable(&f.b);
    open(&f.a);
    open(&f.a);
    check(&f.shared, 5120);
}

#[test]
fn legacy_remote_window_is_ignored_even_if_malformed() {
    let f = Fixture::new();
    fs::write(f.shared.join("games.json"), br#"{"window":"ignore","games":[]}"#).unwrap();
    let (s, m) = f.enable(&f.a);
    assert!(s.active());
    assert_eq!(m.window.unwrap().x, 3000);
    let json: serde_json::Value = serde_json::from_slice(&fs::read(f.shared.join("games.json")).unwrap()).unwrap();
    assert!(json.get("window").is_none() && json.get("history").is_none());
}

#[test]
fn offline_retry_then_reopen_counts_once() {
    let f = Fixture::new();
    let local = f.root.join("solo");
    fs::create_dir_all(&local).unwrap();
    let mut w = Store::default();
    w.games.push(Game { exe: r"D:\Oyunlar\Deneme\DenemeOyunu.exe".into(), played_ms: 3_600_000,
        daily: BTreeMap::from([("2026-12-18".into(), 3_600_000)]), ..Default::default() });
    write(&f.shared, &w);
    replace(&local.join("settings.json"), format!("{{\"shared_dir\":{:?}}}", f.shared).as_bytes()).unwrap();
    let total = |d: &Path| load(d).games[0].played_ms;
    let (mut s, mut m) = Storage::open(&local, replace, 100).unwrap();
    m.games[0].played_ms += 63_064; *m.games[0].daily.entry("2026-12-19".into()).or_default() += 63_064;
    s.save(&mut m, 1000).unwrap();
    fs::set_permissions(f.shared.join("games.json"), fs::Permissions::from_mode(0o400)).unwrap();
    fs::set_permissions(&f.shared, fs::Permissions::from_mode(0o500)).unwrap();
    m.games[0].played_ms += 69_069; *m.games[0].daily.get_mut("2026-12-19").unwrap() += 69_069;
    s.save(&mut m, 2000).unwrap();
    m.games[0].played_ms += 1_000; *m.games[0].daily.get_mut("2026-12-19").unwrap() += 1_000;
    s.save(&mut m, 62_001).unwrap();
    fs::set_permissions(&f.shared, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(f.shared.join("games.json"), fs::Permissions::from_mode(0o600)).unwrap();
    s.save(&mut m, 70_000).unwrap();
    s.save(&mut m, 80_000).unwrap();
    drop(s);
    let (mut s, mut m) = Storage::open(&local, replace, 100).unwrap();
    s.save(&mut m, 200).unwrap();
    assert_eq!(total(&f.shared), 3_733_133);
}

fn two_games(f: &Fixture) {
    let mut m = load(&f.a);
    m.games.push(Game { exe: "/native/different.x86_64".into(), played_ms: 4000,
        daily: BTreeMap::from([("2026-12-19".into(), 4000)]), ..Default::default() });
    write(&f.a, &m);
    f.enable(&f.a);
    f.enable(&f.b);
}

#[test]
fn manual_merge_and_extra_path_survive_both_clients_reopening() {
    let f = Fixture::new();
    two_games(&f);
    let (mut s, mut m) = open(&f.a);
    m.games[0].add_path("C:/other/game.exe");
    s.save(&mut m, 110).unwrap();
    assert!(open(&f.b).1.games[0].locations().any(|p| p == "C:/other/game.exe"));
    m.merge_into(0, 1).unwrap();
    s.save(&mut m, 120).unwrap();
    check(&f.shared, 9000);
    for dir in [&f.b, &f.a, &f.b] {
        let (_, m) = open(dir);
        check(dir, 9000);
        check(&f.shared, 9000);
        assert_eq!(m.games[0].exe, "/native/different.x86_64");
        assert_eq!(m.games[0].locations().count(), 4);
        assert_eq!(m.merged.len(), 1);
    }
}

#[test]
fn offline_time_on_removed_game_moves_once_even_after_a_restart() {
    let f = Fixture::new();
    two_games(&f);
    let hidden = f.root.join("unmounted");
    fs::rename(&f.shared, &hidden).unwrap();
    let (mut b, mut stale) = open(&f.b);
    add(&mut stale, 1234);
    stale.games[0].add_path("/offline/alternate");
    b.save(&mut stale, 110).unwrap();
    fs::rename(hidden, &f.shared).unwrap();
    let (mut a, mut m) = open(&f.a);
    m.merge_into(0, 1).unwrap();
    add(&mut m, 300);
    a.save(&mut m, 120).unwrap();
    check(&f.shared, 9300);
    let (_, m) = open(&f.b);
    assert!(m.games[0].locations().any(|p| p == "/offline/alternate"));
    check(&f.shared, 10534);
    open(&f.a);
    open(&f.b);
    check(&f.a, 10534);
    check(&f.b, 10534);
    check(&f.shared, 10534);
}

#[test]
fn retry_defers_external_merge_while_a_dialog_uses_row_indices() {
    let f = Fixture::new();
    two_games(&f);
    let (mut b, mut stale) = open(&f.b);
    let (mut a, mut m) = open(&f.a);
    m.merge_into(1, 0).unwrap();
    a.save(&mut m, 110).unwrap();
    b.hold_rows = true;
    add(&mut stale, 220);
    b.save(&mut stale, 200).unwrap();
    assert!(b.offline);
    assert_eq!(stale.games.len(), 2);
    b.hold_rows = false;
    b.save(&mut stale, 60200).unwrap();
    check(&f.shared, 9220);
    check(&f.b, 9220);
}

#[test]
fn new_offline_target_keeps_its_exe_after_merging_a_shared_game() {
    let f = Fixture::new();
    f.enable(&f.a);
    f.enable(&f.b);
    let (mut a, mut m) = open(&f.a);
    m.games.push(Game { exe: "C:/version2.exe".into(), ..Default::default() });
    m.merge_into(0, 1).unwrap();
    a.save(&mut m, 110).unwrap();
    let (_, m) = open(&f.b);
    assert_eq!(m.games[0].exe, "C:/version2.exe");
    assert_eq!(m.games[0].locations().count(), 3);
    check(&f.shared, 5000);
}

#[test]
fn update_settings_survive_old_json_and_sharing() {
    let f=Fixture::new();
    let (mut s,mut m)=open(&f.a);
    assert!(s.auto_update_check());
    s.toggle_update_check().unwrap(); s.mark_update_notified("0.4.3").unwrap();
    let plan=s.plan(&m,f.shared.clone()).unwrap(); s.enable(&mut m,plan).unwrap();
    assert!(!s.auto_update_check());
    s.disable(&mut m).unwrap();
    let (s,_)=open(&f.a);
    assert!(!s.auto_update_check()); assert_eq!(s.update_notified(),"0.4.3");
}
