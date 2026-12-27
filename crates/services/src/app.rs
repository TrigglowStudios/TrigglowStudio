//! The app without its window: the session, the settings and what each service does when something happens. The window
//! reads `state()` whenever `changed()` says so, and does what `Event`s ask.
use crate::api::Api;
use crate::clips::{Clips, Limits, Phase, Progress, Wanted};
use crate::games::{LolEvent, follow_lol, steam_path};
use crate::highlights::{Detector, watch_games};
use crate::link::{ApiLink, LinkEvent, spotify_uri};
use crate::local_server::{LocalServer, Options as ServerOptions, PORT, load_or_create_token};
use crate::now_playing::follow_music;
use crate::obs::{Installed, Notice, ObsError, ObsLink, Status, Target};
use crate::own::{Job, Seat};
use crate::signin::sign_in;
use crate::updater::{HowInstalled, Update, Updater};
use crate::{now_ms, secret};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use studio_core::clip_encode::CLIP_MAX_BYTES_FALLBACK;
use studio_core::config::{CLIP_TITLE_DEFAULT, Config, Engine, Prefs, UploadMode};
use studio_core::desktop_action::DesktopAction;
use studio_core::game_highlights::default_highlights_dir;
use studio_core::highlight::Sensitivity;
use studio_core::locale::{Locale, LocalePrefs};
use studio_core::notify::{Burst, Notification};
use studio_core::obs_detect::{LinkState, ObsDetect, ObsHint, detect_obs, is_obs_running, obs_config_dir, obs_hint};
use studio_core::obs_fix::{self, close_obs, edit_active_profile, enable_server, find_obs, launch_obs, write_atomic};
use studio_core::overlay_layout::overlay_placement;
use studio_core::pack_open::{PACK_MAX_BYTES, PackOutcome, pack_outcome};
use studio_core::text_sources::{BindingId, TextBinding, TextSources, TextStatus};
use studio_core::texts::{tr, tr_with};
use studio_core::trust::Trust;
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

pub struct Options {
    /// The app's own folder: settings, session, clip queue.
    pub data_dir: PathBuf,
    /// Where clip-toast.html lives.
    pub assets: PathBuf,
    pub ffmpeg: PathBuf,
    /// `https://api.trigglow.com`
    pub api: String,
    /// `https://trigglow.com`
    pub web: String,
    pub trust: Trust,
    /// The system's language.
    pub os_locale: Option<String>,
    /// None: it doesn't update itself.
    pub installed: Option<HowInstalled>,
    /// This computer can run the engine of the app.
    pub engine: bool,
}

/// What only the window can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Open this address outside the app (browser, Spotify).
    Open(String),
    Notify(Note),
    /// The session came or went: the panel's own has to follow.
    Session(Option<String>),
    /// A page of the panel, in front.
    Page(String),
    /// The app's own settings.
    Settings,
    /// A page of ours is recording a shortcut (or done): meanwhile none may fire.
    Capture(bool),
}

/// A system notification.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: String,
    /// The page a click opens, inside /app.
    pub path: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// Starting: nobody knows yet whether there is a session.
    #[default]
    Loading,
    SignIn,
    Onboarding,
    Panel,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SignIn {
    #[default]
    Idle,
    /// The browser has it; its address, once known.
    Waiting(Option<String>),
    /// The name of what went wrong.
    Error(String),
}

/// What the plan allows; the server has the last word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipLimits {
    pub max_seconds: u32,
    pub free_seconds: u32,
    pub plus_seconds: u32,
    pub max_bytes: u64,
    pub plan: Option<String>,
}

impl Default for ClipLimits {
    fn default() -> ClipLimits {
        ClipLimits { max_seconds: 60, free_seconds: 60, plus_seconds: 300, max_bytes: CLIP_MAX_BYTES_FALLBACK, plan: None }
    }
}

pub const CLIP_MIN_SECONDS: u32 = 10;

/// How the last change of the replay length went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LengthStatus {
    Applied,
    /// Written for the next time OBS opens.
    Pending,
    Failed,
}

/// Where a manual OBS listens; the password only shows whether there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualObs {
    pub manual: bool,
    pub host: String,
    pub port: u16,
    pub has_password: bool,
}

#[derive(Clone, Debug)]
pub struct State {
    pub view: View,
    pub reachable: bool,
    pub user: Option<String>,
    /// One of Trigglow's own: they can go to the develop servers.
    pub admin: bool,
    pub sign_in: SignIn,
    pub locale: Locale,
    pub online: bool,
    pub obs: Status,
    pub hint: ObsHint,
    pub detect: Option<ObsDetect>,
    pub target: ManualObs,
    pub prefs: Prefs,
    /// The app's own engine can be chosen: this computer runs it, and the account may.
    pub offers_engine: bool,
    pub clip: Progress,
    pub limits: ClipLimits,
    pub length: Option<LengthStatus>,
    /// Why the clip's shortcut doesn't work: `in_use` or `invalid`.
    pub clip_key: Option<&'static str>,
    pub update: Update,
    pub texts: Vec<TextRow>,
    /// What else could be shown in an OBS text: its id and, for quests and goals, their title.
    pub more_texts: Vec<(BindingId, Option<String>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRow {
    pub binding: TextBinding,
    pub title: Option<String>,
    pub status: TextStatus,
    pub value: String,
}

/// One of the streamer's own overlays: its name in the texts and in OBS, and its address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    pub id: &'static str,
    pub source: &'static str,
    pub url: String,
}

/// The same source names as the panel's "Add to OBS", so installing from either place never makes a duplicate.
const OVERLAYS: [(&str, &str, &str); 10] = [
    ("alerts", "Trigglow Alerts", ""),
    ("chat", "Trigglow Chat", "/chat"),
    ("quests", "Trigglow Quests", "/quests"),
    ("giveaway", "Trigglow Giveaways", "/giveaway"),
    ("loyalty", "Trigglow Loyalty", "/loyalty"),
    ("music", "Trigglow Music", "/music-requests"),
    ("activity", "Trigglow Activity", "/activity"),
    ("goals", "Trigglow Goals", "/goals"),
    ("credits", "Trigglow Credits", "/credits"),
    ("emotes", "Trigglow Emotes", "/emotes"),
];

struct Mutable {
    config: Config,
    view: View,
    reachable: bool,
    user: Option<String>,
    admin: bool,
    overlay_id: Option<String>,
    /// None: not known yet.
    account_locale: Option<Option<Locale>>,
    /// Changes when somebody signs in or out: answers for the previous account are dropped.
    run: u64,
    sign_in: SignIn,
    signing: Option<tokio::task::AbortHandle>,
    detect: Option<ObsDetect>,
    hint: ObsHint,
    limits: ClipLimits,
    length: Option<LengthStatus>,
    clip_key: Option<&'static str>,
    texts: TextSources,
    burst: Burst,
    burst_waiting: bool,
    control_failed: u64,
    /// Overlay packs opened with a double click, waiting for the panel.
    packs: VecDeque<PathBuf>,
    sending_packs: bool,
    caps: Option<bool>,
}

struct Inner {
    o: Options,
    runtime: tokio::runtime::Handle,
    api: Api,
    token: watch::Sender<Option<String>>,
    obs: ObsLink,
    obs_status: watch::Receiver<Status>,
    link: ApiLink,
    clips: Clips,
    clip_progress: watch::Receiver<Progress>,
    server: Option<LocalServer>,
    updater: Updater,
    cs2_token: String,
    m: Arc<Mutex<Mutable>>,
    changed: watch::Sender<()>,
    events: mpsc::UnboundedSender<Event>,
    // What the watchers follow
    sensitivity: watch::Sender<Option<Sensitivity>>,
    games_dir: watch::Sender<Option<PathBuf>>,
    lol: watch::Sender<bool>,
    music: watch::Sender<bool>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Studio(Arc<Inner>);

fn session_file(dir: &Path) -> PathBuf {
    dir.join("session")
}

/// The app's own engine is the one in use, if this computer can run it.
fn own_engine(p: &Prefs) -> bool {
    p.engine == Engine::Studio && p.studio_access
}

impl Studio {
    /// Call it on the tokio runtime.
    pub async fn start(o: Options) -> (Studio, mpsc::UnboundedReceiver<Event>) {
        let _ = std::fs::create_dir_all(&o.data_dir);
        let config = Config::parse(&std::fs::read_to_string(o.data_dir.join("config.json")).unwrap_or_default());
        let token = watch::Sender::new(secret::read_file(&session_file(&o.data_dir)));
        let api = Api::new(&o.api, token.subscribe());
        let clips = Clips::new(api.clone(), &o.data_dir, o.ffmpeg.clone());
        let clip_progress = clips.progress();
        let (events, inbox) = mpsc::unbounded_channel();

        // The link only signs in once the session is known to work.
        let (link_token, watched) = watch::channel(None);
        let (link, link_events) = ApiLink::start(&o.api, watched);
        let (cs2, gsi) = mpsc::unbounded_channel();
        let locale = config.prefs.locale.pick(None, o.os_locale.as_deref());
        let cs2_token = load_or_create_token(&o.data_dir.join("cs2-gsi-token"));
        let toast =
            ServerOptions { assets: o.assets.clone(), token: load_or_create_token(&o.data_dir.join("local-dock-token")), port: PORT, locale, cs2_token: cs2_token.clone(), cs2 };
        let server = LocalServer::start(toast).await.inspect_err(|e| eprintln!("[local server] {e}")).ok();

        let m = Arc::new(Mutex::new(Mutable {
            view: View::Loading,
            reachable: true,
            user: None,
            admin: false,
            overlay_id: None,
            account_locale: None,
            run: 0,
            sign_in: SignIn::Idle,
            signing: None,
            detect: None,
            hint: ObsHint::Checking,
            limits: ClipLimits::default(),
            length: None,
            clip_key: None,
            texts: TextSources::new(config.text_sources.clone()),
            burst: Burst::default(),
            burst_waiting: false,
            control_failed: 0,
            packs: VecDeque::new(),
            sending_packs: false,
            caps: None,
            config,
        }));
        let changed = watch::Sender::new(());
        let resting = o.engine && own_engine(&m.lock().unwrap().config.prefs);
        let (shared, tick) = (m.clone(), changed.clone());
        let (obs, notices) = ObsLink::start(
            move || {
                let target = find_target(&shared);
                tick.send_replace(());
                target
            },
            resting,
        );
        let studio = Studio(Arc::new(Inner {
            obs_status: obs.status(),
            updater: Updater::new(o.installed.clone(), &o.api, &o.data_dir, o.trust),
            runtime: tokio::runtime::Handle::current(),
            o,
            api,
            token,
            obs,
            link,
            clips,
            clip_progress,
            server,
            cs2_token,
            m,
            changed,
            events,
            sensitivity: watch::Sender::default(),
            games_dir: watch::Sender::default(),
            lol: watch::Sender::default(),
            music: watch::Sender::default(),
        }));
        studio.apply_prefs();
        studio.follow(notices, link_events, link_token, gsi);
        studio.spawn(|s| async move { s.first_steps().await });
        (studio, inbox)
    }

    fn m(&self) -> MutexGuard<'_, Mutable> {
        self.0.m.lock().unwrap()
    }
    pub(crate) fn tick(&self) {
        self.0.changed.send_replace(());
    }
    pub(crate) fn event(&self, event: Event) {
        let _ = self.0.events.send(event);
    }
    fn spawn<F: Future<Output = ()> + Send + 'static>(&self, work: impl FnOnce(Studio) -> F) {
        tokio::spawn(work(self.clone()));
    }

    /// Something in `state()` is different.
    pub fn changed(&self) -> watch::Receiver<()> {
        self.0.changed.subscribe()
    }

    pub fn state(&self) -> State {
        let obs = self.0.obs_status.borrow().clone();
        let locale = self.locale();
        let mut m = self.m();
        // While it tries again, the last diagnosis stays instead of flashing "checking".
        if obs.link != LinkState::Connecting || m.hint == ObsHint::Connected {
            let d = m.detect.as_ref();
            m.hint = obs_hint(obs.link, d.and_then(|d| d.running), d.and_then(|d| d.websocket.enabled), obs.error.as_deref());
        }
        let available: Vec<_> = m.texts.available().into_iter().map(|(id, _, title)| (id, title.map(str::to_owned))).collect();
        let row = |b: &TextBinding| TextRow {
            binding: b.clone(),
            title: available.iter().find(|(id, _)| *id == b.id).and_then(|(_, t)| t.clone()),
            status: m.texts.status(&b.id).unwrap_or(TextStatus::NoData),
            value: m.texts.value(&b.id).unwrap_or("").to_owned(),
        };
        let texts = m.texts.bindings.iter().map(row).collect();
        let more_texts = available.iter().filter(|(id, _)| !m.texts.bindings.iter().any(|b| b.id == *id)).cloned().collect();
        let to = &m.config.obs;
        State {
            view: m.view,
            reachable: m.reachable,
            user: m.user.clone(),
            admin: m.admin,
            sign_in: m.sign_in.clone(),
            locale,
            online: self.0.link.is_online(),
            hint: m.hint,
            detect: m.detect.clone(),
            target: ManualObs { manual: to.manual, host: to.host.clone(), port: to.port, has_password: !to.password.stored.is_empty() },
            prefs: m.config.prefs.clone(),
            offers_engine: self.0.o.engine && m.config.prefs.studio_access,
            clip: self.0.clip_progress.borrow().clone(),
            limits: m.limits.clone(),
            length: m.length,
            clip_key: m.clip_key,
            update: self.0.updater.now().borrow().clone(),
            texts,
            more_texts,
            obs,
        }
    }

    pub(crate) fn obs(&self) -> &ObsLink {
        &self.0.obs
    }
    /// For the editor, when its engine starts.
    pub fn seat(&self) -> Seat {
        self.0.obs.seat()
    }
    pub(crate) fn updater(&self) -> &Updater {
        &self.0.updater
    }
    pub(crate) fn trust(&self) -> Trust {
        self.0.o.trust
    }
    pub(crate) async fn deferred_clips(&self) -> usize {
        self.0.clips.deferred().await
    }
    /// The window's threads aren't tokio's.
    pub fn runtime(&self) -> &tokio::runtime::Handle {
        &self.0.runtime
    }
    /// How the system took the clip's shortcut.
    pub fn set_clip_key(&self, problem: Option<&'static str>) {
        self.m().clip_key = problem;
    }

    // ---- Settings

    fn save(&self, change: impl FnOnce(&mut Config)) {
        let json = {
            let mut m = self.m();
            change(&mut m.config);
            m.config.to_json()
        };
        if let Err(e) = write_atomic(&self.0.o.data_dir.join("config.json"), &json) {
            eprintln!("[config] {e}");
        }
        self.tick();
    }

    pub(crate) fn saved(&self, key: &str) -> serde_json::Value {
        self.m().config.extra(key)
    }
    pub(crate) fn keep(&self, key: &str, value: serde_json::Value) {
        self.save(|c| c.set_extra(key, value));
    }
    pub fn data_dir(&self) -> &std::path::Path {
        &self.0.o.data_dir
    }
    pub(crate) fn api(&self) -> &Api {
        &self.0.api
    }

    pub fn window(&self) -> Option<studio_core::config::Window> {
        self.m().config.window
    }
    pub fn save_window(&self, window: studio_core::config::Window) {
        self.save(|c| c.window = Some(window));
    }

    pub fn set_prefs(&self, change: impl FnOnce(&mut Prefs)) {
        self.save(|c| change(&mut c.prefs));
        self.apply_prefs();
    }

    fn apply_prefs(&self) {
        let p = self.m().config.prefs.clone();
        let i = &self.0;
        i.obs.auto_start_replay(p.clip_enabled);
        // An engine that runs goes on until the app closes.
        i.obs.rest(i.obs.seated().is_some() || i.o.engine && own_engine(&p));
        let set = |to: &watch::Sender<Option<Sensitivity>>, v| to.send_if_modified(|now| std::mem::replace(now, v) != v);
        set(&i.sensitivity, p.auto_highlights.filter(|_| p.clip_enabled));
        let dir = if p.game_highlights_dir.is_empty() { default_highlights_dir() } else { PathBuf::from(&p.game_highlights_dir) };
        let dir = (p.clip_enabled && p.game_highlights).then_some(dir);
        i.games_dir.send_if_modified(|now| now != &dir && (*now = dir.clone(), true).1);
        i.lol.send_replace(p.lol_detect && i.link.is_online());
        self.publish_caps(false);
    }

    /// The Replay Buffer's length: right away if OBS is connected, else for the next time it opens.
    pub async fn set_clip_seconds(&self, seconds: u32) {
        let seconds = seconds.clamp(CLIP_MIN_SECONDS, self.m().limits.max_seconds.max(CLIP_MIN_SECONDS));
        self.set_prefs(|p| p.clip_seconds = Some(seconds));
        let status = if self.connected() {
            match self.0.obs.set_replay_seconds(seconds).await {
                Ok(()) => LengthStatus::Applied,
                Err(_) => LengthStatus::Failed,
            }
        } else {
            let written = blocking(move || is_obs_running() == Some(false) && edit_active_profile(&obs_config_dir(), |raw| obs_fix::with_replay_seconds(raw, seconds)));
            if written.await { LengthStatus::Pending } else { LengthStatus::Failed }
        };
        self.m().length = Some(status);
        self.tick();
    }

    // ---- Language

    pub fn locale(&self) -> Locale {
        let m = self.m();
        m.config.prefs.locale.pick(m.account_locale.flatten(), self.0.o.os_locale.as_deref())
    }

    fn set_locale_prefs(&self, prefs: LocalePrefs) {
        if self.m().config.prefs.locale != prefs {
            self.save(|c| c.prefs.locale = prefs);
        }
        if let Some(server) = &self.0.server {
            server.set_locale(self.locale());
        }
        self.tick();
    }

    /// Picked just now: it wins everywhere, and goes to the account now or at the next sign-in.
    pub fn pick_locale(&self, locale: Locale) {
        self.set_locale_prefs(LocalePrefs { locale: Some(locale), pending: true });
        if self.m().user.is_some() {
            self.spawn(|s| async move { s.push_locale(locale).await });
        }
    }

    async fn push_locale(&self, locale: Locale) {
        let run = self.m().run;
        let sent = self.0.api.request(Method::PATCH, "/api/profile").json(&json!({ "locale": locale.tag() })).send().await;
        if !sent.is_ok_and(|r| r.status().is_success()) || self.m().run != run {
            return; // stays pending
        }
        let prefs = {
            let mut m = self.m();
            m.account_locale = Some(Some(locale));
            m.config.prefs.locale
        };
        let done = prefs.locale == Some(locale);
        self.set_locale_prefs(if done { LocalePrefs { pending: false, ..prefs } } else { prefs });
    }

    /// `from_panel`: the panel has just saved the profile.
    pub async fn refresh_locale(&self, from_panel: bool) {
        let run = self.m().run;
        let Ok(profile) = self.0.api.get::<Value>("/api/profile").await else { return };
        let account = profile["locale"].as_str().and_then(Locale::from_tag);
        let (prefs, push) = {
            let mut m = self.m();
            if m.run != run {
                return;
            }
            let changed = from_panel && m.account_locale.is_some_and(|known| known != account);
            m.account_locale = Some(account);
            m.config.prefs.locale.reconcile(account, changed)
        };
        self.set_locale_prefs(prefs);
        if let Some(locale) = push {
            self.push_locale(locale).await;
        }
    }

    // ---- The session

    async fn first_steps(&self) {
        let (detect, open_obs) = {
            let p = &self.m().config.prefs;
            (p.cs2_detect, p.open_obs_on_launch && !(self.0.o.engine && own_engine(p)))
        };
        if let Some(server) = self.0.server.as_ref().filter(|_| detect) {
            let (port, token) = (server.port(), self.0.cs2_token.clone());
            tokio::task::spawn_blocking(move || steam_path().map(|steam| studio_core::cs2::install_gsi(&steam, port, &token)));
        }
        // Only if it is closed: never restarts the one that is open.
        if open_obs {
            self.spawn(|s| async move {
                if blocking(is_obs_running).await == Some(false) {
                    s.fix_obs(false).await;
                }
            });
        }
        let token = self.0.token.borrow().clone();
        if token.is_some() {
            self.event(Event::Session(token));
        }
        let who = self.who_am_i().await;
        self.m().reachable = who != Who::Offline;
        let onboarded = self.m().config.onboarded;
        match who {
            _ if !onboarded => self.show(View::Onboarding),
            Who::Me => self.show(View::Panel),
            _ => self.show(View::SignIn),
        }
        // Opened with the system, often before there is a network: it gets in by itself once there is.
        let mut wait = Duration::from_secs(2);
        while !self.state().reachable {
            sleep(wait).await;
            if !self.state().reachable {
                self.retry().await;
            }
            wait = (wait * 2).min(Duration::from_secs(30));
        }
    }

    fn show(&self, view: View) {
        self.m().view = view;
        self.tick();
        if view == View::Panel {
            self.spawn(|s| async move { s.send_packs().await });
        }
    }

    // ---- Overlay packs

    /// Double-clicked packs: uploaded with this session and opened in the import wizard, once the panel is there.
    pub fn open_packs(&self, files: Vec<PathBuf>) {
        self.m().packs.extend(files);
        self.spawn(|s| async move { s.send_packs().await });
    }

    async fn send_packs(&self) {
        {
            let mut m = self.m();
            if m.view != View::Panel || std::mem::replace(&mut m.sending_packs, true) {
                return;
            }
        }
        loop {
            let Some(file) = self.m().packs.front().cloned() else { break };
            let outcome = self.send_pack(&file).await;
            if outcome == PackOutcome::SignedOut {
                break; // kept for after signing in
            }
            self.m().packs.pop_front();
            match outcome {
                PackOutcome::Wizard(id) => {
                    let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
                    self.event(Event::Page(format!("/app/collections?pack={id}")));
                }
                PackOutcome::Redeem => self.event(Event::Page("/app/redeem".into())),
                PackOutcome::Error(code) => {
                    let known = ["not_a_pack", "too_large", "too_many_files", "too_many_alerts", "newer_format", "packs_disabled", "rate_limited"];
                    let code = if known.contains(&code.as_str()) { &code } else { "generic" };
                    self.note("pack.title", &format!("pack.err.{code}"), "/app/collections");
                }
                PackOutcome::SignedOut => {}
            }
        }
        self.m().sending_packs = false;
    }

    async fn send_pack(&self, file: &Path) -> PackOutcome {
        #[derive(Default, Deserialize)]
        struct Answer {
            id: Option<String>,
            error: Option<String>,
        }
        let failed = |why: &str| PackOutcome::Error(why.into());
        if tokio::fs::metadata(file).await.is_ok_and(|f| f.len() > PACK_MAX_BYTES) {
            return failed("too_large");
        }
        let Ok(pack) = tokio::fs::read(file).await else { return failed("generic") };
        let request = self.0.api.request(Method::POST, "/api/overlay-packs/staged").header("content-type", "application/octet-stream");
        let Ok(res) = request.timeout(Duration::from_secs(600)).body(pack).send().await else { return failed("generic") };
        let status = res.status().as_u16();
        let answer: Answer = res.json().await.unwrap_or_default();
        pack_outcome(status, answer.id.as_deref(), answer.error.as_deref())
    }

    async fn who_am_i(&self) -> Who {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", default)]
        #[derive(Default)]
        struct Me {
            display_name: Option<String>,
            overlay_id: Option<String>,
            studio_allowed: bool,
            role: Option<String>,
        }
        if !self.0.api.signed_in() {
            return Who::Nobody;
        }
        let me = match self.0.api.request(Method::GET, "/auth/me").send().await {
            Err(_) => return Who::Offline,
            Ok(res) if res.status().is_server_error() => return Who::Offline,
            Ok(res) if !res.status().is_success() => return Who::Nobody,
            Ok(res) => res.json::<Me>().await.unwrap_or_default(),
        };
        let access = {
            let mut m = self.m();
            m.user = Some(me.display_name.unwrap_or_default());
            m.overlay_id = me.overlay_id;
            m.admin = me.role.as_deref() == Some("admin");
            m.config.prefs.studio_access != me.studio_allowed
        };
        if access {
            self.set_prefs(|p| p.studio_access = me.studio_allowed);
        }
        self.0.changed.send_replace(());
        self.spawn(|s| async move { s.refresh_limits().await });
        self.spawn(|s| async move { s.refresh_locale(false).await });
        Who::Me
    }

    async fn refresh_limits(&self) {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Answer {
            plan_id: Option<String>,
            max_upload_seconds: Option<u32>,
            free_max_upload_seconds: Option<u32>,
            plus_max_upload_seconds: Option<u32>,
            max_upload_bytes: Option<u64>,
        }
        let run = self.m().run;
        let Ok(l) = self.0.api.get::<Answer>("/api/kick/clips/limits").await else { return };
        let mut m = self.m();
        if m.run == run {
            let was = m.limits.clone();
            m.limits = ClipLimits {
                max_seconds: l.max_upload_seconds.unwrap_or(was.max_seconds),
                free_seconds: l.free_max_upload_seconds.unwrap_or(was.free_seconds),
                plus_seconds: l.plus_max_upload_seconds.unwrap_or(was.plus_seconds),
                max_bytes: l.max_upload_bytes.unwrap_or(was.max_bytes),
                plan: l.plan_id,
            };
            drop(m);
            self.tick();
        }
    }

    /// Opens the browser to sign in there, and waits for it.
    pub fn sign_in(&self) {
        self.cancel_sign_in();
        self.m().sign_in = SignIn::Waiting(None);
        self.tick();
        let s = self.clone();
        let task = tokio::spawn(async move {
            let opened = |url: &str| {
                s.m().sign_in = SignIn::Waiting(Some(url.to_owned()));
                s.event(Event::Open(url.to_owned()));
                s.tick();
            };
            match sign_in(&s.0.o.api, s.0.o.trust, opened).await {
                Ok(token) => s.signed_in(token).await,
                Err(e) => {
                    s.m().sign_in = SignIn::Error(e);
                    s.tick();
                }
            }
        });
        self.m().signing = Some(task.abort_handle());
    }

    pub fn cancel_sign_in(&self) {
        let mut m = self.m();
        if let Some(task) = m.signing.take() {
            task.abort();
        }
        m.sign_in = SignIn::Idle;
        drop(m);
        self.tick();
    }

    /// The browser's page again, if it was closed.
    pub fn reopen_sign_in(&self) {
        if let SignIn::Waiting(Some(url)) = &self.m().sign_in {
            self.event(Event::Open(url.clone()));
        }
    }

    async fn signed_in(&self, token: String) {
        if let Err(e) = secret::write_file(&session_file(&self.0.o.data_dir), &token) {
            eprintln!("[session] not kept: {e}");
        }
        self.0.token.send_replace(Some(token.clone()));
        self.event(Event::Session(Some(token)));
        {
            let mut m = self.m();
            m.sign_in = SignIn::Idle;
            m.signing = None;
            m.run += 1;
        }
        let who = self.who_am_i().await;
        // In the first setup, signing in is only one of its steps.
        if self.m().view != View::Onboarding {
            self.m().reachable = who != Who::Offline;
            self.show(if who == Who::Me { View::Panel } else { View::SignIn });
        }
    }

    pub async fn sign_out(&self) {
        let _ = self.0.api.request(Method::POST, "/auth/logout").send().await; // offline: still forgotten here
        self.session_gone();
    }

    /// The session doesn't work any more (signed out here or in the panel). Nothing of that account stays for the next.
    pub fn session_gone(&self) {
        let _ = std::fs::remove_file(session_file(&self.0.o.data_dir));
        self.0.token.send_replace(None);
        {
            let mut m = self.m();
            m.run += 1;
            (m.user, m.overlay_id, m.account_locale) = (None, None, None);
            m.limits = ClipLimits::default();
            m.view = View::SignIn;
        }
        self.event(Event::Session(None));
        let prefs = self.m().config.prefs.locale; // let go of the lock first
        self.set_locale_prefs(prefs);
    }

    /// After being offline: whatever was on screen, again.
    pub async fn retry(&self) {
        let who = self.who_am_i().await;
        let onboarding = {
            let mut m = self.m();
            m.reachable = who != Who::Offline;
            m.view == View::Onboarding
        };
        if !onboarding {
            self.show(if who == Who::Me { View::Panel } else { View::SignIn });
        }
        self.tick();
    }

    pub async fn finish_onboarding(&self) {
        self.save(|c| c.onboarded = true);
        self.show(View::Loading);
        self.retry().await;
    }
    pub fn restart_onboarding(&self) {
        self.show(View::Onboarding);
    }

    /// A page to open in the browser with this session for one use: accounts are linked there, never in the app.
    pub async fn browser_link(&self, start: &str) -> Option<String> {
        #[derive(Deserialize)]
        struct Answer {
            ticket: String,
        }
        let start = url::Url::parse(start).ok()?;
        let path = format!("{}{}", start.path(), start.query().map(|q| format!("?{q}")).unwrap_or_default());
        let res = self.0.api.request(Method::POST, "/auth/desktop-link").json(&json!({ "start": path })).send().await.ok()?;
        if res.status() == StatusCode::UNAUTHORIZED {
            self.session_gone();
            return None;
        }
        let Answer { ticket } = res.error_for_status().ok()?.json().await.ok()?;
        let good = ticket.strip_prefix("tgdl_").is_some_and(|t| t.len() == 43 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
        good.then(|| format!("{}/auth/desktop-link?t={ticket}", self.0.api.origin))
    }

    /// Where that link ended, once it has.
    pub async fn browser_link_result(&self) -> Option<String> {
        self.0.api.get::<Value>("/auth/desktop-link/result").await.ok()?["url"].as_str().map(str::to_owned)
    }

    // ---- OBS

    fn connected(&self) -> bool {
        self.0.obs_status.borrow().link == LinkState::Connected
    }

    pub fn retry_obs(&self) {
        self.0.obs.retry_now();
    }

    pub fn use_auto_obs(&self) {
        self.save(|c| c.obs.manual = false);
        self.0.obs.reconnect();
    }

    /// An empty password keeps the one there was.
    pub fn use_manual_obs(&self, host: &str, port: u16, password: &str) {
        self.save(|c| {
            c.obs.manual = true;
            c.obs.host = Some(host.trim()).filter(|h| !h.is_empty()).unwrap_or("127.0.0.1").chars().take(255).collect();
            c.obs.port = port;
            if let Some(sealed) = Some(password).filter(|p| !p.is_empty()).and_then(secret::seal) {
                c.obs.password = sealed;
            }
        });
        self.0.obs.reconnect();
    }

    /// "Fix it for me": opens OBS with its server on. An open OBS is only closed once the streamer says so (`restart`).
    /// The answer names its text (`fix.result.*`), or is `needs_restart`.
    pub async fn fix_obs(&self, restart: bool) -> &'static str {
        let (manual, clips) = self.for_obs_profile();
        if manual {
            return "nothing"; // a manual setup is the streamer's own
        }
        let done = blocking(move || {
            let (d, dir) = (detect_obs(), obs_config_dir());
            let running = d.running == Some(true);
            let enable = d.websocket.enabled != Some(true);
            if d.running.is_none() || (running && !enable) {
                return "nothing";
            }
            if running && !restart {
                return "needs_restart";
            }
            let Some(obs) = find_obs() else { return "no_obs_found" }; // before closing it: never one we couldn't open again
            if running && !close_obs(Duration::from_secs(15)) {
                return "close_failed";
            }
            if enable && enable_server(&dir).is_err() {
                let _ = running.then(|| launch_obs(&obs, &[]));
                return "error";
            }
            let clips = clips.is_some_and(|seconds| edit_active_profile(&dir, |raw| obs_fix::with_replay_buffer(raw, seconds)));
            match launch_obs(&obs, if clips { &["--startreplaybuffer"] } else { &[] }) {
                Err(_) => "error",
                Ok(()) if running => "restarted",
                Ok(()) if enable => "enabled_and_launched",
                Ok(()) => "launched",
            }
        });
        let done = done.await;
        self.0.obs.retry_now();
        done
    }

    /// Turns the Replay Buffer on: live if it only was idle, else in OBS's profile, which it reads when it opens.
    pub async fn fix_replay(&self, restart: bool) -> &'static str {
        let connected = self.connected();
        if connected && (self.0.obs_status.borrow().replay_active == Some(true) || self.0.obs.start_replay_buffer().await.is_ok()) {
            return "started";
        }
        if self.0.obs.seated().is_some() {
            return "error"; // not OBS's doing
        }
        if connected && !restart {
            return "needs_restart";
        }
        let seconds = self.m().config.prefs.clip_seconds;
        let done = blocking(move || {
            let (d, dir) = (detect_obs(), obs_config_dir());
            if !connected && d.running != Some(false) {
                return "error"; // open but not connected: that comes first
            }
            let Some(obs) = find_obs() else { return "no_obs_found" };
            if connected && !close_obs(Duration::from_secs(15)) {
                return "close_failed";
            }
            let edited = edit_active_profile(&dir, |raw| obs_fix::with_replay_buffer(raw, seconds));
            if !connected {
                if !edited {
                    return "no_profile";
                }
                if d.websocket.enabled != Some(true) {
                    let _ = enable_server(&dir);
                }
            }
            // The streamer gets their OBS back even if its profile couldn't be changed.
            match launch_obs(&obs, &["--startreplaybuffer"]) {
                Err(_) => "error",
                Ok(()) if !edited => "no_profile",
                Ok(()) if connected => "restarted",
                Ok(()) => "enabled_and_launched",
            }
        });
        let done = done.await;
        self.0.obs.retry_now();
        done
    }

    /// Whether OBS is set by hand, and the replay to turn on in its profile (None: clips are off).
    fn for_obs_profile(&self) -> (bool, Option<Option<u32>>) {
        let m = self.m();
        (m.config.obs.manual, m.config.prefs.clip_enabled.then_some(m.config.prefs.clip_seconds))
    }

    pub async fn obs_scenes(&self) -> Result<(Vec<String>, String), ObsError> {
        self.0.obs.list_scenes().await
    }

    /// The streamer's own overlays, so nobody has to copy an address.
    pub fn overlays(&self) -> Vec<Overlay> {
        let Some(id) = self.m().overlay_id.clone() else { return Vec::new() };
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        OVERLAYS.map(|(name, source, path)| Overlay { id: name, source, url: format!("{}/overlay/{id}{path}", self.0.o.web) }).to_vec()
    }

    /// Only our own overlay pages, under a name of ours: never any address, never another source.
    pub async fn install_overlay(&self, scene: &str, name: &str, url: &str) -> Result<Installed, ObsError> {
        let ours = name.strip_prefix("Trigglow ").is_some_and(|n| (1..=60).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b" _.-".contains(&b)));
        let page = url::Url::parse(url).ok().filter(|u| self.0.o.trust.trusts(url) && u.path().starts_with("/overlay/") && u.username().is_empty() && u.password().is_none());
        match page {
            Some(page) if ours && !scene.is_empty() => self.0.obs.install_browser_source(scene, name, page.as_str(), overlay_placement(page.path())).await,
            _ => Err(ObsError::Failed("invalid_request")),
        }
    }

    // ---- OBS texts

    /// `force`: write them even if nothing changed (OBS has just connected).
    async fn sync_texts(&self, force: bool) {
        let (ids, overlay, run) = {
            let m = self.m();
            (m.texts.bindings.iter().map(|b| b.id.clone()).collect::<Vec<_>>(), m.overlay_id.clone(), m.run)
        };
        if overlay.is_none() {
            return;
        }
        let locale = self.locale();
        let data = self.0.api.text_data(overlay.as_deref(), &ids, locale).await;
        let connected = self.connected();
        let writes = {
            let mut m = self.m();
            if m.run != run {
                return;
            }
            match data {
                Ok(data) => m.texts.refresh(data, connected, force, locale),
                Err(_) => {
                    m.texts.fetch_failed();
                    Vec::new()
                }
            }
        };
        for w in writes {
            let result = self.0.obs.set_text(&w.source, &w.text).await;
            self.m().texts.wrote(w, result);
        }
        self.tick();
    }

    fn save_texts(&self) {
        let bindings = self.m().texts.bindings.clone();
        self.save(|c| c.text_sources = bindings);
    }

    /// Mirrors that value in an OBS text, made in the current scene if it isn't there.
    pub async fn add_text(&self, id: BindingId) {
        {
            let mut m = self.m();
            let Some(title) = m.texts.available().into_iter().find(|(i, ..)| *i == id).map(|(.., t)| t.map(str::to_owned)) else { return };
            m.texts.add(TextBinding { source: id.default_source_name(title.as_deref()), template: id.default_template().to_owned(), id: id.clone() });
        }
        self.save_texts();
        self.create_text(&id).await;
    }
    pub async fn create_text(&self, id: &BindingId) {
        let Some((source, value)) = self.m().texts.bindings.iter().find(|b| b.id == *id).map(|b| (b.source.clone(), id.clone())) else { return };
        let text = self.m().texts.value(&value).unwrap_or(" ").to_owned();
        let _ = self.0.obs.create_text_source(None, &source, &text).await;
        self.sync_texts(true).await;
    }
    pub async fn update_text(&self, id: &BindingId, source: Option<String>, template: Option<String>) {
        self.m().texts.update(id, source, template);
        self.save_texts();
        self.sync_texts(true).await;
    }
    pub fn remove_text(&self, id: &BindingId) {
        self.m().texts.remove(id);
        self.save_texts();
    }

    // ---- Clips

    fn clip_limits(&self) -> Limits {
        let m = self.m();
        Limits { max_bytes: m.limits.max_bytes, max_height: m.config.prefs.clip_quality.max_height() }
    }

    /// The last seconds of the stream as a clip. `announce`: also say it in chat, if the streamer lets it.
    pub async fn clip(&self, announce: bool) {
        let limits = self.clip_limits();
        let wanted = {
            let m = self.m();
            let p = &m.config.prefs;
            let title = Some(p.clip_title.trim()).filter(|t| !t.is_empty()).unwrap_or(CLIP_TITLE_DEFAULT);
            Wanted {
                title: title.replace("{date}", &chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()),
                visibility: p.clip_visibility,
                announce: (announce && p.clip_announce).then(|| p.clip_announce_text.clone()),
                defer: p.clip_upload_mode == UploadMode::AfterStream,
                account: m.overlay_id.clone(),
            }
        };
        let obs = self.0.obs.clone();
        self.0.clips.make(async move { obs.replay_for_clip().await }, wanted, limits).await;
    }

    async fn retry_clips(&self) {
        let over = !self.0.obs_status.borrow().live();
        let account = self.m().overlay_id.clone();
        if account.is_some() {
            self.0.clips.retry(over, self.clip_limits(), account.as_deref()).await;
        }
    }

    fn clipping(&self) -> bool {
        matches!(self.0.clip_progress.borrow().phase, Phase::Saving | Phase::Compressing)
    }

    fn clip_news(&self, p: &Progress) {
        let locale = self.locale();
        let t = |key: &str| tr(locale, key).to_owned();
        let (toast, note) = match &p.phase {
            Phase::Idle => ("idle", None),
            Phase::Saving => ("saving", Some((t("clip.saving"), t("clip.saving.body")))),
            Phase::Compressing => ("compressing", None),
            Phase::Uploading => ("uploading", None),
            Phase::Deferred => ("deferred", Some((t("clip.deferred"), t("clip.deferred.body")))),
            Phase::Done => ("done", Some((t("clip.done"), tr_with(locale, "clip.done.body", &[("title", &p.title)])))),
            Phase::Dropped => ("failed", Some((t("app.clip.title"), tr_with(locale, "clip.dropped", &[("title", &p.title)])))),
            Phase::Failed { queued: true, why: crate::clips::Failure::UploadFailed, .. } => ("failed", Some((t("app.clip.title"), t("clip.queued")))),
            Phase::Failed { why, detail, .. } => {
                let code = json!(why).as_str().unwrap_or_default().to_owned();
                let own = format!("app.clip.err.{code}");
                let text = Some(tr(locale, &own)).filter(|s| *s != own).map_or_else(|| t(&format!("clip.err.{code}")), str::to_owned);
                let more = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
                ("failed", Some((t("app.clip.title"), text + &more)))
            }
        };
        if let Some(server) = &self.0.server {
            server.show_clip(toast, Some(p.title.as_str()).filter(|t| !t.is_empty()));
        }
        if let Some((title, body)) = note {
            self.event(Event::Notify(Note { title, body, path: "/app/clips".into() }));
        }
        self.tick();
    }

    /// The page to add in OBS to see each clip being made; None if the little server couldn't start.
    pub fn clip_toast_url(&self) -> Option<String> {
        self.0.server.as_ref().map(LocalServer::clip_toast_url)
    }

    /// Whether a Stream Deck's "Create clip" would work here.
    fn publish_caps(&self, force: bool) {
        let ready = self.connected() && self.0.obs_status.borrow().replay_active == Some(true);
        let mut m = self.m();
        let ready = ready && m.config.prefs.clip_enabled;
        if force || m.caps != Some(ready) {
            m.caps = Some(ready);
            self.0.link.send_caps(ready);
        }
    }

    // ---- Shortcuts, notifications

    /// One of `hotkey::CONTROL_ACTIONS`: what the panel's control bar does. Quiet when it works, the overlay shows it.
    pub async fn control(&self, action: &str) {
        let Some(id) = self.m().overlay_id.clone() else { return };
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let sent = self.0.api.request(Method::POST, &format!("/api/overlay/{id}/control")).json(&json!({ "action": action })).send().await;
        if sent.is_ok_and(|r| r.status().is_success()) {
            return;
        }
        let now = now_ms();
        let last = std::mem::replace(&mut self.m().control_failed, now);
        if last == 0 || now - last > 30_000 {
            self.note("control.err.title", "control.err.body", "/app");
        }
    }

    fn note(&self, title: &str, body: &str, path: &str) {
        let l = self.locale();
        self.event(Event::Notify(Note { title: tr(l, title).into(), body: tr(l, body).into(), path: path.into() }));
    }
    pub fn test_notification(&self) {
        self.note("notify.test.title", "notify.test.body", "/app/settings?tab=notifications");
    }
    pub(crate) fn update_ready(&self, version: &str) {
        let l = self.locale();
        let body = tr_with(l, "update.ready.body", &[("version", version)]);
        self.event(Event::Notify(Note { title: tr(l, "update.ready").into(), body, path: Note::UPDATE.into() }));
    }
    pub fn link_failed(&self) {
        self.note("link.failed", "link.failed.body", "/app");
    }

    /// A raid or a run of subs would bury the desktop: the first few show, the rest become one summary.
    fn notify(&self, n: Notification) {
        {
            let mut m = self.m();
            if !m.burst.take(now_ms()) {
                if !std::mem::replace(&mut m.burst_waiting, true) {
                    self.spawn(|s| async move {
                        sleep(Duration::from_secs(10)).await;
                        let more = {
                            let mut m = s.m();
                            m.burst_waiting = false;
                            m.burst.flush()
                        };
                        if more > 0 {
                            let l = s.locale();
                            let title = tr_with(l, "notify.more", &[("n", &more.to_string())]);
                            s.event(Event::Notify(Note { title, body: tr(l, "notify.more.body").into(), path: "/app/activity".into() }));
                        }
                    });
                }
                return;
            }
        }
        self.event(Event::Notify(Note { title: n.title, body: n.body, path: n.url.unwrap_or_else(|| "/app/activity".into()) }));
    }

    // ---- What happens around

    fn follow(
        &self,
        notices: mpsc::UnboundedReceiver<Notice>,
        link: mpsc::UnboundedReceiver<LinkEvent>,
        link_token: watch::Sender<Option<String>>,
        gsi: mpsc::UnboundedReceiver<Value>,
    ) {
        self.spawn(|s| s.follow_obs(notices));
        self.spawn(|s| s.follow_link(link));
        self.spawn(|s| s.follow_games(gsi));
        self.spawn(|s| s.follow_music());
        self.spawn(|s| s.follow_updates());
        self.spawn(async move |s| {
            let mut progress = s.0.clip_progress.clone();
            while progress.changed().await.is_ok() {
                let p = progress.borrow_and_update().clone();
                s.clip_news(&p);
                // The result stays on screen for a while.
                if !matches!(p.phase, Phase::Idle | Phase::Saving | Phase::Compressing | Phase::Uploading) {
                    let s = s.clone();
                    tokio::spawn(async move {
                        sleep(Duration::from_secs(12)).await;
                        s.0.clips.settle(p.seq);
                    });
                }
            }
        });
        // The link follows the session, but only once somebody is in.
        self.spawn(async move |s| {
            let mut changed = s.changed();
            loop {
                let token = s.0.token.borrow().clone().filter(|_| s.m().user.is_some());
                link_token.send_if_modified(|now| now != &token && (*now = token.clone(), true).1);
                if changed.changed().await.is_err() {
                    return;
                }
            }
        });
        self.spawn(async move |s| {
            loop {
                sleep(Duration::from_secs(120)).await;
                s.sync_texts(false).await;
                if s.0.link.is_online() {
                    s.retry_clips().await;
                }
            }
        });
    }

    /// The moment is still going on: a few seconds later the replay also holds what came after.
    fn highlight(&self) {
        self.0.link.send_reaction();
        self.spawn(|s| async move {
            sleep(Duration::from_secs(4)).await;
            if !s.clipping() {
                s.clip(false).await;
            }
        });
    }

    async fn follow_obs(self, mut notices: mpsc::UnboundedReceiver<Notice>) {
        let s = self.clone();
        let detector = Detector::start(self.0.obs.clone(), self.0.sensitivity.subscribe(), move || s.highlight());
        let mut status = self.0.obs_status.clone();
        let mut was = Status::default();
        loop {
            tokio::select! {
                notice = notices.recv() => match notice {
                    None => return,
                    Some(Notice::Event(e)) => self.0.link.send_obs_event(&e),
                    Some(Notice::Audio(level)) => {
                        if detector.audio(level) {
                            self.highlight();
                        }
                    }
                },
                r = status.changed() => {
                    if r.is_err() { return }
                    let now = status.borrow_and_update().clone();
                    if now.link == LinkState::Connected && was.link != LinkState::Connected {
                        self.m().texts.forget_written();
                        self.spawn(|s| async move { s.sync_texts(true).await });
                    }
                    if was.live() && !now.live() {
                        self.spawn(|s| async move { s.retry_clips().await });
                    }
                    was = now;
                    self.publish_caps(false);
                    self.tick();
                }
            }
        }
    }

    async fn follow_link(self, mut events: mpsc::UnboundedReceiver<LinkEvent>) {
        while let Some(event) = events.recv().await {
            match event {
                LinkEvent::Online => {
                    self.publish_caps(true);
                    self.spawn(|s| async move {
                        s.sync_texts(false).await;
                        s.retry_clips().await;
                    });
                }
                LinkEvent::Offline => {
                    self.0.music.send_replace(false);
                }
                LinkEvent::Notify(n) => self.notify(n),
                LinkEvent::Data => self.spawn(|s| async move { s.sync_texts(false).await }),
                LinkEvent::Clip { announce } => self.spawn(move |s| async move { s.clip(announce).await }),
                LinkEvent::NowPlaying(on) => {
                    self.0.music.send_replace(on);
                }
                LinkEvent::SpotifyPlay(track) => self.event(Event::Open(spotify_uri(&track))),
                LinkEvent::Action(action) => self.spawn(|s| async move {
                    if let Err(e) = s.act(action).await {
                        eprintln!("[action] {e}");
                    }
                }),
            }
            self.0.lol.send_replace(self.0.link.is_online() && self.m().config.prefs.lol_detect);
            self.tick();
        }
    }

    async fn act(&self, action: DesktopAction) -> Result<(), ObsError> {
        use DesktopAction::*;
        let obs = &self.0.obs;
        if let Some(own) = obs.ask(Job::Do(action.clone())).await {
            return own.map(drop);
        }
        match action {
            SwitchScene(scene) => obs.switch_scene(&scene).await,
            SetSourceVisible { scene, source, visible } => obs.set_source_visible(&scene, &source, visible).await,
            Recording(on) => obs.set_recording(on).await,
            Streaming(on) => obs.set_streaming(on).await,
            SaveReplay | ClipReplay => obs.save_replay().await.map(drop),
            SetInputMuted { input, muted } => obs.set_input_muted(&input, muted).await,
            SetFilterEnabled { source, filter, enabled } => obs.set_filter_enabled(&source, &filter, enabled).await,
            SetText { source, text } => match obs.set_text(&source, &text).await {
                TextStatus::Ok => Ok(()),
                _ => Err(ObsError::Failed("text_not_set")),
            },
            TriggerHotkey(name) => obs.trigger_hotkey(&name).await,
            SetVolume { input, db } => obs.set_input_volume(&input, db).await,
        }
    }

    async fn follow_games(self, mut gsi: mpsc::UnboundedReceiver<Value>) {
        let (lol, mut played) = mpsc::unbounded_channel();
        tokio::spawn(follow_lol(self.0.lol.subscribe(), lol));
        let s = self.clone();
        tokio::spawn(watch_games(self.0.games_dir.subscribe(), move || {
            if s.0.obs_status.borrow().live() && !s.clipping() {
                s.spawn(|s| async move { s.clip(false).await }); // now, while the replay still holds it
            }
        }));
        let mut cs2 = studio_core::cs2::Forwarder::default();
        loop {
            tokio::select! {
                Some(e) = played.recv() => match e {
                    LolEvent::Moment(m) if self.0.obs_status.borrow().live() => self.0.link.send_lol_moment(&m),
                    LolEvent::Moment(_) => {}
                    LolEvent::Live(line) => self.0.link.send_lol_live(&line),
                },
                Some(payload) = gsi.recv() => {
                    if self.m().config.prefs.cs2_detect && self.0.link.is_online() && let Some(line) = cs2.push(&payload, now_ms()) {
                        self.0.link.send_cs2_live(&line);
                    }
                }
                else => return,
            }
        }
    }

    async fn follow_music(self) {
        let (out, mut playing) = mpsc::unbounded_channel();
        tokio::spawn(follow_music(self.0.music.subscribe(), out));
        while let Some(np) = playing.recv().await {
            self.0.link.send_now_playing(np.as_ref());
        }
    }
}

/// Where OBS listens, looked up before each attempt: its own settings can change at any time.
fn find_target(m: &Mutex<Mutable>) -> Target {
    let detect = detect_obs();
    let ws = detect.websocket.clone();
    let mut m = m.lock().unwrap();
    m.detect = Some(detect);
    let to = &m.config.obs;
    if to.manual { Target { host: to.host.clone(), port: to.port, password: secret::open(&to.password) } } else { Target::local(ws) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Who {
    Me,
    Nobody,
    Offline,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.expect("blocking work")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::HeaderMap, routing};

    async fn until(studio: &Studio, what: &str, ready: impl Fn(&State) -> bool) -> State {
        let mut changed = studio.changed();
        for _ in 0..100 {
            let state = studio.state();
            if ready(&state) {
                return state;
            }
            let _ = tokio::time::timeout(Duration::from_millis(100), changed.changed()).await;
        }
        panic!("never {what}: {:?}", studio.state());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn from_the_first_run_to_signing_out() {
        let me = async |headers: HeaderMap| {
            let known = headers.get("cookie").is_some_and(|c| c.to_str().unwrap().contains("trigglow_session=tok"));
            if known { Ok(Json(json!({ "displayName": "Ana", "overlayId": "ov1", "locale": "ca" }))) } else { Err(StatusCode::UNAUTHORIZED) }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://localhost:{}", listener.local_addr().unwrap().port());
        let page = format!("{origin}/link?code=AB");
        let app = Router::new()
            .route("/auth/plugin/start", routing::post(async move || Json(json!({ "deviceCode": "d", "verificationUrl": page }))))
            .route("/auth/plugin/poll", routing::get(async || Json(json!({ "status": "approved", "token": "tok" }))))
            .route("/auth/me", routing::get(me))
            .route("/api/profile", routing::get(me))
            .route("/api/overlay-packs/staged", routing::post(async |pack: String| (StatusCode::CREATED, Json(json!({ "id": pack })))));
        let late_app = app.clone();
        tokio::spawn(async move { axum::serve(listener, app).await });

        let dir = std::env::temp_dir().join(format!("trigglow-app-{}", std::process::id()));
        let options = |api: &str| Options {
            data_dir: dir.clone(),
            assets: PathBuf::new(),
            ffmpeg: "ffmpeg".into(),
            api: api.into(),
            web: origin.clone(),
            trust: Trust { dev: false, localhost: true },
            os_locale: Some("es-ES".into()),
            installed: None,
            engine: false,
        };
        let (studio, mut events) = Studio::start(options(&origin)).await;
        let state = until(&studio, "in the first setup", |s| s.view == View::Onboarding).await;
        assert_eq!((state.locale, state.user), (Locale::Es, None));

        studio.sign_in();
        // Signing in doesn't leave the setup, and the account's language takes over.
        let state = until(&studio, "signed in", |s| s.user.is_some() && s.locale == Locale::Ca).await;
        assert_eq!((state.view, state.sign_in, state.user.as_deref()), (View::Onboarding, SignIn::Idle, Some("Ana")));
        assert_eq!(studio.overlays().len(), OVERLAYS.len());
        assert_eq!(events.recv().await, Some(Event::Open(format!("{origin}/link?code=AB"))));
        assert_eq!(events.recv().await, Some(Event::Session(Some("tok".into()))));
        // A pack opened meanwhile waits for the panel.
        let pack = dir.join("a.overlaytrigglow");
        std::fs::write(&pack, "p 1").unwrap();
        studio.open_packs(vec![pack.clone()]);
        studio.finish_onboarding().await;
        assert_eq!(studio.state().view, View::Panel);
        assert_eq!(events.recv().await, Some(Event::Page("/app/collections?pack=p+1".into())));
        studio.open_packs(vec![dir.join("gone.overlaytrigglow"), pack]);
        assert!(matches!(events.recv().await, Some(Event::Notify(n)) if n.path == "/app/collections"));
        assert!(matches!(events.recv().await, Some(Event::Page(_))));

        // What its pages framed in the panel ask.
        let ask = async |op: &str, arg: Value| studio.frame_ask(op, arg).await;
        let state = ask("setPrefs", json!({ "clipTitle": "x", "clipQuality": "720p", "autoHighlights": "off", "closeToTray": "no" })).await.unwrap();
        assert_eq!((&state["clip"]["title"], &state["clip"]["quality"], &state["obs"]["hint"].is_string()), (&json!("x"), &json!("720p"), &true));
        assert_eq!(ask("obsDockInstall", json!({ "url": "https://example.com/dock/chat" })).await, Ok(json!({ "status": "invalid_url" })));
        assert_eq!(ask("obsStreamSetup", json!({ "server": "rtmp://x/live", "key": "mine" })).await, Ok(json!({ "status": "invalid" })));
        assert_eq!(ask("obsVideoFit", json!({ "maxLines": 1080, "maxFps": 60 })).await, Ok(json!({ "status": "obs_not_connected" })));
        assert!(ask("relaunch", Value::Null).await.is_err());

        // The next time it opens: straight in; without a connection, it says so and tries again.
        let (again, _events) = Studio::start(options(&origin)).await;
        until(&again, "back in the panel", |s| s.view == View::Panel).await;
        let late = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        let (offline, _events) = Studio::start(options(&format!("http://localhost:{}", late.port()))).await;
        until(&offline, "offline", |s| s.view == View::SignIn && !s.reachable).await;
        let late = tokio::net::TcpListener::bind(late).await.unwrap();
        tokio::spawn(async move { axum::serve(late, late_app).await });
        until(&offline, "in once there is a network", |s| s.view == View::Panel && s.reachable).await;

        studio.sign_out().await;
        let state = studio.state();
        // The language stays: it was the last one used here.
        assert_eq!((state.view, state.user, state.locale), (View::SignIn, None, Locale::Ca));
        assert_eq!(events.recv().await, Some(Event::Session(None)));
        assert!(!session_file(&dir).exists() && studio.overlays().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
