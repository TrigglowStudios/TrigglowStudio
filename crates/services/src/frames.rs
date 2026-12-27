//! What the app's own pages framed in the panel (add an overlay to OBS, clips, OBS texts, docks) can ask of it. The
//! names and shapes are the ones `assets/*.js` use.
use crate::app::{CLIP_MIN_SECONDS, Event, LengthStatus, Studio};
use crate::clips::{Failure, Phase};
use crate::obs::{Installed, ObsError};
use serde_json::{Value, json};
use std::time::Duration;
use studio_core::config::Config;
use studio_core::game_highlights::default_highlights_dir;
use studio_core::obs_detect::{LinkState, ObsHint, is_obs_running, obs_config_dir};
use studio_core::obs_docks::{DockAction, DockPresence, DockToWrite, UnreadableDocks, trigglow_docks_in, with_browser_dock, with_legacy_dock_replaced, with_trigglow_docks};
use studio_core::obs_fix::{close_obs, find_obs, launch_obs, window_ini, write_atomic};
use studio_core::obs_stream::valid_stream_setup;
use studio_core::private_voice::private_voice_url;
use studio_core::text_sources::{BindingId, TextStatus, clean_source_name, is_valid_template};
use studio_core::trust::{DockKind, dock_kind_of};

/// The settings of the clip card; the rest are the app's own business.
const PREFS: [&str; 11] = [
    "clipEnabled",
    "clipHotkey",
    "autoHighlights",
    "clipUploadMode",
    "clipQuality",
    "clipVisibility",
    "clipTitle",
    "clipAnnounce",
    "clipAnnounceText",
    "gameHighlights",
    "gameHighlightsDir",
];

impl Studio {
    /// The error is a name the page has a text for, or none it knows.
    pub async fn frame_ask(&self, op: &str, arg: Value) -> Result<Value, String> {
        let text = |key: &str| arg[key].as_str().unwrap_or("");
        let done = match op {
            "getState" => self.frame_state().await,
            "obsScenes" => {
                let (scenes, current) = self.obs_scenes().await.map_err(|e| e.to_string())?;
                json!({ "scenes": scenes, "current": current })
            }
            "obsInstall" => match self.install_overlay(text("scene"), text("name"), text("url")).await.map_err(|e| e.to_string())? {
                Installed::Created => json!("created"),
                Installed::Updated => json!("updated"),
                Installed::Added => json!("added"),
                Installed::Unchanged => json!("unchanged"),
            },
            "setPrefs" => {
                if let Some(seconds) = arg["clipSeconds"].as_u64() {
                    self.set_clip_seconds(seconds.min(3600) as u32).await;
                }
                self.set_clip_prefs(&arg);
                self.frame_state().await
            }
            "clipNow" => {
                self.clip(false).await;
                Value::Null
            }
            "replayFix" => json!(self.fix_replay(arg == true).await),
            "hotkeyCapture" => {
                self.event(Event::Capture(arg == true));
                Value::Null
            }
            "nav" => {
                match arg.as_str() {
                    Some("settings") => self.event(Event::Settings),
                    Some("billing") => self.event(Event::Page("/app/settings?tab=billing".into())),
                    _ => return Err("unknown page".into()),
                }
                Value::Null
            }
            "textAdd" | "textCreate" | "textRemove" | "textUpdate" => {
                let id = arg.as_str().or(arg["id"].as_str()).and_then(BindingId::parse).ok_or("unknown text")?;
                match op {
                    "textAdd" => self.add_text(id).await,
                    "textCreate" => self.create_text(&id).await,
                    "textRemove" => self.remove_text(&id),
                    _ => self.update_text(&id, clean_source_name(text("source")), arg["template"].as_str().filter(|t| is_valid_template(t)).map(str::to_owned)).await,
                }
                self.frame_state().await
            }
            "obsDockInstall" => self.install_dock(&arg).await,
            "obsDocksStatus" => docks_status().await,
            "obsDocksInstall" => self.install_docks(&arg).await,
            "obsStreamSetup" => match valid_stream_setup(text("server"), text("key")) {
                None => json!({ "status": "invalid" }),
                Some((server, key)) => json!({ "status": match self.obs().set_custom_stream_service(&server, &key).await {
                    Ok(true) => "ok",
                    Ok(false) => "streaming",
                    Err(e) => failure(&e, &[]),
                } }),
            },
            "obsVideoFit" => self.fit_video(&arg).await,
            "obsPrivateVoice" => match private_voice_url(text("url"), self.trust()) {
                None => json!({ "status": "invalid" }),
                Some(url) => json!({ "status": match self.obs().install_private_voice(&url).await {
                    Ok(()) => "ok",
                    Err(e) => failure(&e, &["no_browser_source", "name_taken", "no_scene"]),
                } }),
            },
            "clipToastUrl" => json!(self.clip_toast_url()),
            _ => return Err("unknown request".into()),
        };
        Ok(done)
    }

    /// Checked like the ones in the file.
    fn set_clip_prefs(&self, arg: &Value) {
        let Some(new) = arg.as_object().filter(|new| new.keys().any(|k| PREFS.contains(&k.as_str()))) else { return };
        self.set_prefs(|p| {
            let mut config = Config::default();
            config.prefs = p.clone();
            let mut all: Value = serde_json::from_str(&config.to_json()).unwrap_or_default();
            for (key, value) in new.iter().filter(|(k, _)| PREFS.contains(&k.as_str())) {
                all["prefs"][key] = value.clone();
            }
            *p = Config::parse(&all.to_string()).prefs;
        });
    }

    async fn frame_state(&self) -> Value {
        let s = self.state();
        let deferred = self.deferred_clips().await;
        let link = match s.obs.link {
            LinkState::Connected => "connected",
            LinkState::Connecting => "connecting",
            LinkState::Disconnected => "disconnected",
            LinkState::Error => "error",
        };
        let hint = match s.hint {
            ObsHint::Connected => "connected",
            ObsHint::Checking => "checking",
            ObsHint::NotRunning => "not_running",
            ObsHint::ServerDisabled => "server_disabled",
            ObsHint::AuthFailed => "auth_failed",
            ObsHint::Unreachable => "unreachable",
        };
        let failed = |why: Failure, detail: &str| ("failed", json!(why), detail.to_owned());
        let (phase, reason, detail) = match &s.clip.phase {
            Phase::Idle => ("idle", Value::Null, String::new()),
            Phase::Saving => ("saving", Value::Null, String::new()),
            Phase::Compressing => ("compressing", Value::Null, String::new()),
            Phase::Uploading => ("uploading", Value::Null, String::new()),
            Phase::Deferred => ("deferred", Value::Null, String::new()),
            Phase::Done => ("done", Value::Null, String::new()),
            Phase::Dropped => failed(Failure::UploadFailed, ""),
            Phase::Failed { why, detail, .. } => failed(*why, detail),
        };
        let p = &s.prefs;
        let status = |s| match s {
            TextStatus::Ok => "ok",
            TextStatus::Missing => "missing",
            TextStatus::NoData => "nodata",
            TextStatus::Offline => "offline",
            TextStatus::Error => "error",
        };
        let bindings: Vec<_> = s
            .texts
            .iter()
            .map(|t| json!({ "id": t.binding.id.to_string(), "source": t.binding.source, "template": t.binding.template, "label": t.title, "status": status(t.status), "value": t.value }))
            .collect();
        let available: Vec<_> = s.more_texts.iter().map(|(id, title)| json!({ "id": id.to_string(), "label": title })).collect();
        json!({
            "locale": s.locale.tag(),
            "obs": { "state": link, "hint": hint },
            "clip": {
                "enabled": p.clip_enabled,
                "autoHighlights": p.auto_highlights.map_or(json!("off"), |v| json!(v)),
                "uploadMode": p.clip_upload_mode,
                "quality": p.clip_quality,
                "visibility": p.clip_visibility,
                "title": p.clip_title,
                "announce": p.clip_announce,
                "announceText": p.clip_announce_text,
                "gameHighlights": p.game_highlights,
                "gameHighlightsDir": p.game_highlights_dir,
                "gameHighlightsDefaultDir": default_highlights_dir().to_string_lossy(),
                "deferredCount": deferred,
                "hotkey": p.clip_hotkey,
                "hotkeyStatus": s.clip_key,
                "replayActive": s.obs.replay_active,
                "busy": matches!(phase, "saving" | "compressing"),
                "progress": { "phase": phase, "reason": reason, "detail": detail, "title": s.clip.title, "seq": s.clip.seq },
                "seconds": s.obs.replay_seconds.or(p.clip_seconds),
                "minSeconds": CLIP_MIN_SECONDS,
                "maxSeconds": s.limits.max_seconds,
                "freeMaxSeconds": s.limits.free_seconds,
                "plusMaxSeconds": s.limits.plus_seconds,
                "isPlus": s.limits.plan.as_deref() == Some("plus"),
                "lengthStatus": s.length.map(|l| match l {
                    LengthStatus::Applied => "applied",
                    LengthStatus::Pending => "pending",
                    LengthStatus::Failed => "failed",
                }),
            },
            "text": { "bindings": bindings, "available": available },
        })
    }

    async fn fit_video(&self, arg: &Value) -> Value {
        let number = |key: &str, from: u64, to: u64| arg[key].as_u64().filter(|n| (from..=to).contains(n)).map(|n| n as u32);
        let (Some(lines), Some(fps)) = (number("maxLines", 240, 4320), number("maxFps", 10, 240)) else { return json!({ "status": "invalid" }) };
        match self.obs().fit_video_to_plan(lines, fps).await {
            Ok(None) => json!({ "status": "unchanged" }),
            Ok(Some(v)) => json!({ "status": "ok", "video": { "outputWidth": v.width, "outputHeight": v.height, "fpsNumerator": v.fps_num, "fpsDenominator": v.fps_den } }),
            Err(e) => json!({ "status": failure(&e, &["busy"]) }),
        }
    }

    // ---- Docks

    /// Only addresses of our docks, written as parsed and never as the page sent them.
    fn dock_url(&self, raw: &Value) -> Option<(DockKind, String)> {
        let url = url::Url::parse(raw.as_str().filter(|u| self.trust().is_dock_url(u))?).ok()?.to_string();
        Some((dock_kind_of(&url)?, url))
    }

    async fn install_dock(&self, arg: &Value) -> Value {
        let Some((kind, url)) = self.dock_url(&arg["url"]) else { return json!({ "status": "invalid_url" }) };
        let replaces = arg["replaceLegacy"].as_str();
        if replaces.is_some_and(|k| k != kind_name(kind)) {
            return json!({ "status": "invalid_url" });
        }
        let (title, hash) = (dock_title(&arg["title"], "Trigglow Chat"), credential_hash(arg));
        let swap = replaces.is_some();
        let change = move |raw: Option<&str>| {
            if swap { with_legacy_dock_replaced(raw, &title, &url, kind, hash.as_deref()) } else { Ok((with_browser_dock(raw, &title, &url)?, false)) }
        };
        let (status, replaced) = self.write_docks(arg["confirmRestart"] == true, change).await;
        json!({ "status": status, "replaced": replaced })
    }

    async fn install_docks(&self, arg: &Value) -> Value {
        let mut docks: Vec<DockToWrite> = Vec::new();
        for raw in arg["docks"].as_array().into_iter().flatten() {
            let dock = self.dock_url(&raw["url"]).filter(|(kind, _)| raw["kind"] == kind_name(*kind) && docks.iter().all(|d| d.kind != *kind));
            let Some((kind, url)) = dock else { return json!({ "status": "invalid_url" }) };
            let title = dock_title(&raw["title"], if kind == DockKind::Chat { "Trigglow Chat" } else { "Trigglow Activity" });
            docks.push(DockToWrite { kind, title, url, replaces: credential_hash(raw) });
        }
        if docks.is_empty() {
            return json!({ "status": "invalid_url" });
        }
        let (status, results) = self.write_docks(arg["confirmRestart"] == true, move |raw| with_trigglow_docks(raw, &docks)).await;
        let action = |a| match a {
            DockAction::Added => "added",
            DockAction::Replaced => "replaced",
            DockAction::Kept => "kept",
        };
        let results = results.map(|r| r.into_iter().map(|(kind, a)| json!({ "kind": kind_name(kind), "action": action(a) })).collect::<Vec<_>>());
        json!({ "status": status, "results": results })
    }

    /// OBS writes that file when it closes, over whatever is there: with OBS open it only stays if OBS closes first,
    /// which the streamer has to accept (`restart`).
    async fn write_docks<T: Send + 'static>(
        &self,
        restart: bool,
        change: impl FnOnce(Option<&str>) -> Result<(String, T), UnreadableDocks> + Send + 'static,
    ) -> (&'static str, Option<T>) {
        let write = move || {
            let file = window_ini(&obs_config_dir());
            let raw = match std::fs::read_to_string(&file) {
                Ok(raw) => Some(raw),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Err("write_failed"), // there is something we can't read: not ours to replace
            };
            if raw.is_none() && !file.parent().is_some_and(|dir| dir.exists()) {
                return Err("no_obs_found");
            }
            let (ini, done) = change(raw.as_deref()).map_err(|_| "write_failed")?;
            write_atomic(&file, &ini).map(|()| done).map_err(|_| "write_failed")
        };
        let done = tokio::task::spawn_blocking(move || {
            let as_status = |status, done: Result<T, &'static str>| match done {
                Ok(done) => (status, Some(done)),
                Err(status) => (status, None),
            };
            if is_obs_running() != Some(true) {
                return as_status("installed", write());
            }
            if !restart {
                return as_status("needs_restart", write());
            }
            let Some(obs) = find_obs() else { return ("no_obs_found", None) }; // before closing it
            if !close_obs(Duration::from_secs(15)) {
                return ("close_failed", None);
            }
            let done = write();
            let _ = launch_obs(&obs, &[]); // it comes back even if nothing could be written
            as_status("restarted", done)
        });
        let done = done.await.unwrap_or(("write_failed", None));
        self.obs().retry_now();
        done
    }
}

/// What went wrong, if the page has a text for it.
fn failure(e: &ObsError, known: &[&'static str]) -> &'static str {
    match e {
        ObsError::NotConnected => "obs_not_connected",
        ObsError::Failed(name) if known.contains(name) => name,
        _ => "failed",
    }
}

fn kind_name(kind: DockKind) -> &'static str {
    if kind == DockKind::Chat { "chat" } else { "activity" }
}

/// Shown as the dock's name in OBS: printable and short.
fn dock_title(raw: &Value, default: &str) -> String {
    let title: String = raw.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    let title: String = title.trim().chars().take(60).collect();
    if title.is_empty() { default.to_owned() } else { title }
}

fn credential_hash(raw: &Value) -> Option<String> {
    raw["replaceCredentialHash"].as_str().filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).map(str::to_owned)
}

/// Only whether they are there: never an address or a credential.
async fn docks_status() -> Value {
    let found = tokio::task::spawn_blocking(|| {
        let file = window_ini(&obs_config_dir());
        file.parent().is_some_and(|dir| dir.exists()).then(|| (trigglow_docks_in(std::fs::read_to_string(&file).ok().as_deref()), is_obs_running() == Some(true)))
    });
    let Ok(Some(((activity, chat), running))) = found.await else { return json!({ "status": "no_obs_found" }) };
    let of = |p: DockPresence| json!({ "linked": p.linked, "legacy": p.legacy });
    json!({ "status": "ok", "docks": { "activity": of(activity), "chat": of(chat) }, "running": running })
}
