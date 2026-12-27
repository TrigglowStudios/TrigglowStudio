//! Games with NVIDIA Highlights (Fortnite and others) write a short video the moment something happens. We never use
//! that file: its appearance is the signal to save OBS's replay, so the clip has the whole stream scene.
use std::collections::HashSet;
use std::path::PathBuf;

pub fn default_highlights_dir() -> PathBuf {
    std::env::temp_dir().join("Highlights")
}

/// A game can write a burst of highlights for one moment (multi-kill): one clip covers them.
const COOLDOWN_MS: u64 = 20_000;

#[derive(Default)]
pub struct GameHighlights {
    seen: HashSet<String>,
    last: Option<u64>,
}

impl GameHighlights {
    /// A file was created or renamed in the folder. Whether to save a clip.
    pub fn on_file(&mut self, name: &str, now: u64) -> bool {
        let lower = name.to_lowercase();
        let video = [".mp4", ".mkv", ".mov"].iter().any(|e| lower.ends_with(e));
        if !video || !self.seen.insert(name.to_owned()) || self.last.is_some_and(|t| now.saturating_sub(t) < COOLDOWN_MS) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_clip_per_new_video_with_a_cooldown_for_bursts() {
        let mut g = GameHighlights::default();
        assert!(g.on_file("Fortnite/kill_1.mp4", 0));
        assert!(!g.on_file("Fortnite/kill_1.mp4", 30_000)); // the same file reported again
        assert!(!g.on_file("Fortnite/kill_2.mp4", 5_000)); // the same moment
        assert!(!g.on_file("Fortnite/thumb.jpg", 40_000));
        assert!(g.on_file("Fortnite/win.MP4", 40_000));
    }
}
