use super::*;
use gtk::cairo;

fn sample_state() -> State {
    let dir = std::env::temp_dir().join(format!("oyun-saat-{}",glib::uuid_string_random()));
    let mut state = State::open(dir).unwrap();
    state.store =
        serde_json::from_value(serde_json::json!({"games":[{"exe":"/games/karavan","display_name":"Kayıp Karavan","played_ms":7200000,
            "hltb":{"record_id":42,"user_id":10,"game_id":123,"base_seconds":7200,"local_at_link_ms":7200000,"confirmed_seconds":7200}},
            {"exe":"/games/ada","display_name":"Sisli Ada","played_ms":300000}]})).unwrap();
    state
}

#[test]
fn after_last_close_only_and_pending_saved_before_send() {
    let mut s = sample_state();
    let day = today();
    let start = s.last;
    let poll = |s: &mut State, ms, ids: &[usize]| {
        let found = ids.iter().copied().collect();
        s.observe(start + ms, ms, ms, Some(&found), day)
    };
    network::save_cookie(&s.dir, "hltb_alive=test").unwrap();
    assert_eq!(poll(&mut s,0,&[0,1]).len(),2);
    poll(&mut s, 3000, &[0, 1]);
    poll(&mut s, 6000, &[1]);
    assert_eq!(s.send_after,start+SEND_DELAY);
    s.paused = true;
    poll(&mut s, 9000, &[1]);
    assert_eq!(s.store.games[1].played_ms,306000);
    poll(&mut s, 12000, &[]);
    assert!(!s.paused);
    let deadline = start + 612000;
    assert_eq!(s.send_after,deadline);
    assert!(s.queue(deadline-1,false).is_empty());
    let jobs = s.queue(deadline, false);
    assert_eq!(jobs[0].1,7203);
    let saved = State::open(s.dir.clone()).unwrap();
    assert_eq!(saved.store.games[0].hltb.as_ref().unwrap().pending_seconds,Some(7203));
    s.syncing = false;
    assert!(s.queue(deadline+RETRY-1,false).is_empty());
    assert_eq!(s.queue(deadline+RETRY,false)[0].1,7203);
    fs::remove_dir_all(s.dir).unwrap()
}

#[test]
fn proc_can_see_own_executable() {
    let mut s = sample_state();
    s.store.games[1].exe = std::env::current_exe().unwrap().to_str().unwrap().into();
    assert_eq!(tracking::running(&s.store.games).unwrap(),HashSet::from([1]));
    fs::remove_dir_all(s.dir).unwrap();
}

#[test]
fn generation_order() {
    assert_eq!(generation("0.3.7.1"),30071);
    assert!(generation("0.4.0")>generation("0.3.9"));
}

#[test]
fn cairo_draws_empty_and_active_states() {
    let mut s = sample_state();
    let mut images = gfx::Images::default();
    let found = HashSet::from([0]);
    s.observe(s.last, 0, 0, Some(&found), today());
    let g = &mut s.store.games[0];
    g.observe(true, 3599000, 0, today());
    s.hover = Some(6);
    for (w, h) in [(CLIENT_W, CLIENT_H), (MIN_W, MIN_H), (1920, 700)] {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        gfx::draw(&cr, w, h, &s, &mut images);
        cr.status().unwrap();
        drop(cr);
        surface.with_data(|data| assert!(data.chunks_exact(4).any(|p|p==[176,232,126,255]))).unwrap();
        if let Some(dir) = std::env::var_os("OYUN_TEST_RENDER") {
            let mut file = fs::File::create(Path::new(&dir).join(format!("oyun-{w}.png"))).unwrap();
            surface.write_to_png(&mut file).unwrap();
        }
        s.store.games.clear();
    }
    fs::remove_dir_all(s.dir).unwrap();
}

#[test]
fn png_decode_and_optional_pe_resource() {
    let icon = include_bytes!("../../packaging/linux/io.github.ssahisn7.OyunSaat.png");
    let image = gfx::decode(icon.to_vec(), 32, true).unwrap();
    assert_eq!((image.width(),image.height()),(32,32));
    if let Ok(path) = std::env::var("OYUN_TEST_PE") {
        let data = icons::executable(&path).unwrap();
        assert_eq!(model::validate_png(&data),Ok((48,48)));
    }
}

#[test]
fn proc_matches_secondary_executable() {
    let mut s = sample_state();
    s.store.games[0].add_path(std::env::current_exe().unwrap().to_str().unwrap());
    assert_eq!(tracking::running(&s.store.games).unwrap(), HashSet::from([0]));
    fs::remove_dir_all(s.dir).unwrap();
}

#[test]
fn proc_wine_z_drive_matches_windows_suffix() {
    use std::{os::unix::process::CommandExt, process::Command };
    let mut s = sample_state();
    s.store.games[0].exe = r"D:\Oyunlar\Karavan\K.exe".into();
    s.store.games[1].exe = r"D:\K.exe".into();
    let mut child = Command::new("sleep")
        .arg0(r"Z:\media\u\Disk\oyunlar\karavan\k.EXE").arg("5").spawn().unwrap();
    let found = tracking::running(&s.store.games);
    let _ = child.kill();
    child.wait().unwrap();
    fs::remove_dir_all(s.dir).unwrap();
    assert_eq!(found.unwrap(), HashSet::from([0]));
}

// Isolate the Cairo caches and polling state from GTK and the display server.
// Run this test alone with --nocapture for diagnostic (non-asserted) PSS.
#[test]
fn idle_tracking_after_releasing_cairo_images() {
    fn pss(stage: &str) {
        if let Ok(text) = fs::read_to_string("/proc/self/smaps_rollup") {
            if let Some(value) = text.lines().find(|l| l.starts_with("Pss:")) {
                eprintln!("{stage} {value}");
            }
        }
    }
    let mut s = sample_state();
    let original = s.store.clone();
    {
        let mut images = gfx::Images::default();
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, CLIENT_W, CLIENT_H).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        gfx::draw(&cr, CLIENT_W, CLIENT_H, &s, &mut images);
        cr.status().unwrap();
        pss("Cairo");
    }
    #[cfg(target_env = "gnu")]
    ui::trim();
    pss("Released");
    let none = HashSet::new();
    let day = today();
    let start = s.last;
    for i in 1..=28_800 {
        let t = start + i * POLL;
        assert!(s.observe(t, t, t, Some(&none), day).is_empty());
        assert!(s.queue(t, false).is_empty());
    }
    pss("After 28800 polls");
    assert!(s.store == original);
    assert!(s.attempted.is_empty() && !s.dirty && !s.fetching && !s.busy());
    fs::remove_dir_all(s.dir).unwrap();
}
