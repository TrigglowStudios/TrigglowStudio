//! What the stream and the recordings look like and where they go, in the app's `config.json` with the names the Electron
//! app gave them.
use super::{cut16, is_hex, is_id, list, num};
use crate::hotkey::is_valid_accelerator;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use url::Url;

/// Every channel at once, through Trigglow.
pub const MULTISTREAM: &str = "multistream";
/// The linked account: its key is asked for right before going live.
pub const ACCOUNTS: [&str; 2] = ["account:youtube", "account:twitch"];

pub const PLATFORMS: [&str; 5] = ["twitch", "youtube", "kick", "tiktok", "custom"];

/// The ones whose server is always the same; the rest show theirs next to the key.
pub fn server_of(platform: &str) -> Option<&'static str> {
    match platform {
        "twitch" => Some("rtmp://live.twitch.tv/app"),
        "youtube" => Some("rtmp://a.rtmp.youtube.com/live2"),
        _ => None,
    }
}

/// A stream key pasted here. It only leaves this PC towards its platform.
#[derive(Clone, PartialEq, Eq)]
pub struct StreamKey {
    pub id: String,
    pub platform: &'static str,
    pub label: String,
    pub server: String,
    pub key: String,
}
pub const MAX_KEYS: usize = 20;

pub const OUTPUTS: [&str; 6] = ["3840x2160", "2560x1440", "1920x1080", "1600x900", "1280x720", "960x540"];
/// 29.97 and 59.94 are really 30000/1001 and 60000/1001: see [`fps_of`].
pub const FPS: [f64; 9] = [24., 25., 29.97, 30., 48., 50., 59.94, 60., 120.];
pub const RECORD_FORMATS: [&str; 5] = ["mkv", "mp4", "mov", "flv", "ts"];
/// The stream's own encoding, or another one at that quality.
pub const RECORD_QUALITIES: [&str; 4] = ["stream", "high", "higher", "lossless"];
pub const SPLITS: [&str; 3] = ["off", "time", "size"];
pub const SCALE_FILTERS: [&str; 4] = ["bilinear", "bicubic", "lanczos", "area"];
pub const COLOR_FORMATS: [&str; 3] = ["NV12", "I420", "I444"];
pub const COLOR_SPACES: [&str; 3] = ["601", "709", "sRGB"];
pub const COLOR_RANGES: [&str; 2] = ["partial", "full"];
pub const SAMPLE_RATES: [u32; 2] = [44100, 48000];
pub const CHANNELS: [&str; 7] = ["mono", "stereo", "2.1", "4.0", "4.1", "5.1", "7.1"];
pub const AUDIO_BITRATES: [u32; 8] = [64, 96, 128, 160, 192, 224, 256, 320];
pub const TRANSITIONS: [&str; 7] = ["cut", "fade", "swipe", "slide", "fade_to_color", "wipe", "stinger"];
/// `auto` follows the main screen.
pub const CANVASES: [&str; 5] = ["auto", "3840x2160", "2560x1440", "1920x1080", "1280x720"];
pub const PRIORITIES: [&str; 5] = ["High", "AboveNormal", "Normal", "BelowNormal", "Idle"];
/// Dynamic Delay: the least height the delayed picture keeps. The higher, the fewer seconds fit in memory.
pub const DELAY_QUALITIES: [u32; 3] = [480, 720, 1080];

/// What was changed in an encoder's own window: plain values only.
pub type EncoderSettings = BTreeMap<String, Map<String, Value>>;

/// A web page next to the editor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dock {
    pub id: String,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Broadcast {
    /// [`MULTISTREAM`], one of [`ACCOUNTS`], a Multistream channel's id, or `key:<id>` of a [`StreamKey`].
    pub target: String,
    pub output: &'static str,
    pub fps: f64,
    pub scale_filter: &'static str,
    pub color_format: &'static str,
    pub color_space: &'static str,
    pub color_range: &'static str,
    /// These two can't change while anything is going out.
    pub sample_rate: u32,
    pub channels: &'static str,
    pub audio_bitrate: u32,
    /// Where monitored audio plays: `default` or a device's id.
    pub monitoring_device: String,
    /// Windows lowers the other apps while something that sounds like a call runs.
    pub disable_ducking: bool,
    /// By encoder; the bitrate is `bitrate`.
    pub encoder_settings: EncoderSettings,
    pub record_quality: &'static str,
    /// The audio tracks 1–6 a recording keeps, as bits.
    pub record_tracks: u32,
    /// An mp4 copy when the recording ends.
    pub remux: bool,
    pub split_mode: &'static str,
    pub split_minutes: u32,
    #[serde(rename = "splitMB")]
    pub split_mb: u32,
    pub reconnect: bool,
    pub reconnect_delay: u32,
    pub reconnect_retries: u32,
    pub delay: bool,
    pub delay_sec: u32,
    /// What was waiting to go out survives a reconnection.
    pub delay_preserve: bool,
    /// The address of this PC it leaves from.
    #[serde(rename = "bindIP")]
    pub bind_ip: String,
    pub dynamic_bitrate: bool,
    pub low_latency: bool,
    pub network_optimizations: bool,
    pub process_priority: &'static str,
    /// Discord sees streaming software, and its own streamer mode turns on.
    pub discord_streamer_mode: bool,
    /// The engine's id, or `auto`: the graphics card's if it has one.
    pub encoder: String,
    /// kbps
    pub bitrate: u32,
    pub record_folder: String,
    pub record_format: &'static str,
    pub transition: &'static str,
    pub transition_ms: u32,
    /// The video over the cut, and when into it the scene changes.
    pub stinger_file: String,
    pub stinger_point_ms: u32,
    pub canvas: &'static str,
    pub hotkey_stream: String,
    pub hotkey_record: String,
    /// Dynamic Delay: how far behind the stream goes, without reconnecting.
    pub dyn_delay_seconds: u32,
    pub dyn_delay_quality: u32,
    /// The scene that goes out late (its id). Without one it can't be turned on.
    pub dyn_delay_live: String,
    /// The one shown while the delay fills; empty: none.
    pub dyn_delay_loading: String,
    pub dyn_delay_badge: bool,
    /// Top left, top right, bottom left, bottom right.
    pub dyn_delay_corner: u32,
    pub hotkey_delay: String,
    pub custom_docks: Vec<Dock>,
}

/// An https address, without a password in it.
pub fn dock_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok().filter(|_| crate::len16(raw) <= 1000)?;
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none()).then(|| url.into())
}

fn read_docks(raw: &Value) -> Vec<Dock> {
    let mut out: Vec<Dock> = Vec::new();
    for d in list(raw).iter().take(20) {
        let text = |k: &str| d[k].as_str().unwrap_or_default().trim();
        let (id, name) = (text("id"), cut16(text("name"), 60));
        if let Some(url) = dock_url(text("url"))
            && !name.is_empty()
            && is_hex(id, "dock-", 8)
            && !out.iter().any(|x| x.id == id)
        {
            out.push(Dock { id: id.into(), name: name.into(), url });
        }
    }
    out
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}
fn is_key_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Whether it can be saved; that it still exists is seen when going live.
pub fn is_target(v: &str) -> bool {
    v == MULTISTREAM || ACCOUNTS.contains(&v) || is_uuid(v) || v.strip_prefix("key:").is_some_and(is_key_id)
}

/// Encoders' settings from disk or a form: only plain values, not too many.
pub fn clean_encoder_settings(raw: &Value) -> EncoderSettings {
    let plain = |(k, v): (&String, &Value)| {
        let named = (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        let small = v.is_boolean() || v.is_number() || v.as_str().is_some_and(|s| crate::len16(s) <= 500);
        (named && small).then(|| (k.clone(), v.clone()))
    };
    let encoders = raw.as_object().into_iter().flatten().take(20).filter(|(id, _)| is_id(id, 64));
    encoders.filter_map(|(id, s)| Some((id.clone(), s.as_object()?.iter().take(100).filter_map(plain).collect()))).collect()
}

/// As the engine wants it: a fraction.
pub fn fps_of(fps: f64) -> (u32, u32) {
    if fps.fract() == 0. { (fps as u32, 1) } else { ((fps * 1001. / 1000.).round() as u32 * 1000, 1001) }
}

/// An rtmp, rtmps or srt address, without a password in it.
pub fn valid_server(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let url = Url::parse(raw).ok().filter(|_| crate::len16(raw) <= 500)?;
    (["rtmp", "rtmps", "srt"].contains(&url.scheme()) && url.username().is_empty() && url.password().is_none()).then_some(raw)
}

impl Broadcast {
    pub fn new(record_folder: &str) -> Broadcast {
        Broadcast {
            target: MULTISTREAM.into(),
            output: "1920x1080",
            fps: 60.,
            scale_filter: "bicubic",
            color_format: "NV12",
            color_space: "709",
            color_range: "partial",
            sample_rate: 48000,
            channels: "stereo",
            audio_bitrate: 160,
            monitoring_device: "default".into(),
            disable_ducking: false,
            encoder_settings: EncoderSettings::new(),
            record_quality: "stream",
            record_tracks: 1,
            remux: true,
            split_mode: "off",
            split_minutes: 15,
            split_mb: 2048,
            reconnect: true,
            reconnect_delay: 2,
            reconnect_retries: 25,
            delay: false,
            delay_sec: 20,
            delay_preserve: true,
            bind_ip: "default".into(),
            dynamic_bitrate: false,
            low_latency: false,
            network_optimizations: false,
            process_priority: "Normal",
            discord_streamer_mode: true,
            encoder: "auto".into(),
            bitrate: 6000,
            record_folder: record_folder.into(),
            record_format: "mkv", // a power cut doesn't ruin it, as it does an mp4
            transition: "fade",
            transition_ms: 300,
            stinger_file: String::new(),
            stinger_point_ms: 500,
            canvas: "auto",
            hotkey_stream: String::new(),
            hotkey_record: String::new(),
            dyn_delay_seconds: 10,
            dyn_delay_quality: 720,
            dyn_delay_live: String::new(),
            dyn_delay_loading: String::new(),
            dyn_delay_badge: true,
            dyn_delay_corner: 0,
            hotkey_delay: String::new(),
            custom_docks: Vec::new(),
        }
    }

    /// Takes from `raw` (saved, or from a form) what is valid; the rest stays as it was.
    pub fn update(&mut self, raw: &Value) {
        fn pick(to: &mut &'static str, from: &[&'static str], v: &Value) {
            *to = from.iter().find(|x| *v == **x).unwrap_or(to);
        }
        fn whole(to: &mut u32, min: u32, max: u32, v: &Value) {
            *to = num(v, *to as f64, min as f64, max as f64).round() as u32;
        }
        fn one_of(to: &mut u32, from: &[u32], v: &Value) {
            *to = from.iter().copied().find(|x| *v == *x).unwrap_or(*to);
        }
        fn flag(to: &mut bool, v: &Value) {
            *to = v.as_bool().unwrap_or(*to);
        }
        /// Trimmed, if it passes.
        fn text(to: &mut String, v: &Value, valid: impl Fn(&str) -> bool) {
            if let Some(s) = v.as_str().map(str::trim).filter(|s| valid(s)) {
                *to = s.to_owned();
            }
        }
        let keys = |s: &str| s.is_empty() || is_valid_accelerator(s);
        let scene = |s: &str| s.is_empty() || is_hex(s, "scn-", 12);
        let path = |s: &str| crate::len16(s) <= 1000;
        text(&mut self.target, &raw["target"], is_target);
        pick(&mut self.output, &OUTPUTS, &raw["output"]);
        self.fps = FPS.into_iter().find(|f| raw["fps"].as_f64() == Some(*f)).unwrap_or(self.fps);
        pick(&mut self.scale_filter, &SCALE_FILTERS, &raw["scaleFilter"]);
        pick(&mut self.color_format, &COLOR_FORMATS, &raw["colorFormat"]);
        pick(&mut self.color_space, &COLOR_SPACES, &raw["colorSpace"]);
        pick(&mut self.color_range, &COLOR_RANGES, &raw["colorRange"]);
        one_of(&mut self.sample_rate, &SAMPLE_RATES, &raw["sampleRate"]);
        pick(&mut self.channels, &CHANNELS, &raw["channels"]);
        one_of(&mut self.audio_bitrate, &AUDIO_BITRATES, &raw["audioBitrate"]);
        text(&mut self.monitoring_device, &raw["monitoringDevice"], |s| (1..=300).contains(&crate::len16(s)));
        flag(&mut self.disable_ducking, &raw["disableDucking"]);
        if !raw["encoderSettings"].is_null() {
            self.encoder_settings = clean_encoder_settings(&raw["encoderSettings"]);
        }
        pick(&mut self.record_quality, &RECORD_QUALITIES, &raw["recordQuality"]);
        whole(&mut self.record_tracks, 1, 63, &raw["recordTracks"]);
        flag(&mut self.remux, &raw["remux"]);
        pick(&mut self.split_mode, &SPLITS, &raw["splitMode"]);
        whole(&mut self.split_minutes, 1, 24 * 60, &raw["splitMinutes"]);
        whole(&mut self.split_mb, 50, 1_000_000, &raw["splitMB"]);
        flag(&mut self.reconnect, &raw["reconnect"]);
        whole(&mut self.reconnect_delay, 1, 30, &raw["reconnectDelay"]);
        whole(&mut self.reconnect_retries, 1, 10_000, &raw["reconnectRetries"]);
        flag(&mut self.delay, &raw["delay"]);
        whole(&mut self.delay_sec, 1, 1800, &raw["delaySec"]);
        flag(&mut self.delay_preserve, &raw["delayPreserve"]);
        text(&mut self.bind_ip, &raw["bindIP"], |s| (2..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b".:%_-".contains(&b)));
        flag(&mut self.dynamic_bitrate, &raw["dynamicBitrate"]);
        flag(&mut self.low_latency, &raw["lowLatency"]);
        flag(&mut self.network_optimizations, &raw["networkOptimizations"]);
        pick(&mut self.process_priority, &PRIORITIES, &raw["processPriority"]);
        flag(&mut self.discord_streamer_mode, &raw["discordStreamerMode"]);
        text(&mut self.encoder, &raw["encoder"], |s| is_id(s, 64));
        whole(&mut self.bitrate, 500, 50_000, &raw["bitrate"]);
        text(&mut self.record_folder, &raw["recordFolder"], |s| !s.is_empty() && path(s));
        pick(&mut self.record_format, &RECORD_FORMATS, &raw["recordFormat"]);
        pick(&mut self.transition, &TRANSITIONS, &raw["transition"]);
        whole(&mut self.transition_ms, 50, 5000, &raw["transitionMs"]);
        text(&mut self.stinger_file, &raw["stingerFile"], path);
        whole(&mut self.stinger_point_ms, 0, 30_000, &raw["stingerPointMs"]);
        pick(&mut self.canvas, &CANVASES, &raw["canvas"]);
        text(&mut self.hotkey_stream, &raw["hotkeyStream"], keys);
        text(&mut self.hotkey_record, &raw["hotkeyRecord"], keys);
        whole(&mut self.dyn_delay_seconds, 1, 60, &raw["dynDelaySeconds"]);
        one_of(&mut self.dyn_delay_quality, &DELAY_QUALITIES, &raw["dynDelayQuality"]);
        text(&mut self.dyn_delay_live, &raw["dynDelayLive"], scene);
        text(&mut self.dyn_delay_loading, &raw["dynDelayLoading"], scene);
        flag(&mut self.dyn_delay_badge, &raw["dynDelayBadge"]);
        whole(&mut self.dyn_delay_corner, 0, 3, &raw["dynDelayCorner"]);
        text(&mut self.hotkey_delay, &raw["hotkeyDelay"], keys);
        if raw["customDocks"].is_array() {
            self.custom_docks = read_docks(&raw["customDocks"]);
        }
    }

    pub fn output_size(&self) -> (u32, u32) {
        size_of(self.output).expect("one of OUTPUTS")
    }
}

/// "1920x1080"
pub fn size_of(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

impl StreamKey {
    /// None when something is missing or wrong.
    pub fn new(id: &str, platform: &str, label: &str, server: &str, key: &str) -> Option<StreamKey> {
        let platform = PLATFORMS.into_iter().find(|p| *p == platform)?;
        let server = server_of(platform).or_else(|| valid_server(server))?.to_owned();
        let key = key.trim();
        let valid = is_key_id(id) && (1..=512).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic());
        let label: String = label.chars().filter(|c| *c >= ' ').collect();
        valid.then(|| StreamKey { id: id.into(), platform, label: cut16(label.trim(), 60).into(), server, key: key.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Broadcast {
        Broadcast::new("C:\\Videos")
    }
    fn with(from: &Broadcast, raw: Value) -> Broadcast {
        let mut s = from.clone();
        s.update(&raw);
        s
    }

    #[test]
    fn junk_falls_back_field_by_field() {
        let junk = json!({ "target": "twitch; drop", "output": "8000x8000", "fps": 144, "encoder": "rm -rf", "bitrate": 999_999, "recordFolder": "  ", "recordFormat": "avi",
            "transition": "spin", "transitionMs": -5, "discordStreamerMode": "no", "canvas": "1000x1000", "stingerFile": 5, "bindIP": "rm -rf /", "sampleRate": 22050 });
        assert_eq!(with(&base(), junk), Broadcast { bitrate: 50_000, transition_ms: 50, ..base() });
        assert_eq!(with(&base(), Value::Null), base());
    }

    #[test]
    fn what_is_saved_is_read_back() {
        let raw = json!({ "target": "key:ab12cd34", "output": "1280x720", "fps": 59.94, "scaleFilter": "lanczos", "colorFormat": "I444", "colorSpace": "sRGB", "colorRange": "full",
            "sampleRate": 44100, "channels": "5.1", "audioBitrate": 320, "monitoringDevice": "x", "disableDucking": true, "recordQuality": "lossless", "recordTracks": 3, "remux": false,
            "splitMode": "time", "splitMinutes": 99999, "splitMB": 60, "reconnect": false, "reconnectDelay": 0, "reconnectRetries": 5, "delay": true, "delaySec": 5000,
            "delayPreserve": false, "bindIP": "192.168.1.20", "dynamicBitrate": true, "lowLatency": true, "networkOptimizations": true, "processPriority": "High",
            "discordStreamerMode": false, "encoder": "obs_x264", "bitrate": 4500, "recordFolder": "D:/v", "recordFormat": "mov", "transition": "stinger", "transitionMs": 800,
            "stingerFile": " C:/s.webm ", "stingerPointMs": 99_999, "canvas": "2560x1440", "hotkeyStream": "CommandOrControl+Alt+S", "hotkeyRecord": "F9",
            "dynDelaySeconds": 600, "dynDelayQuality": 1080, "dynDelayLive": "scn-ba9876543210", "dynDelayLoading": "Starting soon", "dynDelayBadge": false, "dynDelayCorner": 9,
            "customDocks": [{ "id": "dock-0123abcd", "name": "Música", "url": "https://example.com/a" }],
            "encoderSettings": { "jim_nvenc": { "preset2": "p7", "bf": 2, "lookahead": true, "nested": { "x": 1 }, "bad key!": 1 }, "Bad Id": { "a": 1 }, "obs_x264": "nope" } });
        let s = with(&base(), raw);
        assert_eq!((s.fps, s.output_size(), s.split_minutes, s.reconnect_delay, s.delay_sec, s.stinger_point_ms), (59.94, (1280, 720), 1440, 1, 1800, 30_000));
        assert_eq!((s.stinger_file.as_str(), s.hotkey_stream.as_str(), s.hotkey_record.as_str()), ("C:/s.webm", "CommandOrControl+Alt+S", ""));
        assert_eq!((s.dyn_delay_seconds, s.dyn_delay_live.as_str(), s.dyn_delay_loading.as_str(), s.dyn_delay_corner), (60, "scn-ba9876543210", "", 3));
        assert_eq!(serde_json::to_value(&s.encoder_settings).unwrap(), json!({ "jim_nvenc": { "preset2": "p7", "bf": 2, "lookahead": true } }));
        // Every field is written with the name it is read by.
        assert_eq!(with(&base(), serde_json::to_value(&s).unwrap()), s);
        // Empty clears what can be empty.
        let cleared = with(&s, json!({ "stingerFile": "", "hotkeyStream": "", "dynDelayLive": "", "encoder": "" }));
        assert_eq!((cleared.stinger_file + &cleared.hotkey_stream + &cleared.dyn_delay_live, cleared.encoder.as_str()), (String::new(), "obs_x264"));
        assert_eq!((fps_of(59.94), fps_of(29.97), fps_of(60.)), ((60000, 1001), (30000, 1001), (60, 1)));
    }

    #[test]
    fn where_it_goes() {
        for target in ["multistream", "account:youtube", "account:twitch", "key:ab12cd34", "3f2b8c1e-9d4a-4c7e-8b1f-0a2d3e4f5a6b"] {
            assert!(is_target(target), "{target}");
        }
        for target in ["account:kick", "key:../etc", "key:ABCDEFGH", "twitch", ""] {
            assert!(!is_target(target), "{target}");
        }
        assert_eq!(valid_server(" rtmps://live.example.com/app "), Some("rtmps://live.example.com/app"));
        assert!(valid_server("rtmp://user:pass@host/app").is_none() && valid_server("https://host/app").is_none());
    }

    #[test]
    fn pasted_keys() {
        let key = |platform, server, key| StreamKey::new("ab12cd34", platform, " Main ", server, key).map(|k| (k.label, k.server, k.key));
        // Twitch's server is Twitch's, whatever was written.
        let twitch = ("Main".to_owned(), "rtmp://live.twitch.tv/app".to_owned(), "live_123".to_owned());
        assert_eq!(key("twitch", "rtmp://evil.example/x", " live_123 "), Some(twitch));
        assert_eq!(key("kick", "rtmps://ingest.kick.example:443/app", "sk_1").map(|k| k.1).as_deref(), Some("rtmps://ingest.kick.example:443/app"));
        for (platform, server, k) in [("kick", "", "sk_1"), ("kick", "rtmps://ingest.kick.example/app", "sk 1"), ("facebook", "rtmp://x/y", "x"), ("custom", "srt://host:9000", "")]
        {
            assert_eq!(key(platform, server, k), None, "{platform} {server} {k}");
        }
        assert!(StreamKey::new("nope", "twitch", "", "", "k").is_none());
    }

    #[test]
    fn docks() {
        let ok = json!({ "id": "dock-0123abcd", "name": "Música", "url": "https://example.com/a" });
        let raw = json!([ok, { "id": "dock-0123abce", "name": "x", "url": "http://plain.example" }, { "id": "nope", "name": "y", "url": "https://e.com" }, ok]);
        assert_eq!(serde_json::to_value(read_docks(&raw)).unwrap(), json!([ok]));
        assert_eq!(dock_url("https://user:pw@e.com"), None);
        let many: Vec<_> = (0..30).map(|i| json!({ "id": format!("dock-{i:08}"), "name": "x", "url": "https://e.com" })).collect();
        assert_eq!(read_docks(&json!(many)).len(), 20);
    }
}
