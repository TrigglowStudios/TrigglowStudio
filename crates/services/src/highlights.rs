//! Moments worth a clip, found while live: from the stream itself, and from the games that mark their own.
use crate::now_ms;
use crate::obs::ObsLink;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use studio_core::game_highlights::GameHighlights;
use studio_core::highlight::{HighlightDetector, Sensitivity, frame_motion};
use tokio::sync::watch;
use tokio::time::sleep;

/// Listens to OBS's meters (hand them over with `audio`) and looks at small frames, only while live.
#[derive(Clone)]
pub struct Detector(Arc<Mutex<HighlightDetector>>);

impl Detector {
    /// `fire` runs on each highlight. Ends when `sensitivity` is dropped; None is off.
    pub fn start(obs: ObsLink, mut sensitivity: watch::Receiver<Option<Sensitivity>>, fire: impl Fn() + Send + 'static) -> Detector {
        let detector = Detector(Arc::new(Mutex::new(HighlightDetector::new(Sensitivity::Medium))));
        let d = detector.clone();
        tokio::spawn(async move {
            let status = obs.status();
            let mut last: Option<Vec<u8>> = None;
            loop {
                let wanted = *sensitivity.borrow_and_update();
                obs.want_meters(wanted.is_some());
                let live = status.borrow().live();
                match wanted.filter(|_| live) {
                    Some(s) => {
                        d.0.lock().unwrap().sensitivity = s;
                        let frame = obs.sample_frame().await;
                        if let (Some(a), Some(b)) = (&last, &frame)
                            && d.0.lock().unwrap().push_video(frame_motion(a, b), now_ms()).is_some()
                        {
                            fire();
                        }
                        last = frame.or(last);
                    }
                    // The next stream learns its own normal.
                    None if last.take().is_some() => d.0.lock().unwrap().reset(),
                    None => {}
                }
                tokio::select! {
                    () = sleep(Duration::from_millis(500)) => {}
                    r = sensitivity.changed() => {
                        if r.is_err() { return }
                        d.0.lock().unwrap().reset();
                    }
                }
            }
        });
        detector
    }

    /// The loudest input's level; true on a highlight.
    pub fn audio(&self, level: f64) -> bool {
        self.0.lock().unwrap().push_audio(level, now_ms()).is_some()
    }
}

fn files(dir: &Path, depth: u8, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => files(&entry.path(), depth - 1, found),
            Ok(t) if t.is_file() => found.push(entry.path()),
            _ => {}
        }
    }
}

/// Runs `fire` when a game writes a new highlight video in `folder` (None: off).
pub async fn watch_games(mut folder: watch::Receiver<Option<PathBuf>>, fire: impl Fn()) {
    let mut games = GameHighlights::default();
    let mut before: Option<Vec<PathBuf>> = None;
    loop {
        let Some(dir) = folder.borrow_and_update().clone() else {
            before = None;
            if folder.changed().await.is_err() {
                return;
            }
            continue;
        };
        let mut now = Vec::new();
        files(&dir, 3, &mut now);
        if let Some(before) = before.replace(now.clone()) {
            for new in now.iter().filter(|f| !before.contains(f)) {
                if games.on_file(&new.to_string_lossy(), now_ms()) {
                    fire();
                }
            }
        }
        tokio::select! {
            () = sleep(Duration::from_secs(1)) => {}
            r = folder.changed() => {
                if r.is_err() { return }
                before = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_new_video_in_the_games_folder_fires_once() {
        let dir = std::env::temp_dir().join(format!("trigglow-highlights-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Game")).unwrap();
        std::fs::write(dir.join("Game/old.mp4"), "").unwrap();
        let (tx, rx) = watch::channel(Some(dir.clone()));
        let (fired, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(watch_games(rx, move || fired.send(()).unwrap()));
        sleep(Duration::from_millis(300)).await;
        std::fs::write(dir.join("Game/kill.mp4"), "").unwrap();
        std::fs::write(dir.join("Game/kill2.mp4"), "").unwrap(); // the same moment
        tokio::time::timeout(Duration::from_secs(5), heard.recv()).await.unwrap().unwrap();
        sleep(Duration::from_millis(1200)).await;
        assert!(heard.try_recv().is_err());
        drop(tx);
        task.await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
