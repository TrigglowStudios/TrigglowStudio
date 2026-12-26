//! Multistream from the dashboard: Trigglow's ingest as OBS's custom stream server, and fitting OBS's video to the plan.
use url::Url;

/// What the dashboard may write into OBS → Settings → Stream: an rtmp(s)/srt server and a Trigglow ingest key.
pub fn valid_stream_setup(server: &str, key: &str) -> Option<(String, String)> {
    let (server, key) = (server.trim(), key.trim());
    let url = Url::parse(server).ok()?;
    let ok = matches!(url.scheme(), "rtmp" | "rtmps" | "srt") && url.username().is_empty() && url.password().is_none_or(str::is_empty) && crate::is_token(key, "tgms_", 32);
    ok.then(|| (server.to_owned(), key.to_owned()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
}

/// The output size and frame rate that fit a plan: the short side down to `max_lines` (keeping the aspect ratio, even
/// numbers as encoders want) and the frame rate down to `max_fps`. Only ever lowers; None when OBS already fits.
pub fn fit_video(v: VideoSettings, max_lines: u32, max_fps: u32) -> Option<VideoSettings> {
    let mut next = v;
    let short = v.width.min(v.height);
    if short > max_lines {
        let scale = f64::from(max_lines) / f64::from(short);
        let even = |n: u32| ((f64::from(n) * scale / 2.0).round() as u32 * 2).max(2);
        (next.width, next.height) = (even(v.width), even(v.height));
    }
    if f64::from(v.fps_num) / f64::from(v.fps_den.max(1)) > f64::from(max_fps) + 0.5 {
        (next.fps_num, next.fps_den) = (max_fps, 1);
    }
    (next != v).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_trigglow_key_and_a_stream_server_can_be_written() {
        let key = format!("tgms_{}", "a".repeat(32));
        assert_eq!(valid_stream_setup(" rtmp://ingest.trigglow.com:1935/live ", &key), Some(("rtmp://ingest.trigglow.com:1935/live".into(), key.clone())));
        assert_eq!(valid_stream_setup("https://evil.example/live", &key), None);
        assert_eq!(valid_stream_setup("rtmp://user:pass@host/live", &key), None);
        assert_eq!(valid_stream_setup("rtmp://host/live", "live_123"), None);
        assert_eq!(valid_stream_setup("", &key), None);
    }

    #[test]
    fn lowers_what_does_not_fit_and_keeps_the_rest() {
        let v = |width, height, fps_num, fps_den| VideoSettings { width, height, fps_num, fps_den };
        assert_eq!(fit_video(v(3840, 2160, 60, 1), 1440, 60), Some(v(2560, 1440, 60, 1)));
        assert_eq!(fit_video(v(1920, 1080, 120, 1), 1080, 60), Some(v(1920, 1080, 60, 1)));
        // Vertical: the short side is the width.
        assert_eq!(fit_video(v(1440, 2560, 60000, 1001), 1080, 60), Some(v(1080, 1920, 60000, 1001)));
        assert_eq!(fit_video(v(1920, 1080, 60, 1), 1080, 60), None);
    }
}
