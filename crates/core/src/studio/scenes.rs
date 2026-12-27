//! The scene collections (`<data>/studio/scenes.json`, the same file as the Electron app's), rebuilt into the engine on
//! start.
//!
//! The model is OBS's: sources are shared, scenes hold items that point at a source by name with their own transform.
//! Desktop audio and the mic are sources on an output channel, heard in every scene.
use super::settings::TRANSITIONS;
use super::{cut16, is_hex, is_id, list, num, object};
use crate::hotkey::{is_valid_accelerator, is_valid_hold_key};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Overlay {
    Alerts,
    Chat,
    Activity,
    Goals,
    Quests,
    Giveaway,
    Loyalty,
    Music,
    Credits,
    Emotes,
}

impl Overlay {
    /// With what follows /overlay/<id> in their addresses, and the fixed names of their sources.
    pub const ALL: [(Overlay, &str, &str, &str); 10] = [
        (Overlay::Alerts, "alerts", "", "Trigglow Alerts"),
        (Overlay::Chat, "chat", "/chat", "Trigglow Chat"),
        (Overlay::Activity, "activity", "/activity", "Trigglow Activity"),
        (Overlay::Goals, "goals", "/goals", "Trigglow Goals"),
        (Overlay::Quests, "quests", "/quests", "Trigglow Quests"),
        (Overlay::Giveaway, "giveaway", "/giveaway", "Trigglow Giveaways"),
        (Overlay::Loyalty, "loyalty", "/loyalty", "Trigglow Loyalty"),
        (Overlay::Music, "music", "/music-requests", "Trigglow Music"),
        (Overlay::Credits, "credits", "/credits", "Trigglow Credits"),
        (Overlay::Emotes, "emotes", "/emotes", "Trigglow Emotes"),
    ];
    /// The ones of a ready-made "Trigglow" scene, bottom to top.
    pub const SCENE: [Overlay; 5] = [Overlay::Activity, Overlay::Goals, Overlay::Chat, Overlay::Emotes, Overlay::Alerts];

    fn row(self) -> &'static (Overlay, &'static str, &'static str, &'static str) {
        &Overlay::ALL[Overlay::ALL.iter().position(|o| o.0 == self).expect("they are all there")]
    }
    pub fn id(self) -> &'static str {
        self.row().1
    }
    pub fn suffix(self) -> &'static str {
        self.row().2
    }
    pub fn source_name(self) -> &'static str {
        self.row().3
    }
    /// Where the panel has its settings.
    pub fn page(self) -> &'static str {
        match self {
            Overlay::Alerts => "/app/triggers",
            Overlay::Chat => "/app/chat-overlay",
            Overlay::Activity => "/app/activity-overlay",
            Overlay::Goals => "/app/goals-overlay",
            Overlay::Quests => "/app/quests",
            Overlay::Giveaway => "/app/giveaways",
            Overlay::Loyalty => "/app/loyalty",
            Overlay::Music => "/app/music-requests",
            Overlay::Credits => "/app/credits-overlay",
            Overlay::Emotes => "/app/emotes-overlay",
        }
    }
    pub fn parse(id: &str) -> Option<Overlay> {
        Overlay::ALL.iter().find(|o| o.1 == id).map(|o| o.0)
    }
}

/// The filters it offers, by the engine's id, with their name's key in obs-filters' own texts.
pub const VIDEO_FILTERS: [(&str, &str); 12] = [
    ("color_filter_v2", "ColorFilter"),
    ("chroma_key_filter_v2", "ChromaKeyFilter"),
    ("color_key_filter_v2", "ColorKeyFilter"),
    ("luma_key_filter_v2", "LumaKeyFilter"),
    ("crop_filter", "CropFilter"),
    ("sharpness_filter_v2", "SharpnessFilter"),
    ("scroll_filter", "ScrollFilter"),
    ("mask_filter_v2", "MaskFilter"),
    ("scale_filter", "ScaleFilter"),
    ("clut_filter", "ColorGradeFilter"),
    ("gpu_delay", "GPUDelayFilter"),
    ("async_delay_filter", "AsyncDelayFilter"),
];
pub const AUDIO_FILTERS: [(&str, &str); 8] = [
    ("noise_suppress_filter_v2", "NoiseSuppress"),
    ("noise_gate_filter", "NoiseGate"),
    ("gain_filter", "Gain"),
    ("compressor_filter", "Compressor"),
    ("limiter_filter", "Limiter"),
    ("expander_filter", "Expander"),
    ("basic_eq_filter", "3BandEq"),
    ("invert_polarity_filter", "InvertPolarity"),
];

pub(crate) fn is_filter(id: &str) -> bool {
    VIDEO_FILTERS.iter().chain(&AUDIO_FILTERS).any(|(known, _)| *known == id)
}

/// `key="value"` lines of the engine's own texts: names of sources and filters, labels of their properties.
pub fn parse_locale(text: &str) -> HashMap<String, String> {
    let line = |l: &str| {
        let (key, value) = l.trim_end().split_once('=')?;
        let value = value.strip_prefix('"')?.strip_suffix('"')?;
        let plain = !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
        plain.then(|| (key.to_owned(), value.replace("\\n", " ").replace("\\\"", "\"")))
    };
    text.lines().filter_map(line).collect()
}

/// Those texts call the app OBS; here it is this one.
pub fn own_brand(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("OBS") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 3..];
        let after = [" Studio", "-Studio"].iter().find_map(|s| after.strip_prefix(s)).unwrap_or(after);
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if out.ends_with(word) || after.starts_with(word) {
            out.push_str("OBS");
            rest = &rest[at + 3..];
        } else {
            out.push_str("Trigglow Studio");
            rest = after;
        }
    }
    out + rest
}

/// A name for the engine, which never changes: what the streamer writes is only a label, so renaming breaks nothing
/// that points at a source.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}", crate::random_hex(6))
}

pub type Settings = Map<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}
impl Size {
    pub const fn new(width: f64, height: f64) -> Size {
        Size { width, height }
    }
}

/// The canvas collections had before it followed the screen.
pub const CANVAS: Size = Size::new(1920., 1080.);
/// The alerts are always centred: only their size can change. This one, on a 1080p canvas.
pub const ALERTS_SIZE: Size = Size::new(700., 440.);

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Filter {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub enabled: bool,
    pub settings: Settings,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// See [`new_id`]; never shown.
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub settings: Settings,
    /// Linear, 0 to 20 (what OBS calls "mul").
    pub volume: f64,
    pub muted: bool,
    /// Heard in every scene (desktop audio, mic): an output channel instead of an item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    /// Its address is made again from the account on every start, never read from disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigglow: Option<Overlay>,
    /// In the order they apply.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    /// 1: only monitored; 2: monitored and in the output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_ms: Option<i32>,
    #[serde(skip_serializing_if = "is_false")]
    pub mono: bool,
    /// The audio tracks 1–6 it goes to, as bits; None: all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tracks: Option<u8>,
}

/// Pixels of the source cut from each side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Crop {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Crop {
    /// None if it cuts nothing.
    pub fn read(v: &Value) -> Option<Crop> {
        let side = |k: &str| num(&v[k], 0., 0., 16384.) as u32;
        let crop = Crop { left: side("left"), top: side("top"), right: side("right"), bottom: side("bottom") };
        (crop != Crop::default()).then_some(crop)
    }
}

/// The box it is fitted into, and how (`obs_bounds_type`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Bounds {
    pub width: f64,
    pub height: f64,
    #[serde(rename = "type")]
    pub kind: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Only while it is open; 0 from disk.
    #[serde(skip)]
    pub id: u32,
    /// The name of a source, or of another scene.
    pub source: String,
    pub visible: bool,
    pub x: f64,
    pub y: f64,
    /// Negative: flipped.
    pub scale_x: f64,
    pub scale_y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// Degrees, clockwise, around its top left corner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<Crop>,
    /// Not to be moved on the preview.
    #[serde(skip_serializing_if = "is_false")]
    pub locked: bool,
    /// The folder it is listed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl Item {
    pub fn new(source: &str) -> Item {
        Item { id: 0, source: source.to_owned(), visible: true, x: 0., y: 0., scale_x: 1., scale_y: 1., bounds: None, rotation: None, crop: None, locked: false, folder: None }
    }
}

/// Only a way to list, hide and lock some items together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "is_false")]
    pub closed: bool,
}

/// How this scene comes in, instead of the usual way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SceneTransition {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub ms: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub items: Vec<Item>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<Folder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<SceneTransition>,
}

/// By ids, so renaming keeps them: `scene:<scene>` goes to it, `show:<scene>:<source>` and `hide:…` that item,
/// `mute:<source>` and `unmute:…`, and while held `ptt:<source>` (push to talk) and `ptm:…` (push to mute).
pub type Hotkeys = BTreeMap<String, String>;

fn is_hotkey(key: &str) -> bool {
    let parts: Vec<_> = key.split(':').collect();
    let (scene, source) = (|s: &str| is_hex(s, "scn-", 12), |s: &str| is_hex(s, "src-", 12));
    match parts[..] {
        ["scene", id] => scene(id),
        ["show" | "hide", of, id] => scene(of) && (source(id) || scene(id)),
        ["mute" | "unmute" | "ptt" | "ptm", id] => source(id),
        _ => false,
    }
}
pub fn is_held(key: &str) -> bool {
    key.starts_with("ptt:") || key.starts_with("ptm:")
}

pub fn clean_hotkeys(raw: &Value) -> Hotkeys {
    let known = |(k, v): (&String, &Value)| {
        let keys = v.as_str()?;
        let valid = if is_held(k) { is_valid_hold_key(keys) } else { is_valid_accelerator(keys) };
        (is_hotkey(k) && valid).then(|| (k.clone(), keys.to_owned()))
    };
    raw.as_object().into_iter().flatten().take(2000).filter_map(known).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Collection {
    version: u8,
    /// What the positions are measured on.
    pub canvas: Size,
    pub current: String,
    pub sources: Vec<Source>,
    pub scenes: Vec<Scene>,
    #[serde(skip_serializing_if = "Hotkeys::is_empty")]
    pub hotkeys: Hotkeys,
}

impl Collection {
    pub fn new(canvas: Size, current: String, sources: Vec<Source>, scenes: Vec<Scene>, hotkeys: Hotkeys) -> Collection {
        Collection { version: 1, canvas, current, sources, scenes, hotkeys }
    }
}

/// 16:9 at the tallest of the usual heights the screen has, in its own pixels; never below 1080p.
pub fn canvas_for(screen_height: u32) -> Size {
    let height = [2160, 1440, 1080].into_iter().find(|h| screen_height >= *h).unwrap_or(1080) as f64;
    Size::new((height * 16. / 9.).round(), height)
}

pub fn alerts_size(canvas: Size) -> Size {
    let k = canvas.height / CANVAS.height;
    Size::new((ALERTS_SIZE.width * k).round(), (ALERTS_SIZE.height * k).round())
}

pub fn centred(size: Size, canvas: Size) -> (f64, f64) {
    (((canvas.width - size.width) / 2.).round(), ((canvas.height - size.height) / 2.).round())
}

/// None when nothing usable is left.
pub fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw.chars().filter(|c| *c >= ' ').collect();
    let name = cut16(name.trim(), 80);
    (!name.is_empty()).then(|| name.to_owned())
}

/// `base`, or `base 2`, `base 3`…: sources and scenes are found by name.
pub fn unique_name<'a>(base: &str, taken: impl IntoIterator<Item = &'a str>) -> String {
    let taken: HashSet<_> = taken.into_iter().collect();
    let names = std::iter::once(base.to_owned()).chain((2..).map(|n| format!("{base} {n}")));
    names.into_iter().find(|n| !taken.contains(n.as_str())).expect("they never end")
}

fn scale(v: &Value) -> f64 {
    let n = num(v, 1., -100., 100.);
    if n.abs() >= 0.01 {
        n
    } else if n < 0. {
        -0.01
    } else {
        0.01
    }
}

/// Whether `inner` is `outer` or shows somewhere inside it: adding `outer` to `inner` would never end.
pub fn scene_contains(scenes: &[Scene], outer: &str, inner: &str) -> bool {
    let (mut seen, mut left) = (HashSet::new(), vec![outer]);
    while let Some(name) = left.pop() {
        if name == inner {
            return true;
        }
        if seen.insert(name) {
            let scene = scenes.iter().find(|s| s.name == name);
            left.extend(scene.into_iter().flat_map(|s| &s.items).map(|i| i.source.as_str()).filter(|n| scenes.iter().any(|s| s.name == *n)));
        }
    }
    false
}

/// What the starter collection is called, in the streamer's language.
pub struct DefaultNames<'a> {
    pub scene: &'a str,
    pub display: &'a str,
    pub game: &'a str,
    pub desktop: &'a str,
    pub mic: &'a str,
}

/// The engine's ids for the usual sources: each system has its own.
pub struct Kinds {
    pub display: &'static str,
    /// Linux has no capture of games: the screen shows them.
    pub game: Option<&'static str>,
    pub desktop: &'static str,
    pub mic: &'static str,
    pub text: &'static str,
    pub camera: &'static str,
    /// Everything it offers to add.
    pub all: &'static [&'static str],
}
pub const WINDOWS: Kinds = Kinds {
    display: "monitor_capture",
    game: Some("game_capture"),
    desktop: "wasapi_output_capture",
    mic: "wasapi_input_capture",
    text: "text_gdiplus_v3",
    camera: "dshow_input",
    all: &[
        "game_capture",
        "monitor_capture",
        "window_capture",
        "dshow_input",
        "wasapi_input_capture",
        "wasapi_output_capture",
        "wasapi_process_output_capture",
        "image_source",
        "slideshow",
        "ffmpeg_source",
        "text_gdiplus_v3",
        "browser_source",
        "color_source_v3",
    ],
};
pub const LINUX: Kinds = Kinds {
    display: "xshm_input_v2",
    game: None,
    desktop: "pulse_output_capture",
    mic: "pulse_input_capture",
    text: "text_ft2_source_v2",
    camera: "v4l2_input",
    all: &[
        "pipewire-screen-capture-source",
        "xshm_input_v2",
        "xcomposite_input",
        "v4l2_input",
        "pulse_input_capture",
        "pulse_output_capture",
        "image_source",
        "slideshow",
        "ffmpeg_source",
        "text_ft2_source_v2",
        "browser_source",
        "color_source_v3",
    ],
};
pub const HERE: Kinds = if cfg!(windows) { WINDOWS } else { LINUX };

/// The first time: one scene with the screen, the game over it and the alerts, plus the desktop's audio and the mic.
pub fn default_collection(n: &DefaultNames, kinds: &Kinds, canvas: Size) -> Collection {
    let source = |name: &str, kind: &str, settings: Value, channel| Source {
        id: new_id("src"),
        name: name.into(),
        kind: kind.into(),
        settings: object(&settings),
        volume: 1.,
        channel,
        ..Default::default()
    };
    // Whatever the size of the screen or the game.
    let fitted = |name: &str| Item { bounds: Some(Bounds { width: canvas.width, height: canvas.height, kind: 2 }), ..Item::new(name) };
    let alerts = Overlay::Alerts.source_name();
    let size = alerts_size(canvas);
    let (x, y) = centred(size, canvas);
    let mut sources = vec![source(n.display, kinds.display, json!({ "monitor": 0 }), None)];
    let mut items = vec![fitted(n.display)];
    if let Some(game) = kinds.game {
        sources.push(source(n.game, game, json!({ "capture_mode": "any_fullscreen" }), None));
        items.push(fitted(n.game));
    }
    let browser = json!({ "width": size.width as u32, "height": size.height as u32, "shutdown": false });
    sources.push(Source { trigglow: Some(Overlay::Alerts), ..source(alerts, "browser_source", browser, None) });
    items.push(Item { x, y, ..Item::new(alerts) });
    let device = || json!({ "device_id": "default" });
    sources.extend([source(n.desktop, kinds.desktop, device(), Some(1)), source(n.mic, kinds.mic, device(), Some(3))]);
    let scene = Scene { id: new_id("scn"), name: n.scene.into(), items, folders: Vec::new(), transition: None };
    Collection::new(canvas, n.scene.into(), sources, vec![scene], Hotkeys::new())
}

/// The alerts source at its size, times the item's scale.
fn shown_size(alerts: &Source, scale_x: f64, scale_y: f64) -> Size {
    let side = |k: &str, d, max| num(alerts.settings.get(k).unwrap_or(&Value::Null), d, 1., max);
    Size::new(side("width", ALERTS_SIZE.width, 3840.) * scale_x, side("height", ALERTS_SIZE.height, 2160.) * scale_y)
}

/// The name, once per list.
fn name_of(v: &Value) -> Option<String> {
    clean_name(v["name"].as_str()?)
}

fn read_filters(raw: &Value) -> Vec<Filter> {
    let mut out: Vec<Filter> = Vec::new();
    for f in list(raw).iter().take(30) {
        let (Some(name), Some(kind)) = (name_of(f), f["type"].as_str().filter(|t| is_filter(t))) else { continue };
        if !out.iter().any(|x| x.name == name) {
            out.push(Filter { kind: kind.into(), name, enabled: f["enabled"] != false, settings: object(&f["settings"]) });
        }
    }
    out
}

/// A collection read from disk, safe to rebuild: whatever is malformed, repeated or points nowhere is dropped, and the
/// alerts are centred. None when nothing usable is left.
pub fn read_collection(r: &Value) -> Option<Collection> {
    if r["version"] != 1 || !r["sources"].is_array() || !r["scenes"].is_array() {
        return None;
    }
    // Files from before the canvas followed the screen don't say theirs.
    let (w, h) = (num(&r["canvas"]["width"], 0., 0., 7680.), num(&r["canvas"]["height"], 0., 0., 4320.));
    let canvas = if w >= 640. && h >= 360. { Size::new(w.round(), h.round()) } else { CANVAS };
    let (mut names, mut ids, mut channels) = (HashSet::new(), HashSet::new(), HashSet::new());
    let mut fresh_id = |v: &Value, prefix: &str| {
        let kept = v.as_str().filter(|id| is_hex(id, &format!("{prefix}-"), 12) && !ids.contains(*id));
        let id = kept.map_or_else(|| new_id(prefix), str::to_owned);
        ids.insert(id.clone());
        id
    };
    let mut sources: Vec<Source> = Vec::new();
    for s in list(&r["sources"]).iter().take(200) {
        let (Some(name), Some(kind)) = (name_of(s), s["type"].as_str()) else { continue };
        // Some of Linux's have a hyphen.
        if names.contains(&name) || !is_id(&kind.replace('-', "_"), 64) {
            continue;
        }
        let trigglow = s["trigglow"].as_str().and_then(Overlay::parse);
        if !s["trigglow"].is_null() && (trigglow.is_none() || kind != "browser_source") {
            continue;
        }
        let channel = s["channel"].as_u64().filter(|c| (1..=6).contains(c)).map(|c| c as u8);
        if !s["channel"].is_null() && !channel.is_some_and(|c| channels.insert(c)) {
            continue;
        }
        let mut settings = object(&s["settings"]);
        if trigglow.is_some() {
            settings.remove("url");
        }
        names.insert(name.clone());
        sources.push(Source {
            id: fresh_id(&s["id"], "src"),
            name,
            kind: kind.into(),
            settings,
            volume: num(&s["volume"], 1., 0., 20.),
            muted: s["muted"] == true,
            channel,
            trigglow,
            filters: read_filters(&s["filters"]),
            monitoring: s["monitoring"].as_u64().filter(|m| matches!(m, 1 | 2)).map(|m| m as u8),
            sync_ms: Some(num(&s["syncMs"], 0., -950., 20000.).round() as i32).filter(|ms| *ms != 0),
            mono: s["mono"] == true,
            tracks: s["tracks"].as_u64().filter(|t| *t < 63).map(|t| t as u8),
        });
    }
    // Their names first: an item can show a scene that comes later.
    let mut found = Vec::new();
    for sc in list(&r["scenes"]).iter().take(100) {
        if let Some(name) = name_of(sc).filter(|n| sc["items"].is_array() && !names.contains(n)) {
            names.insert(name.clone());
            found.push((name, sc));
        }
    }
    let is_scene = |name: &str| found.iter().any(|(n, _)| n == name);
    let mut scenes = Vec::new();
    for (name, sc) in &found {
        let mut folders: Vec<Folder> = Vec::new();
        for f in list(&sc["folders"]).iter().take(200) {
            let (Some(name), Some(id)) = (name_of(f), f["id"].as_str().filter(|id| is_hex(id, "fld-", 12))) else { continue };
            if !folders.iter().any(|x| x.id == id) {
                folders.push(Folder { id: id.into(), name, closed: f["closed"] == true });
            }
        }
        let mut items = Vec::new();
        for it in list(&sc["items"]).iter().take(200) {
            let Some(shows) = it["source"].as_str() else { continue };
            let source = sources.iter().find(|s| s.name == shows && s.channel.is_none());
            if source.is_none() && (!is_scene(shows) || shows == name) {
                continue;
            }
            let at = |k: &str| num(&it[k], 0., -100_000., 100_000.);
            let b = &it["bounds"];
            let mut item = Item {
                id: 0,
                source: shows.into(),
                visible: it["visible"] != false,
                x: at("x"),
                y: at("y"),
                scale_x: scale(&it["scaleX"]),
                scale_y: scale(&it["scaleY"]),
                bounds: b.is_object().then(|| Bounds {
                    width: num(&b["width"], CANVAS.width, 1., 16384.),
                    height: num(&b["height"], CANVAS.height, 1., 16384.),
                    kind: num(&b["type"], 2., 0., 6.) as u8,
                }),
                rotation: Some(num(&it["rotation"], 0., -360., 360.)).filter(|r| *r != 0.),
                crop: Crop::read(&it["crop"]),
                locked: it["locked"] == true,
                folder: it["folder"].as_str().filter(|id| folders.iter().any(|f| f.id == *id)).map(Into::into),
            };
            if let Some(alerts) = source.filter(|s| s.trigglow == Some(Overlay::Alerts)) {
                // Centred and upright: only the size can change.
                (item.scale_x, item.scale_y) = (item.scale_x.abs(), item.scale_y.abs());
                (item.rotation, item.crop) = (None, None);
                let size = shown_size(alerts, item.scale_x, item.scale_y);
                (item.x, item.y) = centred(Size::new(size.width.trunc(), size.height.trunc()), canvas);
            }
            items.push(item);
        }
        folders.retain(|f| items.iter().any(|i| i.folder.as_ref() == Some(&f.id)));
        let t = &sc["transition"];
        let transition = TRANSITIONS.iter().find(|k| t["type"] == **k).map(|k| SceneTransition { kind: k, ms: num(&t["ms"], 300., 50., 5000.).round() as u32 });
        scenes.push(Scene { id: fresh_id(&sc["id"], "scn"), name: name.clone(), items, folders, transition });
    }
    // A scene inside itself would never end: the nested ones go back one by one, and the one that closes a loop goes.
    let mut kept: Vec<Scene> = scenes.iter().map(|s| Scene { items: Vec::new(), ..s.clone() }).collect();
    for (i, scene) in scenes.iter_mut().enumerate() {
        scene.items.retain(|item| {
            if !is_scene(&item.source) {
                return true;
            }
            let fits = !scene_contains(&kept, &item.source, &scene.name);
            if fits {
                kept[i].items.push(item.clone());
            }
            fits
        });
    }
    let first = scenes.first()?.name.clone();
    let current = r["current"].as_str().filter(|c| is_scene(c)).map_or(first, Into::into);
    Some(Collection::new(canvas, current, sources, scenes, clean_hotkeys(&r["hotkeys"])))
}

/// The same layout on another canvas; the alerts stay centred.
pub fn rescale_collection(mut c: Collection, to: Size) -> Collection {
    if c.canvas == to {
        return c;
    }
    let (kx, k) = (to.width / c.canvas.width, to.height / c.canvas.height);
    let alerts = c.sources.iter().find(|s| s.trigglow == Some(Overlay::Alerts));
    for item in c.scenes.iter_mut().flat_map(|s| &mut s.items) {
        (item.x, item.y) = (item.x * kx, item.y * k);
        match &mut item.bounds {
            Some(b) => (b.width, b.height) = (b.width * kx, b.height * k),
            None => (item.scale_x, item.scale_y) = (item.scale_x * k, item.scale_y * k),
        }
        if let Some(alerts) = alerts.filter(|a| a.name == item.source) {
            (item.x, item.y) = centred(shown_size(alerts, item.scale_x, item.scale_y), to);
        }
    }
    c.canvas = to;
    c
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const NAMES: DefaultNames = DefaultNames { scene: "Main", display: "Display", game: "Game", desktop: "Desktop audio", mic: "Mic" };
    const QHD: Size = Size::new(2560., 1440.);

    fn starter(canvas: Size) -> Collection {
        default_collection(&NAMES, &WINDOWS, canvas)
    }
    fn json(c: &Collection) -> Value {
        serde_json::to_value(c).unwrap()
    }
    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.source.as_str()).collect()
    }
    /// How far the middle of the alerts is from the canvas's.
    fn off_centre(c: &Collection) -> f64 {
        let alerts = c.sources.iter().find(|s| s.trigglow == Some(Overlay::Alerts)).unwrap();
        let item = c.scenes[0].items.iter().find(|i| i.source == alerts.name).unwrap();
        let size = shown_size(alerts, item.scale_x, item.scale_y);
        (item.x + size.width / 2. - c.canvas.width / 2.).abs().max((item.y + size.height / 2. - c.canvas.height / 2.).abs())
    }

    #[test]
    fn the_starter_collection_is_read_as_written() {
        for kinds in [&WINDOWS, &LINUX] {
            let c = default_collection(&NAMES, kinds, CANVAS);
            assert_eq!(read_collection(&json(&c)), Some(c));
        }
        assert!(off_centre(&starter(CANVAS)) < 1. && off_centre(&starter(QHD)) < 1.);
        assert_eq!(centred(Size::new(600., 300.), QHD), (980., 570.));
    }

    #[test]
    fn junk_and_saved_overlay_addresses_are_dropped() {
        let raw = json!({
            "version": 1, "current": "Nope",
            "sources": [
                { "name": "Cam", "type": "dshow_input", "settings": {}, "volume": 99, "muted": "yes" },
                { "name": "Cam", "type": "dshow_input", "settings": {} },
                { "name": "Bad type", "type": "Rm -rf", "settings": {} },
                { "name": "Trigglow Alerts", "type": "browser_source", "settings": { "url": "https://evil.example", "width": 800, "height": 400 }, "trigglow": "alerts" },
                { "name": "Fake overlay", "type": "image_source", "settings": {}, "trigglow": "alerts" },
                { "name": "Mic", "type": "wasapi_input_capture", "settings": {}, "channel": 3 },
                { "name": "Mic 2", "type": "wasapi_input_capture", "settings": {}, "channel": 3 },
            ],
            "scenes": [
                { "name": "S", "items": [{ "source": "Cam", "x": 5 }, { "source": "Ghost" }, { "source": "Mic" }, { "source": "Trigglow Alerts", "x": 0, "y": 0, "rotation": 45, "scaleX": -1 }] },
                { "name": "S", "items": [] },
                { "name": "Cam", "items": [] },
            ],
        });
        let c = read_collection(&raw).unwrap();
        assert_eq!(c.sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Cam", "Trigglow Alerts", "Mic"]);
        assert_eq!((c.sources[0].volume, c.sources[0].muted, c.sources[1].settings.get("url")), (20., false, None));
        assert_eq!((c.scenes.len(), c.current.as_str(), c.canvas), (1, "S", CANVAS));
        assert_eq!(names(&c.scenes[0].items), ["Cam", "Trigglow Alerts"]);
        let alerts = &c.scenes[0].items[1];
        assert_eq!(((alerts.x, alerts.y), alerts.rotation, alerts.scale_x), (centred(Size::new(800., 400.), CANVAS), None, 1.));
        for nothing in [Value::Null, json!({ "version": 2, "sources": [], "scenes": [] }), json!({ "version": 1, "sources": [], "scenes": [] })] {
            assert_eq!(read_collection(&nothing), None);
        }
    }

    #[test]
    fn names_are_clean_and_unique() {
        assert_eq!(clean_name("  Hi\u{7} ").as_deref(), Some("Hi"));
        assert_eq!(clean_name("   "), None);
        assert_eq!(clean_name(&"ñ".repeat(90)).unwrap().chars().count(), 80);
        assert_eq!(unique_name("Scene", ["Scene", "Scene 2"]), "Scene 3");
        assert_eq!(unique_name("New", []), "New");
    }

    #[test]
    fn filters_scenes_inside_others_and_shortcuts() {
        let raw = json!({
            "version": 1, "current": "A",
            "sources": [{ "id": "src-0123456789ab", "name": "Cam", "type": "dshow_input", "settings": {}, "syncMs": 99999, "monitoring": 2, "mono": true, "filters": [
                { "type": "noise_suppress_filter_v2", "name": "NS", "settings": { "method": "rnnoise" } },
                { "type": "noise_suppress_filter_v2", "name": "NS" },
                { "type": "vst_filter", "name": "VST" },
                { "type": "gain_filter", "name": "Gain", "enabled": false, "settings": [] },
            ] }],
            "scenes": [
                { "id": "bad", "name": "A", "items": [{ "source": "B" }, { "source": "Cam", "scaleX": -1, "rotation": 90, "crop": { "left": 10, "top": -4 }, "locked": true }] },
                { "name": "B", "items": [{ "source": "A" }, { "source": "B" }], "transition": { "type": "slide", "ms": 9 } },
            ],
            "hotkeys": { "ptt:src-0123456789ab": "Mouse4", "mute:src-0123456789ab": "Mouse4", "mute:nobody": "Ctrl+M", "unmute:src-0123456789ab": "Ctrl+M" },
        });
        let c = read_collection(&raw).unwrap();
        let cam = &c.sources[0];
        assert_eq!((cam.id.as_str(), cam.sync_ms, cam.monitoring, cam.mono), ("src-0123456789ab", Some(20000), Some(2), true));
        assert_eq!(cam.filters.iter().map(|f| (f.name.as_str(), f.enabled, f.settings.len())).collect::<Vec<_>>(), [("NS", true, 1), ("Gain", false, 0)]);
        assert!(is_hex(&c.scenes[0].id, "scn-", 12));
        assert_eq!(names(&c.scenes[0].items), ["B", "Cam"]);
        assert!(c.scenes[1].items.is_empty(), "B showing A, which shows B, or itself");
        assert_eq!(c.scenes[1].transition, Some(SceneTransition { kind: "slide", ms: 50 }));
        let item = &c.scenes[0].items[1];
        assert_eq!((item.scale_x, item.rotation, item.crop, item.locked), (-1., Some(90.), Some(Crop { left: 10, ..Default::default() }), true));
        assert!(scene_contains(&c.scenes, "A", "B") && !scene_contains(&c.scenes, "B", "A"));
        assert_eq!(c.hotkeys.keys().collect::<Vec<_>>(), ["ptt:src-0123456789ab", "unmute:src-0123456789ab"]);
        assert_eq!(read_collection(&json(&c)), Some(c));
    }

    #[test]
    fn the_engines_texts() {
        let texts = parse_locale("ColorFilter=\"Corrección de color\"\r\n# comment\r\nGain=\"Ganancia\"\r\nBad line");
        assert_eq!((texts["ColorFilter"].as_str(), texts["Gain"].as_str(), texts.len()), ("Corrección de color", "Ganancia", 2));
        for (from, to) in [
            ("Control audio via OBS", "Control audio via Trigglow Studio"),
            ("Use Input (OBS) Sample Rate", "Use Input (Trigglow Studio) Sample Rate"),
            ("Network Audio/Video in OBS-Studio", "Network Audio/Video in Trigglow Studio"),
            ("OBSBasic and NOBS", "OBSBasic and NOBS"),
            ("Corrección de color", "Corrección de color"),
        ] {
            assert_eq!(own_brand(from), to);
        }
    }

    #[test]
    fn another_canvas_keeps_the_layout() {
        for (screen, height) in [(1440, 1440.), (1600, 1440.), (2160, 2160.), (900, 1080.)] {
            assert_eq!(canvas_for(screen).height, height);
        }
        let big = rescale_collection(starter(CANVAS), QHD);
        assert_eq!(big.scenes[0].items[0].bounds, Some(Bounds { width: 2560., height: 1440., kind: 2 }), "the screen still fills it");
        assert!(off_centre(&big) < 1.);
        assert_eq!(rescale_collection(big.clone(), QHD), big);
        let mut old = json(&starter(CANVAS));
        old.as_object_mut().unwrap().remove("canvas");
        assert_eq!(read_collection(&old).unwrap().canvas, CANVAS);
    }
}
