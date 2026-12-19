use super::Settings;
use gtk4::{gio, glib::{variant::ObjectPath, Variant}, prelude::*};
use std::{collections::HashMap, fs, io, os::unix::ffi::OsStringExt, path::{Component, Path, PathBuf}};

const SERVICE: &str = "org.freedesktop.UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
type Properties = HashMap<String, Variant>;
type Devices = HashMap<ObjectPath, HashMap<String, Properties>>;

fn unescape(s: &str) -> PathBuf {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n")
        .replace("\\134", "\\").into()
}

// Use the deepest enclosing mount, including the filesystem root of bind mounts.
fn source(info: &str, dir: &Path) -> Option<(PathBuf, PathBuf)> {
    info.lines().filter_map(|line| {
        let (left, right) = line.split_once(" - ")?;
        let mut fields = left.split_ascii_whitespace().skip(3);
        let root = unescape(fields.next()?);
        let point = unescape(fields.next()?);
        let relative = root.strip_prefix("/").ok()?.join(dir.strip_prefix(&point).ok()?);
        let device = unescape(right.split_ascii_whitespace().nth(1)?);
        Some((point.components().count(), device, relative))
    }).max_by_key(|v| v.0).map(|(_, device, relative)| (device, relative))
}

fn device_name(dir: &str, device: &Path) -> Option<String> {
    fs::read_dir(dir).ok()?.flatten().find(|entry|
        fs::canonicalize(entry.path()).is_ok_and(|p| p == device))?.file_name().into_string().ok()
}

fn label(s: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = s.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if let Some(n) = rest.strip_prefix(b"\\x").and_then(|r| r.get(..2))
            .and_then(|v| u8::from_str_radix(std::str::from_utf8(v).ok()?, 16).ok()) {
            bytes.push(n);
            rest = &rest[4..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(super) fn remember(settings: &mut Settings) -> Option<()> {
    let dir = fs::canonicalize(settings.shared_dir.as_ref()?).ok()?;
    let (device, relative) = source(&fs::read_to_string("/proc/self/mountinfo").ok()?, &dir)?;
    if !device.starts_with("/dev") { return None }
    let device = fs::canonicalize(device).ok()?;
    let uuid = device_name("/dev/disk/by-uuid", &device)?;
    settings.shared_label = device_name("/dev/disk/by-label", &device).map(|s| label(&s));
    settings.shared_uuid = Some(uuid);
    settings.shared_relative = Some(relative);
    Some(())
}

fn relocated(point: &Path, relative: &Path) -> io::Result<PathBuf> {
    if !point.is_absolute() || relative.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(io::Error::other("Disk yolu geçersiz."));
    }
    Ok(point.join(relative))
}

fn find_device(devices: Devices, uuid: &str) -> Option<(ObjectPath, Vec<PathBuf>)> {
    if uuid.is_empty() { return None }
    devices.into_iter().find_map(|(path, interfaces)| {
        let id = interfaces.get(BLOCK)?.get("IdUUID")?.str()?;
        if !uuid.eq_ignore_ascii_case(id) { return None }
        let points = interfaces.get(FILESYSTEM)?.get("MountPoints")?.get::<Vec<Vec<u8>>>()?;
        let points = points.into_iter().map(|mut p| {
            if p.last() == Some(&0) { p.pop(); }
            PathBuf::from(std::ffi::OsString::from_vec(p))
        }).collect();
        Some((path, points))
    })
}

fn mount_request(attempted: &mut bool) -> (gio::DBusCallFlags, Variant, i32) {
    let quiet = std::mem::replace(attempted, true);
    let flags = if quiet { gio::DBusCallFlags::NONE }
        else { gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION };
    let options = Properties::from([("auth.no_user_interaction".into(), quiet.to_variant())]);
    (flags, (options,).to_variant(), if quiet { 10000 } else { 120000 })
}

pub(super) fn resolve(uuid: &str, relative: &Path, attempted: &mut bool) -> io::Result<PathBuf> {
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).map_err(io::Error::other)?;
    let reply = bus.call_sync(Some(SERVICE), "/org/freedesktop/UDisks2",
        "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None, None,
        gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE).map_err(io::Error::other)?;
    let (device, points) = reply.get::<(Devices,)>().and_then(|(d,)| find_device(d, uuid))
        .ok_or_else(|| io::Error::other("Kayıt diski bulunamadı."))?;
    if !points.is_empty() {
        // An already mounted disk with a missing folder is a storage error.
        for point in &points {
            let path = relocated(point, relative)?;
            if path.join("games.json").is_file() { return Ok(path) }
        }
        return relocated(&points[0], relative);
    }
    let (flags, options, timeout) = mount_request(attempted);
    let response = bus.call_sync(Some(SERVICE), &device, FILESYSTEM, "Mount",
        Some(&options), None, flags, timeout,
        gio::Cancellable::NONE).map_err(io::Error::other)?;
    let (point,) = response.get::<(String,)>().ok_or_else(|| io::Error::other("Disk yolu alınamadı."))?;
    relocated(Path::new(&point), relative)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_mount_and_renamed_disk() {
        let info = "1 0 8:1 / / rw - ext4 /dev/root rw\n\
            2 1 8:2 / /media/u/Eski\\040Disk rw shared:4 - ntfs3 /dev/sda2 rw\n\
            3 2 8:3 /kayit /media/u/Eski\\040Disk/alt rw - ext4 /dev/sda3 rw";
        let (dev, rel) = source(info, Path::new("/media/u/Eski Disk/alt2/Oyun Saat")).unwrap();
        assert_eq!(dev, Path::new("/dev/sda2"));
        assert_eq!(relocated(Path::new("/mnt/Yeni"), &rel).unwrap(), Path::new("/mnt/Yeni/alt2/Oyun Saat"));
        assert_eq!(source(info, Path::new("/media/u/Eski Disk/alt/foo")).unwrap().1, Path::new("kayit/foo"));
        assert_eq!(label(r"Yeni\x20Disk"), "Yeni Disk");
        assert_eq!(relocated(Path::new("/mnt"), Path::new("")).unwrap(), Path::new("/mnt"));
        for p in ["../other", "/home", "a/../../b"] {
            assert!(relocated(Path::new("/mnt"), Path::new(p)).is_err());
        }
    }

    #[test]
    fn only_first_mount_can_prompt() {
        let mut attempted = false;
        for quiet in [false, true, true] {
            let (flags, args, _) = mount_request(&mut attempted);
            assert_eq!(flags.contains(gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION), !quiet);
            assert_eq!(args.type_().as_str(), "(a{sv})");
            let (opts,) = args.get::<(Properties,)>().unwrap();
            assert_eq!(opts["auth.no_user_interaction"].get::<bool>(), Some(quiet));
        }
    }

    #[test]
    fn udisks_managed_objects_and_mount_points() {
        let path = ObjectPath::try_from("/block/test").unwrap();
        let block = Properties::from([("IdUUID".into(), "ABC".to_variant())]);
        let fs = Properties::from([("MountPoints".into(), vec![b"/media/test\0".to_vec()].to_variant())]);
        let devices = Devices::from([(path, HashMap::from([(BLOCK.into(), block), (FILESYSTEM.into(), fs)]))]);
        let reply = (devices,).to_variant();
        assert_eq!(reply.type_().as_str(), "(a{oa{sa{sv}}})");
        let (d,) = reply.get::<(Devices,)>().unwrap();
        assert!(find_device(d.clone(), "xxx").is_none());
        assert_eq!(find_device(d, "abc").unwrap().1, [PathBuf::from("/media/test")]);
    }
}
