//! The streamer's OBS over obs-websocket v5
//! (https://github.com/obsproject/obs-websocket/blob/master/docs/generated/protocol.md): one connection kept alive,
//! what happens in OBS, and everything Trigglow does there.
use crate::clips::Failure;
use crate::own::{self, Done, Job, Seat};
use crate::ws::{self, Incoming};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use studio_core::desktop_action::DesktopAction;
use studio_core::obs_detect::{LinkState, WebsocketConfig};
use studio_core::obs_events::{ObsEvent, map_obs_event};
use studio_core::obs_stream::{VideoSettings, fit_video};
use studio_core::overlay_layout::{Placement, is_legacy_source, scale_placement};
use studio_core::private_voice::{MONITOR_ONLY, PRIVATE_VOICE_SOURCE, private_voice_settings, private_voice_settings_ok};
use studio_core::studio::scenes::Overlay;
use studio_core::text_sources::TextStatus;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, broadcast, oneshot, watch};
use tokio::time::{sleep, timeout};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObsError {
    NotConnected,
    Timeout,
    /// OBS said no: obs-websocket's status code and its comment.
    Refused(u64, String),
    /// Something of ours, by name (`no_browser_source`, `name_taken`…).
    Failed(&'static str),
}

const NOT_FOUND: u64 = 600;
const ALREADY_EXISTS: u64 = 601;
/// An OBS without obs-browser (some distro packages).
const INVALID_INPUT_KIND: u64 = 605;

impl std::fmt::Display for ObsError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ObsError::NotConnected => f.write_str("OBS not connected"),
            ObsError::Timeout => f.write_str("timeout"),
            ObsError::Refused(code, why) => write!(f, "OBS {code}: {why}"),
            ObsError::Failed(what) => f.write_str(what),
        }
    }
}
impl std::error::Error for ObsError {}

type Answer = Result<Value, ObsError>;
type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Answer>>>>;

/// Every ordinary event; the audio meters come ~50 times a second and are asked for apart.
const EVENTS_ALL: u32 = 0x7ff;
const EVENTS_METERS: u32 = 1 << 16;

/// Where OBS listens.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub password: Option<String>,
}

impl Target {
    /// The OBS on this PC, by its own settings.
    pub fn local(cfg: WebsocketConfig) -> Target {
        Target { host: "127.0.0.1".into(), port: cfg.port.unwrap_or(4455), password: cfg.password }
    }
}

/// One identified connection.
struct Client {
    out: UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
}

fn auth_answer(password: &str, salt: &str, challenge: &str) -> String {
    let secret = BASE64.encode(Sha256::digest(format!("{password}{salt}")));
    BASE64.encode(Sha256::digest(format!("{secret}{challenge}")))
}

impl Client {
    async fn connect(to: &Target) -> Result<(Client, UnboundedReceiver<(String, Value)>), String> {
        let (out, mut inbox) = ws::open(&format!("ws://{}:{}", to.host, to.port)).await?;
        let mut hello = async || match timeout(Duration::from_secs(10), inbox.recv()).await {
            Ok(Some(Incoming::Text(t))) => serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()),
            Ok(Some(Incoming::Closed(4009, _))) => Err("authentication failed".to_owned()),
            Ok(Some(Incoming::Closed(code, why))) => Err(format!("closed by OBS: {code} {why}")),
            Ok(None) => Err("closed by OBS".to_owned()),
            Err(_) => Err("timeout".to_owned()),
        };
        let first = hello().await?;
        let mut identify = json!({ "rpcVersion": 1, "eventSubscriptions": EVENTS_ALL });
        if let (Some(salt), Some(challenge)) = (first["d"]["authentication"]["salt"].as_str(), first["d"]["authentication"]["challenge"].as_str()) {
            identify["authentication"] = auth_answer(to.password.as_deref().unwrap_or(""), salt, challenge).into();
        }
        out.send(json!({ "op": 1, "d": identify }).to_string()).map_err(|e| e.to_string())?;
        if hello().await?["op"] != 2 {
            return Err("unexpected answer from OBS".into());
        }

        let pending = Pending::default();
        let (events, happened) = unbounded_channel();
        let waiting = pending.clone();
        tokio::spawn(async move {
            while let Some(Incoming::Text(text)) = inbox.recv().await {
                let Ok(mut msg) = serde_json::from_str::<Value>(&text) else { continue };
                let mut d = msg["d"].take();
                match msg["op"].as_u64() {
                    Some(5) => {
                        let name = d["eventType"].as_str().unwrap_or("").to_owned();
                        if events.send((name, d["eventData"].take())).is_err() {
                            break;
                        }
                    }
                    Some(7) => {
                        let Some(ask) = d["requestId"].as_str().and_then(|id| waiting.lock().unwrap().remove(id)) else { continue };
                        let status = &d["requestStatus"];
                        let answer = if status["result"] == true {
                            Ok(d["responseData"].take())
                        } else {
                            Err(ObsError::Refused(status["code"].as_u64().unwrap_or(0), status["comment"].as_str().unwrap_or("").to_owned()))
                        };
                        let _ = ask.send(answer);
                    }
                    _ => {}
                }
            }
            waiting.lock().unwrap().clear(); // whoever still waits hears "not connected"
        });
        Ok((Client { out, pending, next: AtomicU64::new(0) }, happened))
    }

    async fn call(&self, request: &str, data: Value) -> Answer {
        let id = self.next.fetch_add(1, Relaxed).to_string();
        let (answer, answered) = oneshot::channel();
        self.pending.lock().unwrap().insert(id.clone(), answer);
        let msg = json!({ "op": 6, "d": { "requestType": request, "requestId": id, "requestData": data } });
        self.out.send(msg.to_string()).map_err(|_| ObsError::NotConnected)?;
        match timeout(Duration::from_secs(15), answered).await {
            Ok(answer) => answer.unwrap_or(Err(ObsError::NotConnected)),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(ObsError::Timeout)
            }
        }
    }

    fn listen_to_meters(&self, on: bool) {
        let events = if on { EVENTS_ALL | EVENTS_METERS } else { EVENTS_ALL };
        let _ = self.out.send(json!({ "op": 3, "d": { "eventSubscriptions": events } }).to_string());
    }
}

/// What the app shows about OBS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub link: LinkState,
    pub error: Option<String>,
    pub streaming: bool,
    pub recording: bool,
    pub scene: Option<String>,
    /// None while unknown (not connected).
    pub replay_active: Option<bool>,
    /// Length of the Replay Buffer configured in OBS.
    pub replay_seconds: Option<u32>,
}

impl Default for Status {
    fn default() -> Status {
        Status { link: LinkState::Disconnected, error: None, streaming: false, recording: false, scene: None, replay_active: None, replay_seconds: None }
    }
}

impl Status {
    pub fn live(&self) -> bool {
        self.streaming || self.recording
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// For automations.
    Event(ObsEvent),
    /// Level (0–1) of the loudest input, ~50 times a second while live and wanted.
    Audio(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    Created,
    Updated,
    Added,
    Unchanged,
}

const RETRY: Duration = Duration::from_secs(4);
/// While OBS stays closed the wait grows up to this; `retry_now` starts over.
const MAX_RETRY: Duration = Duration::from_secs(30);

struct Inner {
    client: Mutex<Option<Arc<Client>>>,
    status: watch::Sender<Status>,
    saved: broadcast::Sender<PathBuf>,
    wake: Notify,
    restart: Notify,
    want_meters: AtomicBool,
    auto_replay: AtomicBool,
    /// OBS isn't the engine in use: it is left alone.
    resting: AtomicBool,
    /// Who answers instead.
    seat: Mutex<Option<UnboundedSender<(Job, own::Answer)>>>,
    notices: UnboundedSender<Notice>,
}

/// Cheap to clone: every copy drives the same connection.
#[derive(Clone)]
pub struct ObsLink(Arc<Inner>);

impl ObsLink {
    /// Connects and keeps connecting, unless it is `resting`. `target` is asked before every attempt, so a change in OBS's own settings is noticed.
    pub fn start(target: impl Fn() -> Target + Send + Sync + 'static, resting: bool) -> (ObsLink, UnboundedReceiver<Notice>) {
        let (notices, inbox) = unbounded_channel();
        let link = ObsLink(Arc::new(Inner {
            client: Mutex::default(),
            status: watch::Sender::new(Status::default()),
            saved: broadcast::Sender::new(4),
            wake: Notify::new(),
            restart: Notify::new(),
            want_meters: AtomicBool::new(false),
            auto_replay: AtomicBool::new(false),
            resting: AtomicBool::new(resting),
            seat: Mutex::default(),
            notices,
        }));
        tokio::spawn(link.clone().run(target));
        (link, inbox)
    }

    pub fn status(&self) -> watch::Receiver<Status> {
        self.0.status.subscribe()
    }

    /// Try again right now (the user just opened OBS or turned its server on).
    pub fn retry_now(&self) {
        self.0.wake.notify_one();
    }

    /// Leaves this connection, if any, and connects where the settings say now.
    pub fn reconnect(&self) {
        self.0.restart.notify_waiters();
        self.0.wake.notify_one();
    }

    /// Whether the loudness of the inputs is wanted while live.
    pub fn want_meters(&self, on: bool) {
        self.0.want_meters.store(on, Relaxed);
        self.sync_meters();
    }

    /// Whether to start the Replay Buffer ourselves when it is enabled in OBS but idle.
    pub fn auto_start_replay(&self, on: bool) {
        self.0.auto_replay.store(on, Relaxed);
    }

    /// Whether to leave OBS alone.
    pub fn rest(&self, on: bool) {
        if self.0.resting.swap(on, Relaxed) != on {
            self.reconnect();
        }
    }
    /// From now on, whoever has it is the engine.
    pub fn seat(&self) -> Seat {
        let (to, jobs) = unbounded_channel();
        *self.0.seat.lock().unwrap() = Some(to);
        self.rest(true);
        Seat { link: self.clone(), jobs }
    }
    pub(crate) fn leave_seat(&self) {
        *self.0.seat.lock().unwrap() = None;
        self.set_status(Status::default());
    }
    pub(crate) fn seated(&self) -> Option<UnboundedSender<(Job, own::Answer)>> {
        self.0.seat.lock().unwrap().clone()
    }
    pub(crate) fn set_status(&self, now: Status) {
        self.0.status.send_if_modified(|was| *was != now && (*was = now, true).1);
    }
    pub(crate) fn notice(&self, notice: Notice) {
        let _ = self.0.notices.send(notice);
    }
    pub(crate) fn wants_meters(&self) -> bool {
        self.0.want_meters.load(Relaxed) && self.0.status.borrow().live()
    }

    async fn run(self, target: impl Fn() -> Target) {
        let notices = self.0.notices.clone();
        let mut failures = 0;
        while !notices.is_closed() {
            if self.0.resting.load(Relaxed) {
                tokio::select! {
                    () = self.0.wake.notified() => {}
                    () = notices.closed() => {}
                }
                continue;
            }
            let status = Status { link: LinkState::Connecting, error: self.0.status.borrow().error.clone(), ..Status::default() };
            self.0.status.send_replace(status);
            let ended = match Client::connect(&target()).await {
                _ if self.0.resting.load(Relaxed) => continue, // told so meanwhile
                Ok((client, events)) => {
                    failures = 0;
                    *self.0.client.lock().unwrap() = Some(Arc::new(client));
                    self.0.status.send_replace(Status { link: LinkState::Connected, ..Status::default() });
                    let link = self.clone();
                    tokio::spawn(async move { link.look_around().await });
                    tokio::select! {
                        () = self.follow(events, &notices) => {}
                        () = self.0.restart.notified() => {}
                    }
                    *self.0.client.lock().unwrap() = None;
                    Status::default()
                }
                Err(error) => Status { link: LinkState::Error, error: Some(error), ..Status::default() },
            };
            if self.seated().is_none() {
                self.0.status.send_replace(ended);
            }
            let wait = (RETRY * 2u32.pow(failures)).min(MAX_RETRY);
            failures = (failures + 1).min(4);
            tokio::select! {
                () = sleep(wait) => {}
                () = self.0.wake.notified() => failures = 0,
                () = notices.closed() => {}
            }
        }
    }

    /// Everything that happens in OBS until the connection ends.
    async fn follow(&self, mut events: UnboundedReceiver<(String, Value)>, notices: &UnboundedSender<Notice>) {
        while let Some((name, d)) = events.recv().await {
            let on = d["outputActive"].as_bool();
            match name.as_str() {
                "InputVolumeMeters" => {
                    // Per channel: [magnitude, peak, input peak].
                    let channels = d["inputs"].as_array().into_iter().flatten().flat_map(|i| i["inputLevelsMul"].as_array().into_iter().flatten());
                    let peak = channels.filter_map(|c| c[1].as_f64()).fold(0.0, f64::max);
                    let _ = notices.send(Notice::Audio(peak));
                }
                "CurrentProgramSceneChanged" => self.change(|s| s.scene = d["sceneName"].as_str().map(str::to_owned)),
                "StreamStateChanged" => self.change(|s| s.streaming = on.unwrap_or(s.streaming)),
                "RecordStateChanged" => self.change(|s| s.recording = on.unwrap_or(s.recording)),
                "ReplayBufferStateChanged" => self.change(|s| s.replay_active = on),
                "ReplayBufferSaved" => {
                    let _ = self.0.saved.send(d["savedReplayPath"].as_str().unwrap_or("").into());
                }
                // A new scene, or another collection, gets the private voice too.
                "SceneCreated" | "CurrentSceneCollectionChanged" => {
                    let link = self.clone();
                    tokio::spawn(async move { link.ensure_private_voice().await });
                }
                _ => {}
            }
            if let Some(ev) = map_obs_event(&name, &d) {
                let _ = notices.send(Notice::Event(ev));
            }
        }
    }

    fn change(&self, f: impl FnOnce(&mut Status)) {
        let live = self.0.status.borrow().live();
        self.0.status.send_modify(f);
        if self.0.status.borrow().live() != live {
            self.sync_meters();
        }
    }

    fn sync_meters(&self) {
        if let Ok(client) = self.client() {
            client.listen_to_meters(self.0.want_meters.load(Relaxed) && self.0.status.borrow().live());
        }
    }

    fn client(&self) -> Result<Arc<Client>, ObsError> {
        self.0.client.lock().unwrap().clone().ok_or(ObsError::NotConnected)
    }

    async fn call(&self, request: &str, data: Value) -> Answer {
        self.client()?.call(request, data).await
    }

    async fn active(&self, request: &str) -> Result<bool, ObsError> {
        Ok(self.call(request, Value::Null).await?["outputActive"] == true)
    }

    /// What was already going on when we connected; from there the events keep it current.
    async fn look_around(&self) {
        let (stream, record) = tokio::join!(self.active("GetStreamStatus"), self.active("GetRecordStatus"));
        let scene = self.list_scenes().await.ok().map(|(_, current)| current);
        // The replay buffer answers with an error when it isn't enabled in OBS's settings.
        let replay = self.active("GetReplayBufferStatus").await;
        let seconds = self.read_replay_seconds().await;
        self.change(|s| {
            s.streaming |= stream == Ok(true);
            s.recording |= record == Ok(true);
            s.scene = scene.or(s.scene.take());
            s.replay_active = Some(replay == Ok(true));
            s.replay_seconds = seconds;
        });
        // Enabled in OBS but idle (nobody pressed "Start Replay Buffer"): start it so clips just work.
        if replay == Ok(false) && self.0.auto_replay.load(Relaxed) {
            let _ = self.start_replay_buffer().await;
        }
        let _ = self.ensure_private_voice().await;
    }

    // Scenes and sources

    /// Scene names in the order of OBS's Scenes dock, and the one on air.
    pub async fn list_scenes(&self) -> Result<(Vec<String>, String), ObsError> {
        if let Some(own) = self.ask(Job::Scenes).await {
            return match own? {
                Done::Scenes(all, now) => Ok((all, now)),
                _ => Err(ObsError::NotConnected),
            };
        }
        let r = self.call("GetSceneList", Value::Null).await?;
        let name = |v: &Value| v.as_str().unwrap_or("").to_owned();
        // OBS lists them bottom to top.
        Ok((r["scenes"].as_array().into_iter().flatten().rev().map(|s| name(&s["sceneName"])).collect(), name(&r["currentProgramSceneName"])))
    }

    pub async fn switch_scene(&self, scene: &str) -> Result<(), ObsError> {
        self.call("SetCurrentProgramScene", json!({ "sceneName": scene })).await.map(drop)
    }

    async fn item_id(&self, scene: &str, source: &str) -> Result<i64, ObsError> {
        Ok(self.call("GetSceneItemId", json!({ "sceneName": scene, "sourceName": source })).await?["sceneItemId"].as_i64().unwrap_or(0))
    }

    pub async fn set_source_visible(&self, scene: &str, source: &str, visible: bool) -> Result<(), ObsError> {
        let id = self.item_id(scene, source).await?;
        self.call("SetSceneItemEnabled", json!({ "sceneName": scene, "sceneItemId": id, "sceneItemEnabled": visible })).await.map(drop)
    }

    pub async fn set_filter_enabled(&self, source: &str, filter: &str, enabled: bool) -> Result<(), ObsError> {
        self.call("SetSourceFilterEnabled", json!({ "sourceName": source, "filterName": filter, "filterEnabled": enabled })).await.map(drop)
    }

    pub async fn set_input_muted(&self, input: &str, muted: bool) -> Result<(), ObsError> {
        self.call("SetInputMute", json!({ "inputName": input, "inputMuted": muted })).await.map(drop)
    }

    pub async fn set_input_volume(&self, input: &str, db: f64) -> Result<(), ObsError> {
        self.call("SetInputVolume", json!({ "inputName": input, "inputVolumeDb": db })).await.map(drop)
    }

    pub async fn trigger_hotkey(&self, name: &str) -> Result<(), ObsError> {
        self.call("TriggerHotkeyByName", json!({ "hotkeyName": name })).await.map(drop)
    }

    /// The kind and settings of an input; None when no input has that name.
    async fn input(&self, name: &str) -> Result<Option<(String, Value)>, ObsError> {
        match self.call("GetInputSettings", json!({ "inputName": name })).await {
            Ok(mut r) => Ok(Some((r["inputKind"].as_str().unwrap_or("").to_owned(), r["inputSettings"].take()))),
            Err(ObsError::Refused(NOT_FOUND, _)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn merge_settings(&self, name: &str, settings: Value) -> Result<(), ObsError> {
        self.call("SetInputSettings", json!({ "inputName": name, "inputSettings": settings, "overlay": true })).await.map(drop)
    }

    /// Creates an input in a scene; its item's id.
    async fn create_input(&self, scene: &str, name: &str, kind: &str, settings: Value) -> Result<i64, ObsError> {
        let input = json!({ "sceneName": scene, "inputName": name, "inputKind": kind, "inputSettings": settings, "sceneItemEnabled": true });
        Ok(self.call("CreateInput", input).await?["sceneItemId"].as_i64().unwrap_or(0))
    }

    async fn create_browser(&self, scene: &str, name: &str, settings: Value) -> Result<i64, ObsError> {
        self.create_input(scene, name, "browser_source", settings).await.map_err(|e| match e {
            ObsError::Refused(INVALID_INPUT_KIND, _) => ObsError::Failed("no_browser_source"),
            e => e,
        })
    }

    /// Writes into an OBS text source.
    pub async fn set_text(&self, source: &str, text: &str) -> TextStatus {
        if let Some(own) = self.ask(Job::Do(DesktopAction::SetText { source: source.to_owned(), text: text.to_owned() })).await {
            return match own {
                Ok(_) => TextStatus::Ok,
                Err(ObsError::Failed("missing")) => TextStatus::Missing,
                Err(_) => TextStatus::Error,
            };
        }
        match self.merge_settings(source, json!({ "text": text })).await {
            Ok(()) => TextStatus::Ok,
            Err(ObsError::Refused(NOT_FOUND, _)) => TextStatus::Missing,
            Err(_) => TextStatus::Error,
        }
    }

    /// Creates a text source in `scene`, or in the one on air. One that is there already is fine: it just gets filled.
    pub async fn create_text_source(&self, scene: Option<&str>, name: &str, text: &str) -> Result<(), ObsError> {
        if let Some(own) = self.ask(Job::NewText { name: name.to_owned(), text: text.to_owned() }).await {
            return own.map(drop);
        }
        let scene = match scene {
            Some(s) => s.to_owned(),
            None => self.list_scenes().await?.1,
        };
        let kind = if cfg!(windows) { "text_gdiplus_v3" } else { "text_ft2_source_v2" };
        match self.create_input(&scene, name, kind, json!({ "text": text })).await {
            Ok(_) | Err(ObsError::Refused(ALREADY_EXISTS, _)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Adds an overlay as a browser source. It looks the source up by name, so doing it again updates the address (or
    /// adds the same source to another scene) instead of making a second one. `placement` is for a 1920×1080 canvas.
    pub async fn install_browser_source(&self, scene: &str, name: &str, url: &str, placement: Option<Placement>) -> Result<Installed, ObsError> {
        if self.seated().is_some() {
            // It has them of its own: only which one it is matters.
            let which = Overlay::ALL.into_iter().find(|o| o.3 == name).ok_or(ObsError::Failed("invalid_request"))?.0;
            return match self.ask(Job::Overlay(scene.to_owned(), which)).await {
                Some(Ok(Done::Overlay(how))) => Ok(how),
                Some(Err(e)) => Err(e),
                _ => Err(ObsError::NotConnected),
            };
        }
        let existing = self.input(name).await?;
        let canvas = self.canvas_size().await;
        let place = placement.map(|p| scale_placement(p, canvas));
        let (width, height) = place.map_or((1920, 1080), |p| (p.width, p.height));

        let Some((kind, settings)) = existing else {
            let css = "body { background-color: rgba(0,0,0,0); margin: 0; overflow: hidden; }";
            let settings = json!({ "url": url, "width": width, "height": height, "fps": 30, "css": css, "shutdown": false, "restart_when_active": false });
            let item = self.create_browser(scene, name, settings).await?;
            self.place(scene, item, place).await;
            return Ok(Installed::Created);
        };
        if kind != "browser_source" {
            return Err(ObsError::Failed("name_taken"));
        }

        let mut result = Installed::Unchanged;
        if settings["url"] != url {
            self.merge_settings(name, json!({ "url": url })).await?;
            result = Installed::Updated;
        }
        // One made by an older version gets the recommended size and position; one the streamer sized is left alone.
        let size = settings["width"].as_i64().zip(settings["height"].as_i64()).map(|(w, h)| (w as i32, h as i32));
        let path = url::Url::parse(url).map(|u| u.path().to_owned()).unwrap_or_default();
        let legacy = place.is_some() && is_legacy_source(size, &path, canvas);
        if legacy {
            self.merge_settings(name, json!({ "width": width, "height": height })).await?;
            result = Installed::Updated;
        }
        match self.item_id(scene, name).await {
            Ok(item) if legacy => self.place(scene, item, place).await,
            Ok(_) => {}
            Err(ObsError::Refused(NOT_FOUND, _)) => {
                let r = self.call("CreateSceneItem", json!({ "sceneName": scene, "sourceName": name, "sceneItemEnabled": true })).await?;
                self.place(scene, r["sceneItemId"].as_i64().unwrap_or(0), place).await;
                result = Installed::Added;
            }
            Err(e) => return Err(e),
        }
        Ok(result)
    }

    async fn canvas_size(&self) -> (u32, u32) {
        let v = self.call("GetVideoSettings", Value::Null).await.unwrap_or_default();
        let side = |key: &str, or: u32| v[key].as_u64().filter(|n| *n > 0).map_or(or, |n| n as u32);
        (side("baseWidth", 1920), side("baseHeight", 1080))
    }

    /// Best effort: if it fails, the source works and stays where OBS put it.
    async fn place(&self, scene: &str, item: i64, place: Option<Placement>) {
        let Some(p) = place else { return };
        // No bounding box: an old "Fit to screen" must not stretch the new size.
        let transform = json!({ "positionX": p.x, "positionY": p.y, "scaleX": 1, "scaleY": 1, "boundsType": "OBS_BOUNDS_NONE" });
        let _ = self.call("SetSceneItemTransform", json!({ "sceneName": scene, "sceneItemId": item, "sceneItemTransform": transform })).await;
    }

    // "Read aloud only for me"

    /// Creates (or updates) the voice-only browser source and makes it private. Check the address first with
    /// `private_voice_url`.
    pub async fn install_private_voice(&self, url: &str) -> Result<(), ObsError> {
        let mut settings = private_voice_settings();
        settings["url"] = url.into();
        match self.input(PRIVATE_VOICE_SOURCE).await? {
            Some((kind, _)) if kind != "browser_source" => return Err(ObsError::Failed("name_taken")),
            Some(_) => self.merge_settings(PRIVATE_VOICE_SOURCE, settings).await?,
            None => {
                let scene = self.list_scenes().await?.0.into_iter().next().ok_or(ObsError::Failed("no_scene"))?;
                // Nothing is drawn: a small transparent box, only its audio matters.
                for (key, value) in [("width", json!(64)), ("height", json!(64)), ("fps", json!(30))] {
                    settings[key] = value;
                }
                settings["css"] = "body { background-color: rgba(0,0,0,0); margin: 0; overflow: hidden; }".into();
                self.create_browser(&scene, PRIVATE_VOICE_SOURCE, settings).await?;
            }
        }
        if self.ensure_private_voice().await? { Ok(()) } else { Err(ObsError::Failed("not_private")) }
    }

    /// Keeps it private: audio through OBS, "Monitor only", and in every scene of the collection (so it works whatever
    /// scene is on air). False when there is no such source.
    pub async fn ensure_private_voice(&self) -> Result<bool, ObsError> {
        let Some((kind, settings)) = self.input(PRIVATE_VOICE_SOURCE).await? else { return Ok(false) };
        if kind != "browser_source" {
            return Ok(false);
        }
        if !private_voice_settings_ok(&settings) {
            self.merge_settings(PRIVATE_VOICE_SOURCE, private_voice_settings()).await?;
        }
        self.call("SetInputAudioMonitorType", json!({ "inputName": PRIVATE_VOICE_SOURCE, "monitorType": MONITOR_ONLY })).await?;
        let now = self.call("GetInputAudioMonitorType", json!({ "inputName": PRIVATE_VOICE_SOURCE })).await?;
        if now["monitorType"] != MONITOR_ONLY {
            return Ok(false);
        }
        for scene in self.list_scenes().await?.0 {
            if self.item_id(&scene, PRIVATE_VOICE_SOURCE).await.is_err() {
                let item = json!({ "sceneName": scene, "sourceName": PRIVATE_VOICE_SOURCE, "sceneItemEnabled": true });
                let _ = self.call("CreateSceneItem", item).await;
            }
        }
        Ok(true)
    }

    // Streaming, recording and clips

    pub async fn set_streaming(&self, on: bool) -> Result<(), ObsError> {
        self.call(if on { "StartStream" } else { "StopStream" }, Value::Null).await.map(drop)
    }

    pub async fn set_recording(&self, on: bool) -> Result<(), ObsError> {
        self.call(if on { "StartRecord" } else { "StopRecord" }, Value::Null).await.map(drop)
    }

    /// Settings → Stream becomes Trigglow's ingest with the streamer's key. False while streaming: the change would
    /// only count after restarting the stream.
    pub async fn set_custom_stream_service(&self, server: &str, key: &str) -> Result<bool, ObsError> {
        if self.active("GetStreamStatus").await? {
            return Ok(false);
        }
        let settings = json!({ "server": server, "key": key, "use_auth": false, "bwtest": false });
        self.call("SetStreamServiceSettings", json!({ "streamServiceType": "rtmp_custom", "streamServiceSettings": settings })).await?;
        Ok(true)
    }

    /// Lowers the output size and frame rate to the plan's; the canvas stays. None when OBS already fits.
    pub async fn fit_video_to_plan(&self, max_lines: u32, max_fps: u32) -> Result<Option<VideoSettings>, ObsError> {
        // OBS refuses video changes while any output runs.
        if self.active("GetStreamStatus").await? || self.active("GetRecordStatus").await? {
            return Err(ObsError::Failed("busy"));
        }
        let v = self.call("GetVideoSettings", Value::Null).await?;
        let n = |key: &str| v[key].as_u64().unwrap_or(0) as u32;
        let now = VideoSettings { width: n("outputWidth"), height: n("outputHeight"), fps_num: n("fpsNumerator"), fps_den: n("fpsDenominator") };
        let Some(next) = fit_video(now, max_lines, max_fps) else { return Ok(None) };
        let settings = json!({ "outputWidth": next.width, "outputHeight": next.height, "fpsNumerator": next.fps_num, "fpsDenominator": next.fps_den });
        self.call("SetVideoSettings", settings).await?;
        Ok(Some(next))
    }

    /// It counts as running once OBS says so: OBS may ask the streamer first (e.g. with an empty scene).
    pub async fn start_replay_buffer(&self) -> Result<(), ObsError> {
        if let Some(own) = self.ask(Job::StartReplay).await {
            return own.map(drop);
        }
        self.call("StartReplayBuffer", Value::Null).await.map(drop)
    }

    /// Saves the replay buffer and waits for the file OBS writes.
    pub async fn save_replay(&self) -> Result<PathBuf, ObsError> {
        if let Some(own) = self.ask(Job::SaveReplay).await {
            return match own? {
                Done::File(path) => Ok(path),
                _ => Err(ObsError::NotConnected),
            };
        }
        let mut saved = self.0.saved.subscribe();
        self.call("SaveReplayBuffer", Value::Null).await?;
        match timeout(Duration::from_secs(15), saved.recv()).await {
            Ok(file) => file.map_err(|_| ObsError::NotConnected),
            Err(_) => Err(ObsError::Timeout),
        }
    }

    /// The replay for a clip; when the buffer is off it gets started for the next time.
    pub async fn replay_for_clip(&self) -> Result<PathBuf, Failure> {
        let (link, replay) = {
            let s = self.0.status.borrow();
            (s.link, s.replay_active)
        };
        match (link, replay) {
            (LinkState::Connected, Some(true)) => self.save_replay().await.map_err(|_| Failure::SaveFailed),
            (LinkState::Connected, _) => Err(if self.start_replay_buffer().await.is_ok() { Failure::ReplayStarted } else { Failure::ReplayUnavailable }),
            _ => Err(Failure::ObsNotConnected),
        }
    }

    async fn profile(&self, category: &str, name: &str) -> Result<String, ObsError> {
        let r = self.call("GetProfileParameter", json!({ "parameterCategory": category, "parameterName": name })).await?;
        Ok(r["parameterValue"].as_str().or(r["defaultParameterValue"].as_str()).unwrap_or("").to_owned())
    }

    async fn set_profile(&self, category: &str, name: &str, value: u32) -> Result<(), ObsError> {
        self.call("SetProfileParameter", json!({ "parameterCategory": category, "parameterName": name, "parameterValue": value.to_string() })).await.map(drop)
    }

    /// Where OBS keeps the output settings: it depends on its simple or advanced mode.
    async fn output_category(&self) -> Result<&'static str, ObsError> {
        Ok(if self.profile("Output", "Mode").await? == "Advanced" { "AdvOut" } else { "SimpleOutput" })
    }

    async fn read_replay_seconds(&self) -> Option<u32> {
        self.profile(self.output_category().await.ok()?, "RecRBTime").await.ok()?.parse().ok().filter(|s| *s > 0)
    }

    /// Sets the Replay Buffer's length. OBS reads it when the buffer starts, so a running one is started again: what it
    /// had recorded so far is lost.
    pub async fn set_replay_seconds(&self, seconds: u32) -> Result<(), ObsError> {
        if self.seated().is_some() {
            return Ok(()); // the editor follows the settings
        }
        let category = self.output_category().await?;
        self.set_profile(category, "RecRBTime", seconds).await?;
        // OBS also caps the buffer by memory: ~24 Mbps of room, so a long clip isn't cut short. Never lowered.
        let megabytes = self.profile(category, "RecRBSize").await?.parse().unwrap_or(512);
        if megabytes < seconds * 3 {
            self.set_profile(category, "RecRBSize", seconds * 3).await?;
        }
        self.change(|s| s.replay_seconds = Some(seconds));
        if self.0.status.borrow().replay_active == Some(true) {
            self.call("StopReplayBuffer", Value::Null).await?;
            for _ in 0..16 {
                if !self.active("GetReplayBufferStatus").await? {
                    break;
                }
                sleep(Duration::from_millis(250)).await;
            }
            // While its window still has it as stopping, OBS says yes and does nothing.
            for _ in 0..10 {
                self.start_replay_buffer().await?;
                sleep(Duration::from_millis(400)).await;
                if self.active("GetReplayBufferStatus").await? {
                    break;
                }
            }
        }
        Ok(())
    }

    /// A tiny (64×36) RGBA frame of what is on air, to measure how much the picture moves.
    pub async fn sample_frame(&self) -> Option<Vec<u8>> {
        if let Some(own) = self.ask(Job::Picture).await {
            return match own {
                Ok(Done::Picture(frame)) => Some(frame),
                _ => None,
            };
        }
        let scene = self.0.status.borrow().scene.clone()?;
        let ask = json!({ "sourceName": scene, "imageFormat": "jpg", "imageWidth": 64, "imageHeight": 36, "imageCompressionQuality": 40 });
        let r = self.call("GetSourceScreenshot", ask).await.ok()?;
        let bytes = BASE64.decode(r["imageData"].as_str()?.split_once(',')?.1).ok()?;
        Some(image::load_from_memory(&bytes).ok()?.into_rgba8().into_raw())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_the_password_challenge() {
        // Checked with `openssl dgst -sha256 -binary | base64`, step by step.
        assert_eq!(auth_answer("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=", "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="), EXPECTED);
    }
    const EXPECTED: &str = "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=";

    /// Against a real OBS: `TRIGGLOW_TEST_OBS=port[:password] cargo test -p studio-services -- --ignored real_obs`.
    /// It adds sources and changes the replay length: only for an OBS started with its own empty config.
    #[tokio::test]
    #[ignore = "needs a throwaway OBS"]
    async fn drives_a_real_obs() {
        let target = std::env::var("TRIGGLOW_TEST_OBS").unwrap();
        let (port, password) = target.split_once(':').map_or((target.as_str(), None), |(p, w)| (p, Some(w.to_owned())));
        let target = Target { host: "127.0.0.1".into(), port: port.parse().unwrap(), password };
        let (obs, mut notices) = ObsLink::start(move || target.clone(), false);
        obs.want_meters(true);
        let mut status = obs.status();
        let ready = timeout(Duration::from_secs(10), status.wait_for(|s| s.replay_seconds.is_some())).await.expect("connect").unwrap().clone();
        println!("{ready:?}");
        assert_eq!(ready.link, LinkState::Connected);

        let (scenes, current) = obs.list_scenes().await.unwrap();
        assert!(scenes.contains(&current) && ready.scene.as_ref() == Some(&current));
        obs.create_text_source(None, "Trigglow Latest Follower", "Ana").await.unwrap();
        obs.create_text_source(None, "Trigglow Latest Follower", "Ana").await.unwrap(); // already there
        assert_eq!(obs.set_text("Trigglow Latest Follower", "Bo").await, TextStatus::Ok);
        assert_eq!(obs.input("Trigglow Latest Follower").await.unwrap().unwrap().1["text"], "Bo");
        assert_eq!(obs.set_text("Nope", "x").await, TextStatus::Missing);
        // With something on screen OBS doesn't ask before starting.
        obs.start_replay_buffer().await.unwrap();
        timeout(Duration::from_secs(10), status.wait_for(|s| s.replay_active == Some(true))).await.expect("replay").unwrap();
        obs.set_source_visible(&current, "Trigglow Latest Follower", false).await.unwrap();
        obs.set_source_visible(&current, "Trigglow Latest Follower", true).await.unwrap();

        let url = "https://www.trigglow.com/overlay/abc/chat";
        let place = studio_core::overlay_layout::overlay_placement("/overlay/abc/chat");
        match obs.install_browser_source(&current, "Trigglow Chat", url, place).await {
            Ok(first) => {
                assert_eq!(first, Installed::Created);
                assert_eq!(obs.install_browser_source(&current, "Trigglow Chat", url, place).await, Ok(Installed::Unchanged));
                assert_eq!(obs.install_browser_source(&current, "Trigglow Chat", &format!("{url}?x=1"), place).await, Ok(Installed::Updated));
                obs.install_private_voice("https://www.trigglow.com/overlay/abc?voice=only").await.unwrap();
            }
            Err(e) => assert_eq!(e, ObsError::Failed("no_browser_source")),
        }

        assert_eq!(obs.set_custom_stream_service("rtmp://127.0.0.1/live", "k").await, Ok(true));

        obs.set_recording(true).await.unwrap();
        timeout(Duration::from_secs(10), status.wait_for(|s| s.recording)).await.expect("recording").unwrap();
        assert_eq!(obs.sample_frame().await.expect("frame").len(), 64 * 36 * 4);
        let mut seen = Vec::new();
        while !(seen.contains(&"audio") && seen.contains(&"obs_recording_started")) {
            match timeout(Duration::from_secs(10), notices.recv()).await.expect("notice").unwrap() {
                Notice::Audio(level) => assert!((0.0..=1.0).contains(&level)),
                Notice::Event(e) => {
                    seen.push(e.metric);
                    continue;
                }
            }
            seen.push("audio");
        }

        obs.set_replay_seconds(7).await.unwrap();
        assert_eq!(obs.read_replay_seconds().await, Some(7));
        timeout(Duration::from_secs(10), status.wait_for(|s| s.replay_active == Some(true))).await.expect("replay again").unwrap();
        sleep(Duration::from_secs(3)).await;
        let file = obs.save_replay().await.unwrap();
        println!("replay: {} ({} bytes)", file.display(), std::fs::metadata(&file).unwrap().len());

        assert_eq!(obs.fit_video_to_plan(480, 30).await, Err(ObsError::Failed("busy")));
        obs.set_recording(false).await.unwrap();
        obs.call("StopReplayBuffer", Value::Null).await.unwrap();
        timeout(Duration::from_secs(10), status.wait_for(|s| !s.recording && s.replay_active == Some(false))).await.expect("stopped").unwrap();
        sleep(Duration::from_secs(1)).await;
        println!("fit: {:?}", obs.fit_video_to_plan(480, 30).await.unwrap());
        assert_eq!(obs.fit_video_to_plan(480, 30).await, Ok(None));
    }
}
