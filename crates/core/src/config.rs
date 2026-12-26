//! The saved settings (`config.json`, the same file and names as the Electron app).
use crate::highlight::Sensitivity;
use crate::hotkey::normalize_control_hotkeys;
use crate::locale::{Locale, LocalePrefs};
use crate::text_sources::{TextBinding, normalize_bindings};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadMode {
    #[default]
    Now,
    /// Kept on this PC until OBS stops streaming and recording, or closes: no upload in the middle of the stream.
    AfterStream,
}

/// Largest size a clip is encoded at; the frame rate is always kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipQuality {
    /// OBS's own output size.
    #[default]
    #[serde(rename = "source")]
    Source,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
}

impl ClipQuality {
    pub fn max_height(self) -> Option<u32> {
        match self {
            ClipQuality::Source => None,
            ClipQuality::P1080 => Some(1080),
            ClipQuality::P720 => Some(720),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    #[default]
    Private,
    Unlisted,
    Public,
}

/// The engine the streamer uses: their own OBS, or the one inside this app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Obs,
    Studio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// Closing the window hides it to the tray instead of quitting.
    pub close_to_tray: bool,
    pub open_obs_on_launch: bool,
    pub clip_enabled: bool,
    pub clip_hotkey: String,
    /// Replay length picked in Trigglow; None: never picked, OBS keeps its own.
    pub clip_seconds: Option<u32>,
    pub control_hotkeys: Vec<(&'static str, String)>,
    /// None: off.
    pub auto_highlights: Option<Sensitivity>,
    pub lol_detect: bool,
    pub cs2_detect: bool,
    pub auto_update: bool,
    pub clip_upload_mode: UploadMode,
    pub clip_quality: ClipQuality,
    pub clip_visibility: Visibility,
    /// {game} is filled by the server, {date} by the app.
    pub clip_title: String,
    pub clip_announce: bool,
    /// {link}; empty: the server's own line.
    pub clip_announce_text: String,
    pub game_highlights: bool,
    /// Empty: NVIDIA's own folder.
    pub game_highlights_dir: String,
    pub engine: Engine,
    /// Whether the account may use Studio, as the server said last: the engine starts before signing in.
    pub studio_access: bool,
    pub locale: LocalePrefs,
}

pub const CLIP_TITLE_DEFAULT: &str = "{game} — {date}";

/// How to reach OBS: its own settings are read by themselves unless `manual`.
#[derive(Clone, PartialEq, Eq)]
pub struct ObsSettings {
    pub manual: bool,
    pub host: String,
    pub port: u16,
    pub password: Secret,
}

/// A secret as the file keeps it: protected by the system when `encrypted`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret {
    pub stored: String,
    pub encrypted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Clone, PartialEq)]
pub struct Config {
    pub obs: ObsSettings,
    pub prefs: Prefs,
    /// First-run setup finished (or skipped).
    pub onboarded: bool,
    pub text_sources: Vec<TextBinding>,
    pub window: Option<Window>,
    /// What this version doesn't use is kept as it was.
    rest: Map<String, Value>,
}

impl Default for Config {
    fn default() -> Config {
        Config::parse("")
    }
}

impl Config {
    /// Anything missing or wrong takes its default, one setting at a time.
    pub fn parse(raw: &str) -> Config {
        let mut rest = serde_json::from_str::<Map<String, Value>>(raw).unwrap_or_default();
        let mut take = |key: &str| rest.remove(key).unwrap_or_default();
        let (obs, p) = (take("obs"), take("prefs"));
        let (onboarded, text_sources, window) = (take("onboarded") == true, normalize_bindings(&take("textSources")), take("window"));

        let on = |key: &str, default: bool| p[key].as_bool().unwrap_or(default);
        let text = |key: &str, max: usize, default: &str| p[key].as_str().unwrap_or(default).chars().take(max).collect::<String>();
        let locale = p["locale"].as_str().and_then(Locale::from_tag);
        Config {
            obs: ObsSettings {
                manual: obs["mode"] == "manual",
                host: obs["host"].as_str().filter(|h| !h.is_empty()).unwrap_or("127.0.0.1").to_owned(),
                port: obs["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(4455),
                password: Secret { stored: obs["password"].as_str().unwrap_or("").to_owned(), encrypted: obs["encrypted"] == true },
            },
            prefs: Prefs {
                // A plain GNOME has no tray: closing would "lose" the app.
                close_to_tray: on("closeToTray", !cfg!(target_os = "linux")),
                open_obs_on_launch: on("openObsOnLaunch", false),
                clip_enabled: on("clipEnabled", true),
                clip_hotkey: text("clipHotkey", 100, "CommandOrControl+Alt+C"),
                clip_seconds: p["clipSeconds"].as_f64().map(|s| s.round() as u32),
                control_hotkeys: normalize_control_hotkeys(&p["controlHotkeys"]),
                auto_highlights: one_of(&p["autoHighlights"]),
                lol_detect: on("lolDetect", true),
                cs2_detect: on("cs2Detect", true),
                auto_update: on("autoUpdate", true),
                clip_upload_mode: one_of(&p["clipUploadMode"]).unwrap_or_default(),
                clip_quality: one_of(&p["clipQuality"]).unwrap_or_default(),
                clip_visibility: one_of(&p["clipVisibility"]).unwrap_or_default(),
                clip_title: text("clipTitle", 100, CLIP_TITLE_DEFAULT),
                clip_announce: on("clipAnnounce", true),
                clip_announce_text: text("clipAnnounceText", 200, ""),
                game_highlights: on("gameHighlights", true),
                game_highlights_dir: text("gameHighlightsDir", 500, ""),
                engine: one_of(&p["engine"]).unwrap_or_default(),
                studio_access: on("studioAccess", false),
                locale: LocalePrefs { locale, pending: locale.is_some() && on("localePending", false) },
            },
            onboarded,
            text_sources,
            window: one_of::<Window>(&window).filter(|w| w.width >= 900.0 && w.height >= 600.0),
            rest,
        }
    }

    /// What other parts of the app keep here, as they wrote it.
    pub fn extra(&self, key: &str) -> Value {
        self.rest.get(key).cloned().unwrap_or_default()
    }
    pub fn set_extra(&mut self, key: &str, value: Value) {
        self.rest.insert(key.into(), value);
    }

    pub fn to_json(&self) -> String {
        let p = &self.prefs;
        let mut all = self.rest.clone();
        all.insert(
            "obs".into(),
            json!({
                "mode": if self.obs.manual { "manual" } else { "auto" },
                "host": self.obs.host,
                "port": self.obs.port,
                "password": self.obs.password.stored,
                "encrypted": self.obs.password.encrypted,
            }),
        );
        all.insert(
            "prefs".into(),
            json!({
                "closeToTray": p.close_to_tray,
                "openObsOnLaunch": p.open_obs_on_launch,
                "clipEnabled": p.clip_enabled,
                "clipHotkey": p.clip_hotkey,
                "clipSeconds": p.clip_seconds,
                "controlHotkeys": p.control_hotkeys.iter().map(|(k, v)| ((*k).to_owned(), v.clone().into())).collect::<Map<_, _>>(),
                "autoHighlights": p.auto_highlights.map_or(json!("off"), |s| json!(s)),
                "lolDetect": p.lol_detect,
                "cs2Detect": p.cs2_detect,
                "autoUpdate": p.auto_update,
                "clipUploadMode": p.clip_upload_mode,
                "clipQuality": p.clip_quality,
                "clipVisibility": p.clip_visibility,
                "clipTitle": p.clip_title,
                "clipAnnounce": p.clip_announce,
                "clipAnnounceText": p.clip_announce_text,
                "gameHighlights": p.game_highlights,
                "gameHighlightsDir": p.game_highlights_dir,
                "engine": p.engine,
                "studioAccess": p.studio_access,
                "locale": p.locale.locale.map(Locale::tag),
                "localePending": p.locale.pending,
            }),
        );
        all.insert("onboarded".into(), self.onboarded.into());
        let bindings = self.text_sources.iter().map(|b| json!({ "id": b.id.to_string(), "source": b.source, "template": b.template }));
        all.insert("textSources".into(), bindings.collect());
        if let Some(w) = self.window {
            all.insert("window".into(), json!(w));
        }
        Value::from(all).to_string()
    }
}

fn one_of<T: DeserializeOwned>(v: &Value) -> Option<T> {
    T::deserialize(v).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_or_broken_file_is_the_defaults() {
        let d = Config::default();
        assert!(d.prefs.clip_enabled && d.prefs.auto_update && !d.onboarded && !d.obs.manual);
        assert_eq!((d.obs.port, d.prefs.clip_title.as_str(), d.prefs.auto_highlights), (4455, CLIP_TITLE_DEFAULT, None));
        for raw in ["{", "[]", r#"{"prefs":5,"obs":"x","window":{"x":1}}"#] {
            assert!(Config::parse(raw) == d, "{raw}");
        }
    }

    #[test]
    fn keeps_every_setting_and_what_it_does_not_know() {
        let raw = json!({
            "obs": { "mode": "manual", "host": "192.168.1.5", "port": 4466, "password": "c2VjcmV0", "encrypted": true },
            "prefs": {
                "closeToTray": false, "openObsOnLaunch": true, "clipEnabled": false, "clipHotkey": "F9", "clipSeconds": 45,
                "controlHotkeys": { "skip": "Ctrl+Alt+S" }, "autoHighlights": "high", "lolDetect": false, "cs2Detect": false, "autoUpdate": false,
                "clipUploadMode": "after_stream", "clipQuality": "720p", "clipVisibility": "unlisted", "clipTitle": "T", "clipAnnounce": false,
                "clipAnnounceText": "mira {link}", "gameHighlights": false, "gameHighlightsDir": "D:\\H", "engine": "studio", "studioAccess": true,
                "locale": "pt-BR", "localePending": true,
            },
            "onboarded": true,
            "textSources": [{ "id": "latest_sub", "source": "Sub", "template": "{name}" }],
            "window": { "x": 10.0, "y": 20.0, "width": 1200.0, "height": 800.0, "maximized": true },
            "studio": { "fps": 60 },
            "studioKeys": [{ "id": "k" }],
        });
        let c = Config::parse(&raw.to_string());
        assert_eq!((c.prefs.clip_quality.max_height(), c.prefs.auto_highlights), (Some(720), Some(Sensitivity::High)));
        assert_eq!(serde_json::from_str::<Value>(&c.to_json()).unwrap(), raw);
    }

    #[test]
    fn a_window_too_small_to_use_is_forgotten() {
        assert_eq!(Config::parse(r#"{"window":{"x":0,"y":0,"width":200,"height":100}}"#).window, None);
    }
}
