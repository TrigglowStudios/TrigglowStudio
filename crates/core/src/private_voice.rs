//! "Read aloud only for me": the voice-only overlay (`/overlay/<id>?voice=only`) becomes a browser source in every scene,
//! with its audio through OBS and "Monitor only": the streamer hears it and it never reaches the stream or recording.
use crate::trust::Trust;
use serde_json::{Value, json};
use url::Url;

pub const PRIVATE_VOICE_SOURCE: &str = "Trigglow Private Voice";
/// obs-websocket's monitor type that keeps a source out of every output.
pub const MONITOR_ONLY: &str = "OBS_MONITORING_TYPE_MONITOR_ONLY";

/// The settings that make the source private: its audio goes through OBS (so monitoring applies) and keeps running.
pub fn private_voice_settings() -> Value {
    json!({ "reroute_audio": true, "shutdown": false, "restart_when_active": false })
}

/// Only our own voice-only overlay, exactly: `<trusted origin>/overlay/<id>?voice=only`, no credentials or hash.
pub fn private_voice_url(raw: &str, trust: Trust) -> Option<String> {
    if raw.len() > 500 || !trust.trusts(raw) {
        return None;
    }
    let u = Url::parse(raw).ok()?;
    let id = u.path().strip_prefix("/overlay/")?;
    let id_ok = (1..=64).contains(&id.len()) && crate::is_token(id, "", id.len());
    let ok = id_ok && u.query() == Some("voice=only") && u.username().is_empty() && u.password().is_none() && u.fragment().is_none_or(str::is_empty);
    ok.then(|| u.to_string())
}

/// Whether a browser source's settings already keep it private.
pub fn private_voice_settings_ok(settings: &Value) -> bool {
    settings["reroute_audio"] == true && settings["shutdown"] != true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_our_voice_only_overlay() {
        for ok in ["https://www.trigglow.com/overlay/abc123?voice=only", "https://trigglow.com/overlay/a_b-c?voice=only"] {
            assert_eq!(private_voice_url(ok, Trust::default()).as_deref(), Some(ok));
        }
        for bad in [
            "https://www.trigglow.com/overlay/abc123",
            "https://www.trigglow.com/overlay/abc123?voice=only&x=1",
            "https://www.trigglow.com/overlay/abc123/chat?voice=only",
            "https://www.trigglow.com/overlay/?voice=only",
            "https://www.trigglow.com/dock/chat?voice=only",
            "https://evil.example/overlay/abc123?voice=only",
            "https://u:p@www.trigglow.com/overlay/abc123?voice=only",
            "https://www.trigglow.com/overlay/abc123?voice=only#x",
        ] {
            assert_eq!(private_voice_url(bad, Trust::default()), None, "{bad}");
        }
    }

    #[test]
    fn needs_obs_to_control_the_audio() {
        assert!(private_voice_settings_ok(&private_voice_settings()));
        assert!(private_voice_settings_ok(&json!({ "reroute_audio": true })));
        assert!(!private_voice_settings_ok(&json!({})));
        assert!(!private_voice_settings_ok(&json!({ "reroute_audio": true, "shutdown": true })));
    }
}
