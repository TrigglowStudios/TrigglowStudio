//! What happens in OBS, as automations understand it.
use serde::Serialize;
use serde_json::Value;

/// The message the API expects (`desktop:event`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ObsEvent {
    pub metric: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
}

/// Turns a raw obs-websocket event into an automation event (None: not interesting).
pub fn map_obs_event(name: &str, data: &Value) -> Option<ObsEvent> {
    let text = |key: &str| data.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    let state = data.get("outputState").and_then(Value::as_str).and_then(|s| s.strip_prefix("OBS_WEBSOCKET_OUTPUT_"));
    let plain = |metric| Some(ObsEvent { metric, scene: None, input: None });
    match (name, state) {
        ("CurrentProgramSceneChanged", _) => Some(ObsEvent { metric: "obs_scene_changed", scene: Some(text("sceneName")?), input: None }),
        ("StreamStateChanged", Some("STARTED")) => plain("obs_stream_started"),
        ("StreamStateChanged", Some("STOPPED")) => plain("obs_stream_stopped"),
        ("StreamStateChanged", Some("RECONNECTING")) => plain("obs_stream_reconnecting"),
        ("RecordStateChanged", Some("STARTED")) => plain("obs_recording_started"),
        ("RecordStateChanged", Some("STOPPED")) => plain("obs_recording_stopped"),
        ("InputMuteStateChanged", _) => {
            let muted = data.get("inputMuted")?.as_bool()?;
            Some(ObsEvent { metric: if muted { "obs_input_muted" } else { "obs_input_unmuted" }, scene: None, input: Some(text("inputName")?) })
        }
        ("ReplayBufferSaved", _) => plain("obs_replay_saved"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn as_json(name: &str, data: Value) -> Value {
        serde_json::to_value(map_obs_event(name, &data)).unwrap()
    }

    #[test]
    fn maps_obs_events_to_automation_events() {
        assert_eq!(as_json("CurrentProgramSceneChanged", json!({ "sceneName": "Gameplay" })), json!({ "metric": "obs_scene_changed", "scene": "Gameplay" }));
        assert_eq!(as_json("StreamStateChanged", json!({ "outputActive": true, "outputState": "OBS_WEBSOCKET_OUTPUT_STARTED" })), json!({ "metric": "obs_stream_started" }));
        assert_eq!(as_json("StreamStateChanged", json!({ "outputState": "OBS_WEBSOCKET_OUTPUT_STOPPED" })), json!({ "metric": "obs_stream_stopped" }));
        assert_eq!(as_json("StreamStateChanged", json!({ "outputState": "OBS_WEBSOCKET_OUTPUT_RECONNECTING" })), json!({ "metric": "obs_stream_reconnecting" }));
        assert_eq!(as_json("RecordStateChanged", json!({ "outputState": "OBS_WEBSOCKET_OUTPUT_STARTED" })), json!({ "metric": "obs_recording_started" }));
        assert_eq!(as_json("ReplayBufferSaved", json!({ "savedReplayPath": "C:/x.mkv" })), json!({ "metric": "obs_replay_saved" }));
        assert_eq!(as_json("InputMuteStateChanged", json!({ "inputName": "Mic", "inputMuted": true })), json!({ "metric": "obs_input_muted", "input": "Mic" }));
        assert_eq!(as_json("InputMuteStateChanged", json!({ "inputName": "Mic", "inputMuted": false })), json!({ "metric": "obs_input_unmuted", "input": "Mic" }));
    }

    #[test]
    fn ignores_transitional_states_and_unrelated_events() {
        for (name, data) in [
            ("StreamStateChanged", json!({ "outputState": "OBS_WEBSOCKET_OUTPUT_STARTING" })),
            ("RecordStateChanged", json!({ "outputState": "OBS_WEBSOCKET_OUTPUT_STOPPING" })),
            ("InputVolumeChanged", json!({})),
            ("CurrentProgramSceneChanged", json!({})),
            ("InputMuteStateChanged", json!({ "inputName": "Mic" })),
        ] {
            assert_eq!(map_obs_event(name, &data), None, "{name}");
        }
    }
}
