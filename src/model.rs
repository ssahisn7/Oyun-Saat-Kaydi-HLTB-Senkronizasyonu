use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_CUSTOM_ICON_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_CUSTOM_ICON_DIM: u32 = 8192;
pub const AFK_MS: u64 = 300_000;

#[derive(Default, Deserialize, Serialize)]
pub struct Store {
    pub games: Vec<Game>,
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

#[derive(Deserialize, Serialize)]
pub struct Game {
    pub exe: String,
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

#[derive(Clone, Deserialize, Serialize)]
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

    fn key(self) -> String {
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
}
