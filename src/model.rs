use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_CUSTOM_ICON_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_CUSTOM_ICON_DIM: u32 = 8192;
pub const AFK_MS: u64 = 300_000;

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct Store {
    pub games: Vec<Game>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged: Vec<Merge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowRect>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowRect {
    pub fn clamp_to_work_area(mut self, (left, top, right, bottom): (i32, i32, i32, i32),
        (min_w, min_h): (i32, i32)) -> Self {
        self.w = self.w.max(min_w).min(right - left);
        self.h = self.h.max(min_h).min(bottom - top);
        self.x = self.x.clamp(left, right - self.w);
        self.y = self.y.clamp(top, bottom - self.h);
        self
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct Game {
    pub exe: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub played_ms: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub daily: BTreeMap<String, u64>,
    #[serde(default)]
    pub hltb: Option<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_icon: Option<String>,
    #[serde(skip)]
    pub running: bool,
    #[serde(skip)]
    pub session_ms: u64,
    #[serde(skip)]
    pub unverified_ms: u64,
}

impl Game {
    pub fn file_name(&self) -> &str {
        self.exe.rsplit(['\\', '/']).next().unwrap_or(&self.exe)
    }

    pub fn name(&self) -> &str {
        self.display_name.as_deref().unwrap_or_else(|| self.file_name())
    }

    pub fn observe(&mut self, running: bool, counted_ms: u64, unverified_ms: u64, today: LocalDay) -> bool {
        if running && !self.running {
            self.session_ms = 0;
        }
        if self.running && running && counted_ms > 0 {
            let counted_ms = counted_ms.min(u64::MAX - self.played_ms);
            self.played_ms += counted_ms;
            self.session_ms = self.session_ms.saturating_add(counted_ms);
            self.unverified_ms = self.unverified_ms.saturating_add(unverified_ms.min(counted_ms));
            let key = today.key();
            prune_daily(&mut self.daily, today);
            let ms = self.daily.entry(key).or_default();
            *ms = ms.saturating_add(counted_ms);
        }
        let closed = self.running && !running;
        self.running = running;
        closed
    }

    pub fn subtract_ms(&mut self, ms: u64) -> u64 {
        let removed = ms.min(self.played_ms);
        self.played_ms -= removed;
        self.session_ms = self.session_ms.saturating_sub(removed);
        self.unverified_ms = self.unverified_ms.saturating_sub(removed);
        let mut remaining = removed;
        while remaining > 0 {
            let Some(mut day) = self.daily.last_entry() else { break; };
            if *day.get() > remaining {
                *day.get_mut() -= remaining;
                break;
            }
            remaining -= day.remove();
        }
        removed
    }

    pub fn retract_unverified(&mut self) -> u64 {
        let ms = std::mem::take(&mut self.unverified_ms);
        self.subtract_ms(ms.min(AFK_MS))
    }
}

pub fn windows_path(s: &str) -> bool {
    s.starts_with(r"\\") || matches!(s.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

fn normalized(path: &str) -> String {
    let path = path.trim_start_matches(r"\\?\").replace('\\', "/").to_lowercase();
    if !path.contains("//") { return path }
    let mut slash = false;
    path.chars().filter(|&c| {
        let repeated = slash && c == '/';
        slash = c == '/';
        !repeated
    }).collect()
}

pub fn same_path(a: &str, b: &str) -> bool {
    a == b || (windows_path(a) && windows_path(b) && normalized(a) == normalized(b))
}

/// Only a drive-qualified path can match a different mount point.
pub fn mapped_path(a: &str, b: &str) -> bool {
    let (win, unix) = if windows_path(a) { (a, b) } else { (b, a) };
    if !unix.starts_with('/') || !windows_path(win) { return false }
    let win = normalized(win);
    let Some(suffix) = win.get(2..).filter(|_| win.as_bytes().get(1) == Some(&b':')) else { return false };
    suffix.split('/').filter(|s| !s.is_empty()).count() >= 2 && normalized(unix).ends_with(suffix)
}

impl Game {
    pub fn locations(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.exe.as_str()).chain(self.paths.iter().map(String::as_str))
    }

    pub fn add_path(&mut self, path: &str) {
        if !self.locations().any(|p| same_path(p, path)) {
            self.paths.push(path.into());
        }
    }

    fn matches(&self, other: &Game, compare: fn(&str, &str) -> bool) -> bool {
        self.locations().any(|p| other.locations().any(|q| compare(p, q)))
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Merge {
    from_paths: Vec<String>,
    into_exe: String,
}

impl Store {
    pub fn merge_question(&self, from: usize, into: usize) -> Result<String, &'static str> {
        let (Some(a), Some(b)) = (self.games.get(from), self.games.get(into)) else {
            return Err("Listeden iki farklı oyun seç.");
        };
        if from == into { return Err("Listeden iki farklı oyun seç.") }
        if a.running || b.running { return Err("Birleştirmeden önce iki oyunu da kapat.") }
        if matches!((&a.hltb, &b.hltb), (Some(l), Some(r)) if l.record_id != r.record_id) {
            return Err("HLTB kayıtları farklı. Önce birinin HLTB bağlantısını kes.");
        }
        Ok(format!("{} ile {} birleşsin mi? Süreler toplanacak ({} + {}).",
            a.name(), b.name(), format_ms(a.played_ms), format_ms(b.played_ms)))
    }

    pub fn merge_into(&mut self, from: usize, into: usize) -> Result<usize, &'static str> {
        self.merge_question(from, into)?;
        self.merged.push(Merge {
            from_paths: self.games[from].locations().map(str::to_owned).collect(),
            into_exe: self.games[into].exe.clone(),
        });
        Ok(self.combine(from, into))
    }

    fn combine(&mut self, from: usize, into: usize) -> usize {
        let source = self.games.remove(from);
        let index = into - usize::from(from < into);
        let target = &mut self.games[index];
        let total = target.played_ms.saturating_add(source.played_ms);
        target.hltb = first_link(&source, target, total, &mut Summary::default());
        target.played_ms = total;
        for path in source.locations() { target.add_path(path) }
        if target.display_name.as_deref().is_none_or(|s| s.trim().is_empty()) {
            target.display_name = source.display_name;
        }
        if target.custom_icon.is_none() { target.custom_icon = source.custom_icon }
        for (day, ms) in source.daily {
            let value = target.daily.entry(day).or_default();
            *value = value.saturating_add(ms);
        }
        index
    }

    // Replay the same redirects on all three snapshots BEFORE computing deltas.
    // A row already containing both paths is a no-op, including on crash recovery.
    fn redirected(&self, redirects: &[Merge]) -> Store {
        let mut out = self.clone();
        for rule in redirects {
            let owns = |g: &Game, path: &str| g.locations().any(|p| same_path(p, path));
            let mut target = out.games.iter().position(|g| owns(g, &rule.into_exe));
            let target_missing = target.is_none();
            for path in &rule.from_paths {
                let Some(i) = out.games.iter().position(|g| owns(g, path)) else { continue };
                target = Some(match target {
                    Some(j) if j != i => out.combine(i, j),
                    _ => i,
                });
            }
            if let Some(i) = target {
                let game = &mut out.games[i];
                if target_missing {
                    // The target may have been added and merged while offline.
                    let old = std::mem::replace(&mut game.exe, rule.into_exe.clone());
                    game.add_path(&old);
                }
                for path in &rule.from_paths { game.add_path(path) }
            }
        }
        out
    }

    pub fn merge_choices(&self, from: usize) -> Vec<(usize, String)> {
        self.games.iter().enumerate().filter(|(i, _)| *i != from)
            .map(|(i, g)| (i, format!("{}  —  {}  ·  {}", g.name(), format_ms(g.played_ms), g.exe))).collect()
    }

    // A filename alone is only a suggestion in the interactive file picker.
    pub fn path_candidate(&self, path: &str) -> Option<usize> {
        let name = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
        self.games.iter().position(|g| g.locations().any(|p| mapped_path(p, path)))
            .or_else(|| self.games.iter().position(|g| g.locations().any(|p| name(p) == name(path))))
    }

    pub fn find_game(&self, game: &Game) -> Option<usize> {
        self.games.iter().position(|g| g.matches(game, same_path))
            .or_else(|| self.games.iter().position(|g| g.matches(game, mapped_path)))
    }
}

fn delta(disk: u64, memory: u64, base: u64) -> u64 {
    if memory >= base { disk.saturating_add(memory - base) }
    else { disk.saturating_sub(base - memory) }
}

#[derive(Default)]
pub struct Summary {
    pub matched: usize,
    pub added: usize,
    pub conflicts: Vec<String>,
}

fn first_link(local: &Game, disk: &Game, total: u64, summary: &mut Summary) -> Option<Link> {
    let (mut link, mut target) = match (&local.hltb, &disk.hltb) {
        (None, None) => return None,
        (Some(l), None) => (l.clone(), l.target(local.played_ms)),
        (_, Some(d)) => (d.clone(), d.target(disk.played_ms)),
    };
    if let (Some(l), Some(d)) = (&local.hltb, &disk.hltb) {
        if l.record_id != d.record_id {
            summary.conflicts.push(disk.name().into());
        } else {
            // HLTB holds the larger confirmation; each side's unsent change
            // (target − its own confirmation, may be negative) is added once.
            let unsent = |k: &Link, ms: u64| k.target(ms) as i128 - k.confirmed_seconds as i128;
            link.confirmed_seconds = d.confirmed_seconds.max(l.confirmed_seconds);
            target = (link.confirmed_seconds as i128 + unsent(l, local.played_ms)
                + unsent(d, disk.played_ms)).clamp(0, u64::MAX as i128) as u64;
            link.pending_seconds = None;
            if link.cover_image.is_none() { link.cover_image = l.cover_image.clone() }
        }
    }
    // Combining historical play must not schedule a second upload of it.
    link.local_at_link_ms = total;
    link.base_seconds = target;
    Some(link)
}

fn merge_game(base: Option<&Game>, local: &Game, disk: &Game, summary: &mut Summary) -> Game {
    let mut out = disk.clone();
    for p in local.locations() { out.add_path(p) }
    out.running = local.running;
    out.session_ms = local.session_ms;
    out.unverified_ms = local.unverified_ms;
    out.played_ms = delta(disk.played_ms, local.played_ms, base.map_or(0, |g| g.played_ms));
    let removed = base.into_iter().flat_map(|g| g.daily.keys()).filter(|day| !local.daily.contains_key(*day));
    for day in local.daily.keys().chain(removed) {
        let value = |g: &Game| g.daily.get(day).copied().unwrap_or(0);
        let ms = delta(value(disk), value(local), base.map_or(0, value));
        if ms == 0 { out.daily.remove(day); } else { out.daily.insert(day.clone(), ms); }
    }
    if let Some(b) = base {
        if local.display_name != b.display_name { out.display_name = local.display_name.clone() }
        if local.custom_icon != b.custom_icon { out.custom_icon = local.custom_icon.clone() }
        if local.hltb != b.hltb {
            out.hltb = local.hltb.clone();
            if let (Some(l), Some(d)) = (&mut out.hltb, &disk.hltb) {
                if disk.hltb != b.hltb && (d.record_id != l.record_id || d.confirmed_seconds > l.confirmed_seconds) {
                    out.hltb = Some(d.clone());
                }
            }
        }
    } else {
        if out.display_name.is_none() { out.display_name = local.display_name.clone() }
        if local.custom_icon.is_some() { out.custom_icon = local.custom_icon.clone() }
        out.hltb = first_link(local, disk, out.played_ms, summary);
    }
    out
}

/// A missing baseline means independent histories. Subsequent saves only
/// apply signed changes since base, including for obsolete game rows.
pub fn merge(base: Option<&Store>, memory: &Store, disk: &Store) -> (Store, Summary) {
    let mut summary = Summary::default();
    let mut merged = disk.merged.clone();
    for rule in memory.merged.iter().chain(base.into_iter().flat_map(|b| &b.merged)) {
        if !merged.contains(rule) { merged.push(rule.clone()) }
    }
    let (local_copy, disk_copy, base_copy);
    let (memory, disk, base) = if merged.is_empty() {
        (memory, disk, base)
    } else {
        local_copy = memory.redirected(&merged);
        disk_copy = disk.redirected(&merged);
        base_copy = base.map(|b| b.redirected(&merged));
        (&local_copy, &disk_copy, base_copy.as_ref())
    };
    let mut result = Store { games: vec![], merged, window: memory.window };
    let mut used = vec![false; disk.games.len()];
    for local in &memory.games {
        let previous = base.and_then(|s| s.find_game(local).map(|i| &s.games[i]));
        if let Some(i) = disk.find_game(local).filter(|&i| !used[i]) {
            used[i] = true;
            summary.matched += 1;
            result.games.push(merge_game(previous, local, &disk.games[i], &mut summary));
        } else {
            summary.added += 1;
            result.games.push(local.clone());
        }
    }
    result.games.extend(disk.games.iter().enumerate().filter(|(i, _)| !used[*i]).map(|(_, g)| g.clone()));
    (result, summary)
}

#[derive(Default)]
pub struct InputActivity {
    last_input: Option<u64>,
    pub afk: bool,
}

pub struct InputSample {
    pub new_input: bool,
    pub entered_afk: bool,
    pub counted_ms: u64,
    pub unverified_ms: u64,
}

impl InputActivity {
    pub fn sample(&mut self, now: u64, last_input: u64, elapsed: u64) -> InputSample {
        let new_input = self.last_input.is_none_or(|previous| last_input > previous);
        self.last_input = Some(last_input);
        let idle = now.saturating_sub(last_input);
        let afk = idle >= AFK_MS;
        let counted_ms = if afk { 0 } else if self.afk { elapsed.min(idle) } else { elapsed };
        let entered_afk = afk && !self.afk;
        self.afk = afk;
        InputSample { new_input, entered_afk, counted_ms, unverified_ms: counted_ms.min(idle) }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Link {
    pub record_id: u64,
    pub user_id: u64,
    pub game_id: u64,
    pub base_seconds: u64,
    pub local_at_link_ms: u64,
    pub confirmed_seconds: u64,
    #[serde(default)]
    pub pending_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_image: Option<String>,
}

impl Link {
    pub fn target(&self, played_ms: u64) -> u64 {
        if played_ms >= self.local_at_link_ms {
            self.base_seconds.saturating_add((played_ms - self.local_at_link_ms) / 1000)
        } else {
            self.base_seconds.saturating_sub((self.local_at_link_ms - played_ms) / 1000)
        }
    }

    pub fn needs_sync(&self, played_ms: u64) -> bool {
        self.pending_seconds.is_some() || self.target(played_ms) != self.confirmed_seconds
    }

    pub fn queue_sync(&mut self, played_ms: u64) -> Option<u64> {
        let target = self.target(played_ms);
        if self.pending_seconds.is_none() && target != self.confirmed_seconds {
            self.pending_seconds = Some(target);
        }
        self.pending_seconds
    }

    pub fn confirm_sync(&mut self, seconds: u64) {
        self.confirmed_seconds = seconds;
        self.pending_seconds = None;
    }

    /// Take `live` (the HLTB profile value) as the confirmed total but keep the
    /// local change not sent yet (played time or a correction), so it is sent next.
    pub fn rebase(&mut self, live: u64, played_ms: u64) {
        // A pending value the server already shows counts as sent.
        let sent = if self.pending_seconds == Some(live) { live } else { self.confirmed_seconds };
        let unsent = i128::from(self.target(played_ms)) - i128::from(sent);
        self.base_seconds = (i128::from(live) + unsent).clamp(0, i128::from(u64::MAX)) as u64;
        self.local_at_link_ms = played_ms;
        self.confirm_sync(live);
    }
}

/// Gregorian calendar day relative to March 1 of year zero. Starting in
/// March puts the leap day at the end of each four-year cycle.
#[derive(Clone, Copy)]
pub struct LocalDay(i32);

impl LocalDay {
    pub fn from_ymd(year: i32, month: i32, day: i32) -> Self {
        let year = year - i32::from(month <= 2);
        let month = (month + 9) % 12;
        Self(365 * year + year.div_euclid(4) - year.div_euclid(100)
            + year.div_euclid(400) + (153 * month + 2) / 5 + day - 1)
    }

    pub(crate) fn since_epoch(days: i32) -> Self {
        Self(Self::from_ymd(1970, 1, 1).0 + days)
    }

    pub(crate) fn key(self) -> String {
        let era = self.0.div_euclid(146097);
        let day = self.0.rem_euclid(146097);
        let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
        let ordinal = day - (365 * year + year / 4 - year / 100);
        let march_month = (5 * ordinal + 2) / 153;
        let day = ordinal - (153 * march_month + 2) / 5 + 1;
        let month = (march_month + 2) % 12 + 1;
        let year = 400 * era + year + i32::from(month <= 2);
        format!("{year:04}-{month:02}-{day:02}")
    }

    /// Short Turkish date such as `Pzt 14 Ara`.
    pub fn short_label(self) -> String {
        let key = self.key();
        let month: usize = key[5..7].parse().unwrap_or(1);
        let day: u32 = key[8..10].parse().unwrap_or(1);
        let months = ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"];
        format!("{} {day} {}", self.weekday(), months[month.clamp(1, 12) - 1])
    }

    pub fn weekday(self) -> &'static str {
        // March 1 of year zero was a Wednesday.
        ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"][(self.0 + 2).rem_euclid(7) as usize]
    }
}

fn prune_daily(daily: &mut BTreeMap<String, u64>, today: LocalDay) {
    let cutoff = LocalDay(today.0 - 400).key();
    while daily.first_key_value().is_some_and(|(key, _)| key < &cutoff) {
        daily.pop_first();
    }
}

pub fn last_7_days(today: LocalDay) -> [LocalDay; 7] {
    std::array::from_fn(|i| LocalDay(today.0 - 6 + i as i32))
}

pub fn weekly_totals(games: &[Game], days: &[LocalDay; 7]) -> [u64; 7] {
    days.map(|day| {
        let key = day.key();
        games.iter().filter_map(|g| g.daily.get(&key)).copied().fold(0, u64::saturating_add)
    })
}

pub fn format_hours_minutes(ms: u64) -> String {
    format!("{} sa {} dk", ms / 3_600_000, ms / 60_000 % 60)
}

/// Format total seconds as `HH:MM:SS` (hours expand beyond 2 digits when >= 100).
pub fn format_hms(total_seconds: u64) -> String {
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let seconds = total_seconds % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// Format milliseconds as `HH:MM:SS`.
pub fn format_ms(played_ms: u64) -> String {
    format_hms(played_ms / 1000)
}

/// Validate that `bytes` starts with a valid PNG signature and sane IHDR dimensions within 5 MB.
pub fn validate_png(bytes: &[u8]) -> Result<(u32, u32), &'static str> {
    if bytes.is_empty() {
        return Err("Geçerli bir PNG dosyası seç.");
    }
    if bytes.len() > MAX_CUSTOM_ICON_BYTES {
        return Err("PNG dosyası 5 MB sınırını aşıyor.");
    }
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return Err("Geçerli bir PNG dosyası seç.");
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 || width > MAX_CUSTOM_ICON_DIM || height > MAX_CUSTOM_ICON_DIM {
        return Err("PNG boyutları geçersiz.");
    }
    Ok((width, height))
}

/// Check that a stored custom icon filename is a safe relative `.png` basename.
pub fn is_safe_icon_filename(name: &str) -> bool {
    let len = name.len();
    if len < 5 || len > 128 {
        return false;
    }
    if !name.as_bytes()[len - 4..].eq_ignore_ascii_case(b".png") {
        return false;
    }
    if name.contains("..") || name.contains('/') || name.contains('\\') || name.contains(':') {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Generate a unique filename for a copied custom icon under `icons/`.
pub fn unique_icon_filename(index: usize, timestamp_ms: u128, bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("icon-{index}-{timestamp_ms}-{hash:016x}.png")
}

/// Return the 7-segment bitmask for ASCII digits `'0'..='9'` (bits 0..=6 = a..=g).
pub fn seven_segment_mask(digit: u8) -> u8 {
    match digit {
        b'0' => 0x3F,
        b'1' => 0x06,
        b'2' => 0x5B,
        b'3' => 0x4F,
        b'4' => 0x66,
        b'5' => 0x6D,
        b'6' => 0x7D,
        b'7' => 0x07,
        b'8' => 0x7F,
        b'9' => 0x6F,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(33);
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        out.extend_from_slice(&13_u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

    #[test]
    fn window_is_optional_and_maximized_defaults_to_false() {
        let legacy: Store = serde_json::from_str(r#"{"games":[]}"#).unwrap();
        assert_eq!(legacy.window, None);
        assert_eq!(serde_json::to_string(&legacy).unwrap(), r#"{"games":[]}"#);
        let saved: Store = serde_json::from_str(
            r#"{"games":[],"window":{"x":-42,"y":20,"w":800,"h":640}}"#).unwrap();
        assert!(!saved.window.unwrap().maximized);
        let loaded: Store = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(loaded.window, saved.window);
    }

    #[test]
    fn window_fits_negative_monitor_and_preserves_maximized() {
        let rect = WindowRect { x: 1500, y: -80, w: 800, h: 1200, maximized: true };
        let area = (-1920, 40, 0, 1080);
        let fit = rect.clamp_to_work_area(area, (400, 400));
        assert_eq!(fit, WindowRect { x: -800, y: 40, h: 1040, ..rect });
        assert_eq!(fit.clamp_to_work_area(area, (400, 400)), fit);
    }

    #[test]
    fn window_enforces_minimum_unless_work_area_is_smaller() {
        let rect = WindowRect { x: -500, y: 5000, w: 1, h: -1, maximized: false };
        let fit = rect.clamp_to_work_area((40, 0, 340, 900), (400, 400));
        assert_eq!(fit, WindowRect { x: 40, y: 500, w: 300, h: 400, ..rect });
    }

    #[test]
    fn counts_only_intervals_with_a_running_game_at_both_samples() {
        let mut game = Game {
            paths: vec![],
            exe: "C:\\GOG\\game.exe".into(),
            display_name: None,
            played_ms: 0,
            daily: BTreeMap::new(),
            hltb: None,
            custom_icon: None,
            running: false,
            session_ms: 0,
            unverified_ms: 0,
        };
        assert_eq!(game.name(), "game.exe");
        game.display_name = Some("Kayıt adı".into());
        assert_eq!(game.name(), "Kayıt adı");
        assert_eq!(game.file_name(), "game.exe");
        let today = LocalDay::from_ymd(2024, 3, 1);
        assert!(!game.observe(true, 3000, 3000, today));
        assert!(!game.observe(true, 3000, 3000, today));
        assert!(!game.observe(true, 0, 0, today));
        assert!(game.observe(false, 3000, 3000, today));
        assert!(!game.observe(false, 3000, 3000, today));
        assert_eq!(game.played_ms, 3000);
        assert_eq!(game.daily, BTreeMap::from([(today.key(), 3000)]));
    }

    #[test]
    fn recovered_store_keeps_time_without_marking_game_running() {
        let store: Store =
            serde_json::from_str(r#"{"games":[{"exe":"game.exe","played_ms":12000}]}"#).unwrap();
        assert_eq!(store.games[0].played_ms, 12000);
        assert!(!store.games[0].running);
        assert_eq!(store.games[0].session_ms, 0);
        assert_eq!(store.games[0].unverified_ms, 0);
        assert!(store.games[0].custom_icon.is_none());
    }

    #[test]
    fn backward_compat_deserializes_old_v022_store_and_skips_none_fields() {
        let legacy = r#"{"games":[{"exe":"C:\\Games\\Hollow\\hollow.exe","display_name":"Hollow","played_ms":3661000,"hltb":{"record_id":17,"user_id":3,"game_id":22,"base_seconds":100,"local_at_link_ms":1000,"confirmed_seconds":100}}]}"#;
        let store: Store = serde_json::from_str(legacy).unwrap();
        let game = &store.games[0];
        assert_eq!(game.name(), "Hollow");
        assert!(game.custom_icon.is_none());
        let link = game.hltb.as_ref().unwrap();
        assert_eq!(link.game_id, 22);
        assert!(link.pending_seconds.is_none());
        assert!(link.cover_image.is_none());

        let serialized = serde_json::to_string(&store).unwrap();
        assert!(!serialized.contains("custom_icon"));
        assert!(!serialized.contains("cover_image"));
    }

    #[test]
    fn old_totals_survive_and_new_samples_use_the_local_day() {
        let mut store: Store = serde_json::from_str(r#"{"games":[{"exe":"a","played_ms":9000},{"exe":"b","played_ms":0}]}"#).unwrap();
        assert!(!serde_json::to_string(&store).unwrap().contains("daily"));
        let today = LocalDay::from_ymd(2024, 1, 1);
        let days = last_7_days(today);
        for game in &mut store.games {
            game.observe(true, 1000, 0, days[5]);
            game.observe(true, 2000, 0, days[5]);
            game.observe(true, 3000, 0, today);
        }
        let saved = serde_json::to_vec(&store).unwrap();
        let loaded: Store = serde_json::from_slice(&saved).unwrap();
        assert_eq!(loaded.games[0].played_ms, 14000);
        assert_eq!(weekly_totals(&loaded.games, &days), [0, 0, 0, 0, 0, 4000, 6000]);
    }

    #[test]
    fn session_survives_close_and_resets_when_reopened() {
        let mut game: Game = serde_json::from_str(r#"{"exe":"game.exe","played_ms":5000}"#).unwrap();
        let today = LocalDay::from_ymd(2024, 3, 1);
        game.observe(true, 3000, 3000, today);
        game.observe(true, 3000, 3000, today);
        game.observe(true, 0, 0, today);
        game.observe(false, 3000, 3000, today);
        assert_eq!(game.session_ms, 3000);
        assert_eq!(game.played_ms, 8000);
        let restored: Game = serde_json::from_slice(&serde_json::to_vec(&game).unwrap()).unwrap();
        assert_eq!(restored.session_ms, 0);
        assert_eq!(restored.unverified_ms, 0);
        game.observe(true, 3000, 0, today);
        assert_eq!(game.session_ms, 0);
        game.observe(true, 2000, 0, today);
        assert_eq!(game.session_ms, 2000);
        assert_eq!(game.played_ms, 10_000);
    }

    #[test]
    fn subtracts_from_newest_days_and_clamps_to_the_total() {
        let mut game: Game = serde_json::from_str(r#"{"exe":"game.exe","played_ms":20000}"#).unwrap();
        let today = LocalDay::from_ymd(2024, 3, 1);
        let yesterday = LocalDay::from_ymd(2024, 2, 29);
        game.observe(true, 0, 0, yesterday);
        game.observe(true, 3000, 0, yesterday);
        game.observe(true, 2000, 1000, today);
        assert_eq!(game.subtract_ms(3500), 3500);
        assert_eq!(game.played_ms, 21_500);
        assert_eq!(game.session_ms, 1500);
        assert_eq!(game.unverified_ms, 0);
        assert_eq!(game.daily, BTreeMap::from([(yesterday.key(), 1500)]));
        assert_eq!(game.subtract_ms(u64::MAX), 21_500);
        assert_eq!((game.played_ms, game.session_ms), (0, 0));
        assert!(game.daily.is_empty());
    }

    #[test]
    fn afk_rolls_back_idle_time_across_midnight_and_resumes_on_input() {
        let mut game: Game = serde_json::from_str(r#"{"exe":"game.exe","played_ms":1000}"#).unwrap();
        let today = LocalDay::from_ymd(2024, 3, 1);
        let yesterday = LocalDay::from_ymd(2024, 2, 29);
        let mut activity = InputActivity::default();
        game.observe(true, 0, 0, yesterday);
        let input = activity.sample(3000, 2500, 3000);
        assert!(input.new_input);
        game.observe(true, input.counted_ms, input.unverified_ms, yesterday);
        let input = activity.sample(6000, 2500, 3000);
        game.observe(true, input.counted_ms, input.unverified_ms, today);
        assert_eq!(game.unverified_ms, 3500);

        let boundary = 2500 + AFK_MS;
        assert!(!activity.sample(boundary - 1, 2500, 0).entered_afk);
        let input = activity.sample(boundary, 2500, 3000);
        assert!(input.entered_afk);
        assert_eq!(input.counted_ms, 0);
        assert_eq!(game.retract_unverified(), 3500);
        assert_eq!((game.played_ms, game.session_ms), (3500, 2500));
        assert_eq!(game.daily, BTreeMap::from([(yesterday.key(), 2500)]));
        assert_eq!(game.retract_unverified(), 0);
        let input = activity.sample(boundary + 3000, 2500, 3000);
        assert_eq!(input.counted_ms, 0);
        assert!(!input.entered_afk);

        let input = activity.sample(boundary + 6000, boundary + 5000, 3000);
        assert!(input.new_input);
        assert!(!activity.afk);
        game.observe(true, input.counted_ms, input.unverified_ms, today);
        assert_eq!(game.played_ms, 4500);
        assert_eq!(game.daily[&today.key()], 1000);
    }

    #[test]
    fn afk_retraction_is_capped_at_five_minutes() {
        let mut game: Game = serde_json::from_str(r#"{"exe":"game.exe","played_ms":1000}"#).unwrap();
        let today = LocalDay::from_ymd(2024, 3, 1);
        game.observe(true, 0, 0, today);
        game.observe(true, AFK_MS + 1000, AFK_MS + 1000, today);
        assert_eq!(game.retract_unverified(), AFK_MS);
        assert_eq!((game.played_ms, game.session_ms, game.unverified_ms), (2000, 1000, 0));
        assert_eq!(game.daily[&today.key()], 1000);
    }

    #[test]
    fn week_crosses_calendar_boundaries() {
        let week = last_7_days(LocalDay::from_ymd(2024, 1, 1));
        assert_eq!(week.map(LocalDay::key), ["2023-12-26","2023-12-27","2023-12-28","2023-12-29","2023-12-30","2023-12-31","2024-01-01"]);
        assert_eq!(week.map(LocalDay::weekday), ["Sal","Çar","Per","Cum","Cmt","Paz","Pzt"]);
        assert_eq!(week[0].short_label(), "Sal 26 Ara");
        assert_eq!(LocalDay::from_ymd(2024, 2, 29).short_label(), "Per 29 Şub");
        for (year, last_feb) in [(1900, "1900-02-28"), (2000, "2000-02-29"), (2024, "2024-02-29")] {
            assert_eq!(last_7_days(LocalDay::from_ymd(year, 3, 1))[5].key(), last_feb);
        }
    }

    #[test]
    fn prunes_only_dates_older_than_400_days() {
        let today = LocalDay::from_ymd(2025, 1, 1);
        let boundary = LocalDay(today.0 - 400).key();
        let mut daily = BTreeMap::from([(LocalDay(today.0 - 401).key(), 1), (boundary.clone(), 2)]);
        prune_daily(&mut daily, today);
        assert_eq!(daily, BTreeMap::from([(boundary, 2)]));
    }

    #[test]
    fn formats_total_hours_and_whole_minutes() {
        assert_eq!(format_hours_minutes(59_999), "0 sa 0 dk");
        assert_eq!(format_hours_minutes(128 * 3_600_000 + 42 * 60_000), "128 sa 42 dk");
    }

    #[test]
    fn validates_png_magic_dimensions_and_size() {
        assert_eq!(validate_png(&minimal_png(64, 64)), Ok((64, 64)));
        assert!(validate_png(b"").is_err());
        assert!(validate_png(b"not a png file at all 12345").is_err());
        assert!(validate_png(b"\x89PNG\r\n\x1a\n").is_err());
        assert!(validate_png(&minimal_png(0, 64)).is_err());
        assert!(validate_png(&minimal_png(MAX_CUSTOM_ICON_DIM + 1, 64)).is_err());

        let mut oversized = minimal_png(64, 64);
        oversized.resize(MAX_CUSTOM_ICON_BYTES + 1, 0);
        assert!(validate_png(&oversized).is_err());
    }

    #[test]
    fn validates_safe_icon_filenames() {
        let generated = unique_icon_filename(2, 1700000000123, b"png-bytes");
        assert!(is_safe_icon_filename(&generated));
        assert!(is_safe_icon_filename("my_icon-1.PNG"));
        assert!(!is_safe_icon_filename(""));
        assert!(!is_safe_icon_filename("../evil.png"));
        assert!(!is_safe_icon_filename("sub/icon.png"));
        assert!(!is_safe_icon_filename(r"sub\icon.png"));
        assert!(!is_safe_icon_filename("C:icon.png"));
        assert!(!is_safe_icon_filename("icon.jpg"));
    }

    #[test]
    fn formats_hms_and_ms_and_seven_segment_masks() {
        assert_eq!(format_hms(0), "00:00:00");
        assert_eq!(format_hms(59), "00:00:59");
        assert_eq!(format_hms(3723), "01:02:03");
        assert_eq!(format_hms(125 * 3600 + 4 * 60 + 9), "125:04:09");
        assert_eq!(format_ms(3_723_999), "01:02:03");
        assert_eq!(seven_segment_mask(b'0'), 0x3F);
        assert_eq!(seven_segment_mask(b'1'), 0x06);
        assert_eq!(seven_segment_mask(b'8'), 0x7F);
        assert_eq!(seven_segment_mask(b':'), 0);
    }

    fn sample(exe: &str, ms: u64) -> Store {
        Store { games: vec![Game { exe: exe.into(), played_ms: ms,
            daily: BTreeMap::from([("2026-12-18".into(), ms)]), ..Default::default() }], ..Default::default() }
    }

    #[test]
    fn mapped_drive_requires_complete_suffix_and_two_components() {
        let p = r"D:\Oyunlar\X\x.exe";
        assert!(mapped_path(p, "/media/u/Disk/oyunlar/x/X.EXE"));
        assert!(mapped_path("/mnt/x/a.exe", "D:/X/a.exe"));
        assert!(!mapped_path(p, "/mnt/other/X/x.exe"));
        assert!(!mapped_path(p, "/mnt/fooOyunlar/X/x.exe"));
        assert!(!mapped_path("C:/a.exe", "/mnt/a.exe"));
        assert!(!mapped_path("C:/x/a.exe", "D:/x/a.exe"));
        assert!(!same_path("/x/A", "/x/a"));
        assert!(same_path("D:/oyunlar/x/x.exe", p));
        let mut s = sample(p, 100);
        s.games.push(Game { exe: "C:/other/x.exe".into(), ..Default::default() });
        assert_eq!(s.path_candidate("/mnt/other/x.exe"), Some(1));
        assert_eq!(s.path_candidate("/elsewhere/x.exe"), Some(0));
        assert_eq!(s.find_game(&sample("/elsewhere/x.exe", 0).games[0]), None);
    }

    #[test]
    fn legacy_040_reader_ignores_extra_paths_and_shared_fields() {
        #[derive(Deserialize)]
        struct OldStore { games: Vec<OldGame>, window: Option<WindowRect> }
        #[derive(Deserialize)]
        struct OldGame {
            exe: String, display_name: Option<String>, played_ms: u64,
            #[serde(default)] daily: BTreeMap<String, u64>,
            hltb: Option<Link>, custom_icon: Option<String>,
        }
        let mut s = sample("D:/game/x.exe", 123);
        assert!(!serde_json::to_string(&s).unwrap().contains("paths"));
        s.games[0].add_path("/mnt/game/x.exe");
        let mut json = serde_json::to_value(&s).unwrap();
        json["shared_id"] = serde_json::json!("id");
        json["receipts"] = serde_json::json!({"pc": "nonce"});
        let old: OldStore = serde_json::from_value(json).unwrap();
        let g = &old.games[0];
        assert!(old.window.is_none() && g.display_name.is_none() && g.hltb.is_none() && g.custom_icon.is_none());
        assert_eq!(g.exe, "D:/game/x.exe");
        assert_eq!(g.played_ms, 123);
        assert_eq!(g.daily, s.games[0].daily);
    }

    fn link(record_id: u64, confirmed: u64, target: u64, ms: u64) -> Link {
        Link { record_id, user_id: 1, game_id: 10, base_seconds: target, local_at_link_ms: ms,
            confirmed_seconds: confirmed, pending_seconds: None, cover_image: None }
    }

    #[test]
    fn manual_merge_preserves_target_and_adds_unsent_seconds_and_days() {
        let mut s = sample("D:/game/a.exe", 5000);
        let a = &mut s.games[0];
        a.add_path("D:/game/another.exe");
        a.display_name = Some("Kaynak".into());
        a.custom_icon = Some("a.png".into());
        a.hltb = Some(link(5, 120, 115, 5000));
        let mut b = sample("/native/B", 7000).games.remove(0);
        b.hltb = Some(link(5, 90, 110, 7000));
        b.display_name = Some("Hedef".into());
        b.daily.insert("2026-12-19".into(), 100);
        s.games.push(b);
        assert!(s.merge_question(0, 1).unwrap().contains("00:00:05 + 00:00:07"));
        assert_eq!(s.merge_into(0, 1), Ok(0));
        let g = &s.games[0];
        assert_eq!(g.played_ms, 12000);
        assert_eq!(g.daily["2026-12-18"], 12000);
        assert_eq!(g.daily["2026-12-19"], 100);
        assert_eq!(g.name(), "Hedef");
        assert_eq!(g.custom_icon.as_deref(), Some("a.png"));
        assert_eq!(g.paths, ["D:/game/a.exe", "D:/game/another.exe"]);
        let l = g.hltb.as_ref().unwrap();
        assert_eq!((l.confirmed_seconds, l.target(12000)), (120, 135));
    }

    #[test]
    fn invalid_manual_merge_is_atomic_and_single_link_keeps_its_target() {
        let mut s = sample("a", 3000);
        s.games.push(sample("b", 5000).games.remove(0));
        s.games[1].display_name = Some("Diğer".into());
        s.games[1].hltb = Some(link(5, 10, 11, 5000));
        s.games[0].hltb = Some(link(7, 10, 12, 3000));
        let old = s.clone();
        assert!(s.merge_into(1, 0).unwrap_err().contains("HLTB"));
        assert!(s == old);
        s.games[0].hltb = None;
        s.games[0].running = true;
        assert!(s.merge_into(1, 0).is_err());
        s.games[0].running = false;
        assert!(s.merge_into(1, 1).is_err());
        s.merge_into(1, 0).unwrap();
        assert_eq!(s.games[0].name(), "Diğer");
        assert_eq!(s.games[0].hltb.as_ref().unwrap().target(8000), 11);
    }

    #[test]
    fn chained_merges_replay_on_old_baseline_and_handle_signed_changes() {
        let mut base = sample("a", 3000);
        base.games.push(sample("b", 4000).games.remove(0));
        base.games.push(sample("c", 5000).games.remove(0));
        let mut a = base.clone();
        a.merge_into(0, 1).unwrap();
        a.merge_into(0, 1).unwrap();
        let mut b = base.clone();
        b.games[0].subtract_ms(1000);
        let disk = merge(Some(&base), &a, &base).0;
        let out = merge(Some(&base), &b, &disk).0;
        assert_eq!(out.games.len(), 1);
        assert_eq!(out.games[0].exe, "c");
        assert_eq!(out.games[0].played_ms, 11000);
        assert_eq!(out.games[0].daily["2026-12-18"], 11000);
        assert!(merge(Some(&out), &out, &out).0 == out);
    }

    #[test]
    fn independent_histories_sum_once_and_reanchor_hltb() {
        let mut a = sample("/mnt/d/Games/A.exe", 3000);
        let mut b = sample("D:/games/a.exe", 5000);
        a.games[0].hltb = Some(link(7, 120, 120, 3000));
        b.games[0].hltb = Some(link(7, 105, 130, 5000));
        a.games[0].add_path("/alt/start");
        let (s, stats) = merge(None, &a, &b);
        assert_eq!((stats.matched, stats.added), (1, 0));
        let g = &s.games[0];
        assert_eq!(g.exe, b.games[0].exe);
        assert_eq!(g.paths, ["/mnt/d/Games/A.exe","/alt/start"]);
        assert_eq!(g.played_ms, 8000);
        assert_eq!(g.daily["2026-12-18"], 8000);
        let l = g.hltb.as_ref().unwrap();
        assert_eq!((l.confirmed_seconds, l.target(8000), l.target(10000)), (120, 145, 147));
        assert_eq!(merge(Some(&s), &s, &s).0.games[0].played_ms, 8000);
        b.games[0].hltb.as_mut().unwrap().record_id = 42;
        let (s, stats) = merge(None, &a, &b);
        assert_eq!(stats.conflicts, ["a.exe"]);
        assert_eq!(s.games[0].hltb.as_ref().unwrap().record_id, 42);
    }

    #[test]
    fn external_save_applies_signed_delta_per_game_and_day_and_keeps_live_session() {
        let mut base = sample("a", 5000);
        base.games[0].hltb = Some(link(7, 10, 10, 5000));
        let mut local = base.clone();
        let mut disk = base.clone();
        let g = &mut local.games[0];
        g.running = true;
        g.observe(true, 2000, 1000, LocalDay::from_ymd(2026, 12, 19));
        g.hltb.as_mut().unwrap().pending_seconds = Some(12);
        let d = &mut disk.games[0];
        d.played_ms = 11000;
        d.daily.insert("2026-12-19".into(), 6000);
        d.display_name = Some("Yeni".into());
        d.hltb.as_mut().unwrap().confirm_sync(16);
        disk.games.push(Game { exe: "b".into(), ..Default::default() });
        let (out, _) = merge(Some(&base), &local, &disk);
        let g = &out.games[0];
        assert_eq!(out.games.len(), 2);
        assert_eq!(g.name(),"Yeni");
        assert_eq!((g.running, g.session_ms, g.unverified_ms), (true, 2000, 1000));
        assert_eq!((g.played_ms, g.daily["2026-12-19"]), (13000, 8000));
        let l = g.hltb.as_ref().unwrap();
        assert_eq!((l.confirmed_seconds, l.pending_seconds, l.target(g.played_ms)), (16, None, 18));
        local.games[0].subtract_ms(7000);
        let out = merge(Some(&base), &local, &disk).0;
        assert_eq!(out.games[0].played_ms, 6000);
        assert!(!out.games[0].daily.contains_key("2026-12-18"));
        assert_eq!(out.games[0].daily["2026-12-19"], 6000);
    }
}
