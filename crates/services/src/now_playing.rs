//! Reading what plays on this PC every two seconds while somebody wants to know.
use crate::now_ms;
use std::time::Duration;
use studio_core::now_playing::{NowPlaying, Reporter};
use tokio::sync::{mpsc::UnboundedSender, watch};
use tokio::time::sleep;

/// Reports what plays while `wanted`; None is "nothing".
pub async fn follow_music(mut wanted: watch::Receiver<bool>, out: UnboundedSender<Option<NowPlaying>>) {
    while wanted.wait_for(|w| *w).await.is_ok() {
        let mut reporter = Reporter::default();
        let mut art = Art::default();
        while *wanted.borrow_and_update() {
            if let Some(news) = reporter.read(system::read(&mut art).await, now_ms())
                && out.send(news).is_err()
            {
                return;
            }
            tokio::select! {
                () = sleep(Duration::from_secs(2)) => {}
                r = wanted.changed() => if r.is_err() { return },
            }
        }
    }
}

/// The cover of the current track, looked for once (or a few times: players can publish it a moment after the title).
#[derive(Default)]
struct Art {
    of: String,
    tries: u8,
    image: Option<String>,
}

impl Art {
    /// Whether to look for the cover of this track (again).
    fn wants(&mut self, track: &str, tries: u8) -> bool {
        if self.of != track {
            *self = Art { of: track.to_owned(), ..Art::default() };
        }
        let look = self.image.is_none() && self.tries < tries;
        self.tries += u8::from(look);
        look
    }
}

/// Windows' own media session (the one of the volume flyout).
/// https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager
#[cfg(windows)]
mod system {
    use super::Art;
    use studio_core::now_playing::{ART_MAX_BYTES, NowPlaying, art_data_url};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
    use windows::core::Result;

    pub async fn read(art: &mut Art) -> Option<NowPlaying> {
        // Windows' objects stay on one thread, so a reading runs whole on one that may wait.
        let mut now = std::mem::take(art);
        let (now, np) = tokio::task::spawn_blocking(move || {
            let np = playing(&mut now).ok().flatten();
            (now, np)
        })
        .await
        .ok()?;
        *art = now;
        np
    }

    /// Spotify's session, else whatever Windows considers current.
    fn session() -> Result<Session> {
        let manager = Manager::RequestAsync()?.join()?;
        let spotify = manager.GetSessions()?.into_iter().find(|s| s.SourceAppUserModelId().is_ok_and(|id| id.to_string().contains("Spotify")));
        spotify.map_or_else(|| manager.GetCurrentSession(), Ok)
    }

    fn playing(art: &mut Art) -> Result<Option<NowPlaying>> {
        let session = session()?;
        let track = session.TryGetMediaPropertiesAsync()?.join()?;
        let (title, artist) = (track.Title()?.to_string(), track.Artist()?.to_string());
        if title.is_empty() {
            return Ok(None);
        }
        let time = session.GetTimelineProperties()?;
        let is_playing = session.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
        // Times come in 100 ns ticks. Players only report the position now and then: add what has passed since.
        let mut position = time.Position()?.Duration;
        let updated = time.LastUpdatedTime()?.UniversalTime;
        if is_playing && updated > 0 {
            position += (ticks_now() - updated).max(0);
        }
        let ms = |ticks: i64| u64::try_from(ticks / 10_000).unwrap_or(0);
        let (duration_ms, position_ms) = (ms(time.EndTime()?.Duration), ms(position));
        if art.wants(&format!("{artist}|{title}"), 3) {
            art.image = track.Thumbnail().and_then(image).ok().flatten();
        }
        let image_url = art.image.clone();
        Ok(Some(NowPlaying { title, artist, duration_ms, position_ms, is_playing, image_url, image_kept: false }))
    }

    /// Now, as Windows counts dates: 100 ns ticks since 1601.
    fn ticks_now() -> i64 {
        const UNIX_EPOCH: i64 = 116_444_736_000_000_000;
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        UNIX_EPOCH + (since.as_nanos() / 100) as i64
    }

    fn image(file: IRandomAccessStreamReference) -> Result<Option<String>> {
        let stream = file.OpenReadAsync()?.join()?;
        let size = stream.Size()? as usize;
        if size == 0 || size >= ART_MAX_BYTES {
            return Ok(None);
        }
        let reader = DataReader::CreateDataReader(&stream)?;
        let loaded = reader.LoadAsync(size as u32)?.join()?;
        let mut bytes = vec![0; loaded as usize];
        reader.ReadBytes(&mut bytes)?;
        Ok(art_data_url(&bytes))
    }
}

/// MPRIS, through `playerctl`: Spotify first, else any player.
#[cfg(not(windows))]
mod system {
    use super::Art;
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use studio_core::now_playing::{ART_MAX_BYTES, NowPlaying, PLAYERCTL_FORMAT, art_data_url, is_allowed_art_file, is_allowed_art_host, parse_playerctl};
    use tokio::process::Command;

    pub async fn read(art: &mut Art) -> Option<NowPlaying> {
        let mut ask = Command::new("playerctl");
        ask.args(["-p", "spotify,%any", "metadata", "--format", PLAYERCTL_FORMAT]).kill_on_drop(true);
        let out = match tokio::time::timeout(Duration::from_secs(3), ask.output()).await.ok()? {
            Ok(out) if out.status.success() => out,
            Ok(_) => return None,
            Err(e) => {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| eprintln!("[now-playing] playerctl: {e}. Install it (sudo apt install playerctl) to show what is playing"));
                return None;
            }
        };
        let (mut np, url) = parse_playerctl(String::from_utf8_lossy(&out.stdout).trim_end())?;
        if art.wants(&url, 1) {
            art.image = fetch(&url).await.and_then(|bytes| art_data_url(&bytes));
        }
        np.image_url = art.image.clone();
        Some(np)
    }

    /// The folders where players keep their covers.
    fn roots() -> Vec<PathBuf> {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let cache = var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")));
        let dirs = [Some("/tmp".into()), Some("/var/tmp".into()), var("TMPDIR"), var("XDG_RUNTIME_DIR"), cache];
        dirs.into_iter().flatten().map(|d| d.canonicalize().unwrap_or(d)).collect()
    }

    /// The bytes of a cover, from a place covers come from.
    pub async fn fetch(address: &str) -> Option<Vec<u8>> {
        if is_allowed_art_host(address) {
            let http = reqwest::Client::builder().timeout(Duration::from_secs(5)).redirect(reqwest::redirect::Policy::none()).build().ok()?;
            let mut res = http.get(address).send().await.ok()?.error_for_status().ok()?;
            let mut bytes = Vec::new();
            while let Some(chunk) = res.chunk().await.ok()? {
                bytes.extend_from_slice(&chunk);
                if bytes.len() >= ART_MAX_BYTES {
                    return None;
                }
            }
            return Some(bytes);
        }
        let file = url::Url::parse(address).ok().filter(|u| u.scheme() == "file")?.to_file_path().ok()?;
        read_cover(&file, &roots())
    }

    pub fn read_cover(file: &Path, roots: &[PathBuf]) -> Option<Vec<u8>> {
        let real = file.canonicalize().ok()?; // a link must not lead out of those folders
        let meta = real.metadata().ok()?;
        let ok = is_allowed_art_file(&real, roots) && meta.is_file() && (1..ART_MAX_BYTES as u64).contains(&meta.len());
        ok.then(|| std::fs::read(real).ok()).flatten()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_link_does_not_lead_out_of_the_cover_folders() {
            let dir = std::env::temp_dir().join(format!("trigglow-art-{}", std::process::id()));
            let (covers, private) = (dir.join("covers"), dir.join("private"));
            std::fs::create_dir_all(&covers).unwrap();
            std::fs::create_dir_all(&private).unwrap();
            std::fs::write(covers.join("a.png"), b"a").unwrap();
            std::fs::write(private.join("b.png"), b"b").unwrap();
            std::os::unix::fs::symlink(private.join("b.png"), covers.join("c.png")).unwrap();
            let roots = [covers.canonicalize().unwrap()];
            assert_eq!(read_cover(&covers.join("a.png"), &roots), Some(b"a".to_vec()));
            assert_eq!(read_cover(&private.join("b.png"), &roots), None);
            assert_eq!(read_cover(&covers.join("c.png"), &roots), None);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
