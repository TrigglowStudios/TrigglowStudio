//! What the server may ask the app to do in OBS (automations, Stream Deck). Everything is checked again here: the app
//! never does anything it doesn't recognise.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum DesktopAction {
    SwitchScene(String),
    SetSourceVisible {
        scene: String,
        source: String,
        visible: bool,
    },
    Recording(bool),
    Streaming(bool),
    /// Only saves OBS's replay; `ClipReplay` also makes the clip.
    SaveReplay,
    ClipReplay,
    SetInputMuted {
        input: String,
        muted: bool,
    },
    SetFilterEnabled {
        source: String,
        filter: String,
        enabled: bool,
    },
    SetText {
        source: String,
        text: String,
    },
    TriggerHotkey(String),
    SetVolume {
        input: String,
        db: f64,
    },
}

impl DesktopAction {
    pub fn parse(a: &Value) -> Option<DesktopAction> {
        let name = |key: &str| a[key].as_str().filter(|s| !s.is_empty() && crate::len16(s) <= 200).map(str::to_owned);
        let flag = |key: &str| a[key].as_bool();
        let start = || match a["op"].as_str()? {
            "start" => Some(true),
            "stop" => Some(false),
            _ => None,
        };
        Some(match a["type"].as_str()? {
            "obs_switch_scene" => Self::SwitchScene(name("scene")?),
            "obs_set_source_visible" => Self::SetSourceVisible { scene: name("scene")?, source: name("source")?, visible: flag("visible")? },
            "obs_recording" => Self::Recording(start()?),
            "obs_streaming" => Self::Streaming(start()?),
            "obs_save_replay" => Self::SaveReplay,
            "clip_replay" => Self::ClipReplay,
            "obs_set_input_muted" => Self::SetInputMuted { input: name("input")?, muted: flag("muted")? },
            "obs_set_filter_enabled" => Self::SetFilterEnabled { source: name("source")?, filter: name("filter")?, enabled: flag("enabled")? },
            "obs_set_text" => Self::SetText { source: name("source")?, text: a["text"].as_str().filter(|t| crate::len16(t) <= 500)?.to_owned() },
            "obs_trigger_hotkey" => Self::TriggerHotkey(name("name")?),
            "obs_set_volume" => Self::SetVolume { input: name("input")?, db: a["db"].as_f64().filter(|db| (-100.0..=0.0).contains(db))? },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn takes_only_what_it_knows() {
        let parse = |v: Value| DesktopAction::parse(&v);
        assert_eq!(parse(json!({ "type": "obs_switch_scene", "scene": "Game" })), Some(DesktopAction::SwitchScene("Game".into())));
        assert_eq!(parse(json!({ "type": "obs_streaming", "op": "stop" })), Some(DesktopAction::Streaming(false)));
        assert_eq!(parse(json!({ "type": "obs_set_volume", "input": "Mic", "db": -12 })), Some(DesktopAction::SetVolume { input: "Mic".into(), db: -12.0 }));
        assert_eq!(parse(json!({ "type": "obs_set_text", "source": "T", "text": "" })), Some(DesktopAction::SetText { source: "T".into(), text: String::new() }));
        for bad in [
            json!(null),
            json!({ "type": "run", "cmd": "x" }),
            json!({ "type": "obs_switch_scene" }),
            json!({ "type": "obs_switch_scene", "scene": "x".repeat(201) }),
            json!({ "type": "obs_recording", "op": "toggle" }),
            json!({ "type": "obs_set_volume", "input": "Mic", "db": 6 }),
            json!({ "type": "obs_set_input_muted", "input": "Mic", "muted": "yes" }),
            json!({ "type": "obs_set_text", "source": "T", "text": "x".repeat(501) }),
        ] {
            assert_eq!(parse(bad.clone()), None, "{bad}");
        }
    }
}
