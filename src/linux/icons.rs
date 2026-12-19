// For Wine games read RT_ICON without running the executable. Only walk
// resources inside .rsrc, and bound both the directory and image reads.
use std::{fs::File, os::unix::fs::FileExt};

fn bytes<const N : usize>(f: &File, pos: u64) -> Option<[u8; N]> {
    let mut data = [0; N];
    f.read_exact_at(&mut data, pos).ok()?;
    Some(data)
}

fn word(f: &File, pos: u64) -> Option<u64> {
    Some(u16::from_le_bytes(bytes(f, pos)?) as u64)
}

fn dword(f: &File, pos: u64) -> Option<u64> {
    Some(u32::from_le_bytes(bytes(f, pos)?) as u64)
}

struct Resources<'a> {
    file: &'a File,
    start: u64,
    end: u64,
    rva: u64,
}

impl Resources<'_> {
    fn entries(&self, offset: u64) -> Option<Vec<(u32, u32)>> {
        let pos = self.start + offset;
        if pos + 16 > self.end { return None }
        let count = (word(self.file, pos + 12)? + word(self.file, pos + 14)?).min(512);
        if pos + 16 + 8 * count > self.end { return None }
        (0..count).map(|i| {
            let p = pos + 16 + 8 * i;
            Some((dword(self.file, p)? as u32, dword(self.file, p + 4)? as u32))
        }).collect()
    }

    fn png(&self) -> Option<Vec<u8>> {
        let (_, root) = self.entries(0)?.into_iter().find(|&(id, _)| id == 3)?;
        let dir = |offset: u32| self.entries((offset & 0x7fffffff).into());
        let mut best = None;
        let mut score = u32::MAX;
        for (_, offset) in dir(root)? {
            let Some((_, data)) = dir(offset)?.into_iter().next() else { continue };
            let pos = self.start + u64::from(data);
            if pos + 16 > self.end { continue }
            let Some(relative) = dword(self.file, pos)?.checked_sub(self.rva) else { continue };
            let len = dword(self.file, pos + 4)?;
            let image = self.start + relative;
            if !(24..=1048576).contains(&len) || image + len > self.end {
                continue
            }
            let header = bytes::<24>(self.file, image)?;
            if let Ok((w, h)) = crate::model::validate_png(&header) {
                if w != h || w > 512 { continue }
                let rank = w.abs_diff(48);
                if rank < score {
                    best = Some((image, len));
                    score = rank;
                    if rank == 0 { break }
                }
            }
        }
        let (pos, size) = best?;
        let mut data = vec![0u8;size as usize];
        self.file.read_exact_at(&mut data, pos).ok()?;
        Some(data)
    }
}

pub fn executable(path: &str) -> Option<Vec<u8>> {
    if !super::tracking::is_exe(path) { return None }
    let f = File::open(path).ok()?;
    if &bytes::<2>(&f, 0)? != b"MZ" { return None }
    let pe = dword(&f, 60)?;
    if &bytes::<4>(&f, pe)? != b"PE\0\0" { return None }
    let table = pe + 24 + word(&f, pe + 20)?;
    for i in 0..word(&f, pe + 6)?.min(96) {
        let pos = table + i * 40;
        if &bytes::<6>(&f, pos)? != b".rsrc\0" { continue }
        let start = dword(&f, pos + 20)?;
        let end = start + dword(&f, pos + 16)?;
        return Resources {
            file: &f, start, end, rva: dword(&f, pos + 12)?,
        }.png()
    }
    None
}
