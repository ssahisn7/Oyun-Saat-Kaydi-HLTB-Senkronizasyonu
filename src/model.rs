use serde::{Deserialize, Serialize};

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
}

impl Link {
    pub fn target(&self, played_ms: u64) -> u64 {
        self.base_seconds
            .saturating_add(played_ms.saturating_sub(self.local_at_link_ms) / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_intervals_with_a_running_game_at_both_samples() {
        let mut game = Game {
            exe: "C:\\GOG\\game.exe".into(),
            display_name: None,
            played_ms: 0,
            hltb: None,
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
    }
}
