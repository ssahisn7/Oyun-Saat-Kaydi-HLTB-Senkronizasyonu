use serde::{Deserialize, Serialize};

pub const MAX_CUSTOM_ICON_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_CUSTOM_ICON_DIM: u32 = 8192;

#[derive(Default, Deserialize, Serialize)]
pub struct Store {
    pub games: Vec<Game>,
}

#[derive(Deserialize, Serialize)]
pub struct Game {
    pub exe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub played_ms: u64,
    #[serde(default)]
    pub hltb: Option<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_icon: Option<String>,
    #[serde(skip)]
    pub running: bool,
}

impl Game {
    pub fn file_name(&self) -> &str {
        self.exe.rsplit(['\\', '/']).next().unwrap_or(&self.exe)
    }

    pub fn name(&self) -> &str {
        self.display_name.as_deref().unwrap_or_else(|| self.file_name())
    }

    pub fn observe(&mut self, running: bool, awake_ms: u64) -> bool {
        if self.running && running {
            self.played_ms = self.played_ms.saturating_add(awake_ms);
        }
        let closed = self.running && !running;
        self.running = running;
        closed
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
        self.base_seconds
            .saturating_add(played_ms.saturating_sub(self.local_at_link_ms) / 1000)
    }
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
    fn counts_only_intervals_with_a_running_game_at_both_samples() {
        let mut game = Game {
            exe: "C:\\GOG\\game.exe".into(),
            display_name: None,
            played_ms: 0,
            hltb: None,
            custom_icon: None,
            running: false,
        };
        assert_eq!(game.name(), "game.exe");
        game.display_name = Some("Kayıt adı".into());
        assert_eq!(game.name(), "Kayıt adı");
        assert_eq!(game.file_name(), "game.exe");
        assert!(!game.observe(true, 3000));
        assert!(!game.observe(true, 3000));
        assert!(!game.observe(true, 0));
        assert!(game.observe(false, 3000));
        assert!(!game.observe(false, 3000));
        assert_eq!(game.played_ms, 3000);
    }

    #[test]
    fn recovered_store_keeps_time_without_marking_game_running() {
        let store: Store =
            serde_json::from_str(r#"{"games":[{"exe":"game.exe","played_ms":12000}]}"#).unwrap();
        assert_eq!(store.games[0].played_ms, 12000);
        assert!(!store.games[0].running);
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
