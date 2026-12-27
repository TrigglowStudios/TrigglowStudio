//! What is playing on this PC, for the music overlay when Spotify's API isn't available: what to report and when, and
//! which cover art may leave the PC.
use serde::Serialize;
use std::path::{Path, PathBuf};
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub is_playing: bool,
    /// The cover as a `data:` URL.
    pub image_url: Option<String>,
    /// Heartbeat without the cover: the server keeps the one it got for this track.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub image_kept: bool,
}

/// `playerctl metadata --format`: position and length in µs; the title goes last, as it may hold anything.
pub const PLAYERCTL_FORMAT: &str = "{{status}}\t{{position}}\t{{mpris:length}}\t{{mpris:artUrl}}\t{{artist}}\t{{title}}";

/// One `playerctl` line → what plays (without the cover) and the cover's address. None when nothing is playing.
pub fn parse_playerctl(line: &str) -> Option<(NowPlaying, String)> {
    let mut parts = line.splitn(6, '\t');
    let mut next = || parts.next().unwrap_or("").trim();
    let (status, position, length, art, artist, title) = (next(), next(), next(), next(), next(), next());
    if title.is_empty() || !["Playing", "Paused"].contains(&status) {
        return None;
    }
    let ms = |us: &str| us.parse::<f64>().map_or(0, |us| (us / 1000.0).round() as u64);
    let np = NowPlaying { title: title.into(), artist: artist.into(), duration_ms: ms(length), position_ms: ms(position), is_playing: status == "Playing", ..Default::default() };
    Some((np, art.to_owned()))
}

pub const ART_MAX_BYTES: usize = 280_000;

/// The image type from the file's own bytes (never its name).
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [b'B', b'M', ..] => "image/bmp",
        _ => return None,
    })
}

/// The cover as a `data:` URL, if it is a picture and small enough.
pub fn art_data_url(bytes: &[u8]) -> Option<String> {
    use base64::Engine;
    let kind = image_type(bytes).filter(|_| bytes.len() < ART_MAX_BYTES)?;
    Some(format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// The cover's address can be copied straight from a playlist's metadata and ends up on the public overlay, so a local
/// file is only read from where players keep their covers (temp and cache folders). Pass resolved paths.
pub fn is_allowed_art_file(real_file: &Path, roots: &[PathBuf]) -> bool {
    let plain = real_file.components().all(|c| !matches!(c, std::path::Component::ParentDir));
    plain && roots.iter().any(|root| real_file != root && real_file.starts_with(root))
}

/// Cover hosts of the music services; anything else (LAN hosts, arbitrary sites) is never fetched from the PC.
const ART_HOSTS: [&str; 8] = ["scdn.co", "spotifycdn.com", "ytimg.com", "googleusercontent.com", "sndcdn.com", "dzcdn.net", "mzstatic.com", "tidal.com"];

pub fn is_allowed_art_host(url: &str) -> bool {
    let Ok(u) = Url::parse(url) else { return false };
    let host = u.host_str().unwrap_or("");
    let ours = ART_HOSTS.iter().any(|h| host == *h || host.strip_suffix(h).is_some_and(|sub| sub.ends_with('.')));
    u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && ours
}

const HEARTBEAT_MS: u64 = 10_000;

/// Decides what to tell the server on each reading: changes at once, otherwise a heartbeat while something plays (it
/// keeps the server's copy alive and corrects the position) without sending the cover again.
#[derive(Default)]
pub struct Reporter {
    /// None before the first reading; Some(None) after reporting "nothing".
    last: Option<Option<NowPlaying>>,
    sent_at: u64,
}

impl Reporter {
    /// Some(what) to report; the inner None means nothing is playing.
    pub fn read(&mut self, np: Option<NowPlaying>, now: u64) -> Option<Option<NowPlaying>> {
        let key = |np: &Option<NowPlaying>| np.as_ref().map(|n| (n.artist.clone(), n.title.clone(), n.is_playing, n.image_url.as_ref().map(String::len)));
        let same = self.last.as_ref().is_some_and(|last| key(last) == key(&np));
        if same && (np.is_none() || now.saturating_sub(self.sent_at) < HEARTBEAT_MS) {
            return None;
        }
        self.last = Some(np.clone());
        self.sent_at = now;
        Some(np.map(|mut n| {
            if same && n.image_url.take().is_some() {
                n.image_kept = true;
            }
            n
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_goes_out_on_a_track_change_only() {
        let song = |title: &str, image: Option<&str>, position_ms: u64| {
            Some(NowPlaying { title: title.into(), artist: "B".into(), is_playing: true, position_ms, image_url: image.map(Into::into), ..Default::default() })
        };
        let art = Some("data:image/png;base64,AA==");
        let mut r = Reporter::default();
        assert_eq!(r.read(song("S", art, 1), 1000), Some(song("S", art, 1)));
        assert_eq!(r.read(song("S", art, 999), 3000), None); // only the position moved
        let beat = r.read(song("S", art, 5000), 11_000).flatten().unwrap();
        assert_eq!((beat.image_url, beat.image_kept, beat.position_ms), (None, true, 5000));
        let next = r.read(song("Next", None, 0), 12_000).flatten().unwrap(); // no cover yet: none, and not "kept"
        assert_eq!((next.image_url, next.image_kept), (None, false));
        assert_eq!(r.read(None, 13_000), Some(None));
        assert_eq!(r.read(None, 60_000), None);
    }

    #[test]
    fn reads_playerctl_lines() {
        let (np, art) = parse_playerctl("Playing\t5000000\t180000000\thttps://i.scdn.co/x\tBand\tSong\twith tab").unwrap();
        assert_eq!(np, NowPlaying { title: "Song\twith tab".into(), artist: "Band".into(), duration_ms: 180_000, position_ms: 5000, is_playing: true, ..Default::default() });
        assert_eq!(art, "https://i.scdn.co/x");
        assert!(!parse_playerctl("Paused\t0\t\t\t\tS").unwrap().0.is_playing);
        for line in ["", "Stopped\t0\t0\t\tB\tS", "Playing\t0\t0\t\tB\t"] {
            assert_eq!(parse_playerctl(line), None, "{line}");
        }
    }

    #[test]
    fn covers_are_real_pictures_from_known_places() {
        assert_eq!(image_type(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0]), Some("image/png"));
        assert_eq!(image_type(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(image_type(b"GIF89a...."), Some("image/gif"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!((image_type(b"ssh-rsa AAAA..."), image_type(b"")), (None, None));

        let roots = [PathBuf::from("/tmp"), PathBuf::from("/home/u/.cache")];
        for ok in ["/tmp/firefox-mpris/cover.png", "/home/u/.cache/vlc/art/x.jpg"] {
            assert!(is_allowed_art_file(Path::new(ok), &roots), "{ok}");
        }
        for bad in ["/home/u/Pictures/me.png", "/home/u/.cache", "/tmp/../etc/x.png", "/tmpx/a.png"] {
            assert!(!is_allowed_art_file(Path::new(bad), &roots), "{bad}");
        }
        for ok in ["https://i.scdn.co/image/abc", "https://i.ytimg.com/vi/x/hq.jpg"] {
            assert!(is_allowed_art_host(ok), "{ok}");
        }
        for bad in ["http://i.scdn.co/a", "https://192.168.1.1/a.png", "https://evilscdn.co/a", "https://u:p@i.scdn.co/a", "https://router.local/a", "not a url"] {
            assert!(!is_allowed_art_host(bad), "{bad}");
        }
    }
}
