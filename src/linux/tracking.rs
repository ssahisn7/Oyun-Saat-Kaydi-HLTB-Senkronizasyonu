use crate::model::{self,Game};
use gtk4::{gio, glib};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

pub fn is_exe(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
}

fn wine_path(arg: &str) -> Option<String> {
    let arg = arg.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(arg);
    let arg = arg.strip_prefix(r"\\?\").unwrap_or(arg);
    let arg = arg.strip_prefix("Z:").or_else(|| arg.strip_prefix("z:")).unwrap_or(arg);
    let path = arg.replace('\\', "/");
    if !path.starts_with('/') || !is_exe(&path) { return None }
    let mut out = PathBuf::new();
    for part in Path::new(&path).components() {
        if part == std::path::Component::ParentDir {
            out.pop();
        } else { out.push(part) }
    }
    Some(out.to_str()?.to_lowercase())
}

pub fn same(a: &str, b: &str) -> bool {
    a == b || wine_path(a).is_some_and(|v| Some(v) == wine_path(b))
}

fn command_paths(bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    // An editor or file manager opening an .exe is not a running game.
    // Wine can rewrite argv[0] to the Windows path. Proton can instead
    // leave the executable after the interpreter and launcher arguments.
    let mut launcher = false;
    bytes.split(|&v| v == 0).enumerate().filter_map(move |(index, arg)| {
        let arg = std::str::from_utf8(arg).ok()?;
        let base = arg.rsplit('/').next().unwrap_or_default();
        if matches!(base, "wine" | "wine64" | "wine-preloader" | "wine64-preloader"
            | "proton" | "proton-run" | "umu-run" | "wine-staging") {
            launcher = true;
        }
        if index != 0 && !launcher { return None }
        wine_path(arg).or_else(|| {
            let path = arg.trim_matches('"');
            (model::windows_path(path) && is_exe(path)).then(|| path.to_lowercase())
        })
    })
}

pub fn running(games: &[Game]) -> io::Result<HashSet<usize>> {
    let mut found = HashSet::new();
    let mut windows = HashMap::new();
    let mut native = HashMap::new();
    for (i, g) in games.iter().enumerate() {
        for location in g.locations() {
            if model::windows_path(location) {
                windows.insert(location.to_owned(),i);
                continue;
            }
            let canonical = fs::canonicalize(location).ok();
            for path in std::iter::once(Path::new(location)).chain(canonical.as_deref()) {
                native.insert(path.to_owned(), i);
                if let Some(key) = path.to_str().and_then(wine_path) {
                    windows.insert(key, i);
                }
            }
        }
    }
    let lookup = |path: &str| {
        windows.get(path).copied().or_else(|| windows.iter().find_map(|(p,&i)|
            (model::same_path(p,path) || model::mapped_path(p,path)).then_some(i)))
    };
    for entry in fs::read_dir("/proc")?.flatten() {
        if !entry.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue
        }
        let pid = entry.path();
        if let Ok(exe) = fs::read_link(pid.join("exe")) {
            if let Some(&i) = native.get(&exe) { found.insert(i); }
            else if let Some(path) = exe.to_str().filter(|p| is_exe(p)) {
                found.extend(lookup(path));
            }
        }
        if !windows.is_empty() {
            if let Ok(bytes) = fs::read(pid.join("cmdline")) {
                found.extend(command_paths(&bytes).filter_map(|p| lookup(&p)));
            }
        }
    }
    Ok(found)
}

fn idle_ms(bus: &gio::DBusConnection) -> Option<u64> {
    let call = |service: &str, path: &str, method: &str| {
        bus.call_sync(Some(service), path, service, method, None,
            None, gio::DBusCallFlags::NO_AUTO_START, 200, gio::Cancellable::NONE).ok()
    };
    let mutter = call("org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core",
        "GetIdletime").and_then(|v| v.get::<(u64,)>().map(|t| t.0));
    mutter.or_else(|| {
        let value = call("org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver", "GetSessionIdleTime")?;
        value.get::<(u32,)>().map(|t| u64::from(t.0) * 1000)
    })
}

// GetIdletime is sampled on the other side of D-Bus. Do not reset the
// unverified interval on each round-trip or on whole-second rounding.
fn last_input(now: u64, idle: Option<u64>, previous: Option<u64>, pad: bool, connected: bool) -> u64 {
    if pad || (idle.is_none() && !connected) { return now }
    let candidate = idle.map(|ms| now.saturating_sub(ms));
    match (previous, candidate) {
        (Some(last), Some(t)) if t > last.saturating_add(1050) => t,
        (Some(last), _) => last,
        (None, t) => t.unwrap_or(now),
    }
}

#[derive(Default)]
pub struct Input {
    pads: HashMap<PathBuf, Pad>,
    last: Option<u64>,
}

impl Input {
    pub fn read(&mut self, bus: Option<&gio::DBusConnection>) -> (u64, u64) {
        let idle = bus.and_then(idle_ms);
        let mut moved = false;
        self.pads.retain(|path, pad| {
            if !path.exists() { return false }
            match pad.read() {
                Ok(active) => { moved |= active; true }
                Err(_) => false,
            }
        });
        if let Ok(entries) = fs::read_dir("/dev/input") {
            for e in entries.flatten() {
                if !e.file_name().as_encoded_bytes().starts_with(b"event") ||
                    self.pads.contains_key(&e.path()) {
                    continue
                }
                if let Some(pad) = Pad::open(&e.path()) {
                    self.pads.insert(e.path(), pad);
                    moved = true;
                }
            }
        }
        let now = glib::monotonic_time() as u64 / 1000;
        let last = last_input(now, idle, self.last, moved, !self.pads.is_empty());
        self.last = Some(last);
        (now, last)
    }
}

struct Pad {
    file: File,
    // Current value and full range, from EVIOCGABS.
    axes: HashMap<u16, (i32, i64)>,
}

fn changed(code: u16, old: i32, new: i32, span: i64) -> bool {
    let delta = i64::from(old.abs_diff(new));
    match code {
        16..=23 => delta != 0,
        // hats
        2 | 5 | 9 | 10 => delta * 255 > span * 40,
        _ => delta * 65535 > span * 6000,
    }
}

// Linux input.h, EVIOCGBIT and EVIOCGABS use _IOC_READ with type 'E'.
fn ev_read<const N : usize>(f: &File, nr: u8) -> Option<[u8; N]> {
    unsafe extern "C" {
        fn ioctl(fd: i32, request: usize, ...) -> i32;
    }
    let mut buf = [0u8; N];
    let request = 0x80004500usize | (N << 16) | usize::from(nr);
    // SAFETY: the request encodes exactly the writable buffer size.
    (unsafe { ioctl(f.as_raw_fd(), request, buf.as_mut_ptr()) } >= 0).then_some(buf)
}

impl Pad {
    fn open(path: &Path) -> Option<Self> {
        let file = File::options().read(true).custom_flags(0o4000).open(path).ok()?; // O_NONBLOCK
        let keys = ev_read::<96>(&file, 0x21)?;
        if !(0x120..0x140).any(|n| keys[n / 8] & (1 << (n % 8)) != 0) {
            return None
        }
        let mut axes = HashMap::new();
        for code in 0..24 {
            if let Some(data) = ev_read::<24>(&file, 0x40 + code) {
                let value = |i: usize| i32::from_ne_bytes(data[i..i + 4].try_into().unwrap());
                let span = i64::from(value(8)) - i64::from(value(4));
                if span > 0 { axes.insert(code.into(), (value(0), span)); }
            }
        }
        (!axes.is_empty()).then_some(Self { file, axes })
    }

    fn read(&mut self) -> io::Result<bool> {
        const SIZE: usize = 2 * size_of::<isize>() + 8;
        let mut buf = [0; SIZE * 64];
        let mut moved = false;
        for _ in 0..32 {
            let len = match self.file.read(&mut buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            };
            for ev in buf[..len].chunks_exact(SIZE) {
                let b = &ev[SIZE - 8..];
                let kind = u16::from_ne_bytes([b[0], b[1]]);
                let code = u16::from_ne_bytes([b[2], b[3]]);
                let value = i32::from_ne_bytes(b[4..].try_into().unwrap());
                if kind == 1 && value != 2 { moved = true; }
                if kind == 3 {
                    if let Some((last, span)) = self.axes.get_mut(&code) {
                        if changed(code, *last, value, *span) {
                            moved = true;
                            *last = value;
                        }
                    }
                }
            }
        }
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wine_full_paths() {
        let bytes = b"wine64\0Z:\\Games\\New Game\\a.EXE\0-a\0/game/B.exe\0a.exe\0";
        assert_eq!(command_paths(bytes).collect::<Vec<_>>(),["/games/new game/a.exe","/game/b.exe"]);
        assert!(same("/Games/A.exe",r#""z:\games\bin\..\a.EXE""#));
        assert!(!same("/other/a.exe",r"Z:\games\a.exe"));
        assert!(!same("/games/a.exe",r"C:\games\a.exe"));
        assert!(!same("/games/a.exe","a.exe"));
        assert!(!same("/games/A","/games/a"));
        assert!(command_paths(b"editor\0/game/B.exe\0").next().is_none());
        assert_eq!(command_paths(b"python3\0/bin/proton\0run\0/game/B.exe\0").next().as_deref(), Some("/game/b.exe"));
        assert_eq!(command_paths(b"Z:\\game\\B.exe\0").next().as_deref(), Some("/game/b.exe"));
    }

    #[test]
    fn dead_zone() {
        assert!(!changed(0,0,6000,65535));
        assert!(changed(1,-4000,2001,65535));
        assert!(!changed(2,0,40,255));
        assert!(changed(5,0,41,255));
        assert!(changed(16,0,-1,2));
    }

    #[test]
    fn idle_sources_and_jitter() {
        assert_eq!(last_input(400000,Some(310000),None,false,false),90000);
        assert_eq!(last_input(403000,Some(312995),Some(90000),false,false),90000);
        assert_eq!(last_input(403000,Some(313000),Some(90000),true,true),403000);
        assert_eq!(last_input(403000,None,Some(90000),false,false),403000);
        assert_eq!(last_input(403000,None,Some(90000),false,true),90000);
    }
}
