//! An OBS Studio or Streamlabs Desktop scene collection as one of ours, with a report of what came as it was, what was
//! converted and what couldn't come. Nothing here writes to the files of the other two.
use super::scenes::*;
use super::settings::valid_server;
use super::{cut16, list, object};
use crate::hotkey::{is_valid_accelerator, is_valid_hold_key};
use crate::ini::Ini;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use url::Url;

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// It couldn't come; otherwise it came converted.
    pub lost: bool,
    /// Its text is `import.note.<code>`.
    pub code: &'static str,
    pub name: String,
    pub detail: String,
}

/// How the collection changed scenes, in our terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition {
    pub kind: &'static str,
    pub ms: u32,
    /// Its video, and when into it the scene changes.
    pub stinger: Option<(String, u32)>,
}

pub struct Imported {
    pub collection: Collection,
    pub notes: Vec<Note>,
    pub scenes: usize,
    /// Without the audio heard in every scene.
    pub sources: usize,
    pub transition: Option<Transition>,
}

pub struct About<'a> {
    /// The kinds of source this engine can make.
    pub kinds: &'a dyn Fn(&str) -> bool,
    pub file_exists: &'a dyn Fn(&str) -> bool,
    /// For a collection that doesn't say its own.
    pub canvas: Size,
}

fn n(v: &Value, default: f64) -> f64 {
    v.as_f64().unwrap_or(default)
}
/// A scale of nothing is a broken file.
fn scale(v: &Value) -> f64 {
    if n(v, 1.) == 0. { 1. } else { n(v, 1.) }
}
fn text<'a>(v: &'a Value, default: &'a str) -> &'a str {
    v.as_str().unwrap_or(default)
}

/// The ids that got a newer version.
fn current_filter(id: &str) -> &str {
    match id {
        "color_filter" => "color_filter_v2",
        "chroma_key_filter" => "chroma_key_filter_v2",
        "color_key_filter" => "color_key_filter_v2",
        "luma_key_filter" => "luma_key_filter_v2",
        "sharpness_filter" => "sharpness_filter_v2",
        "mask_filter" => "mask_filter_v2",
        "noise_suppress_filter" => "noise_suppress_filter_v2",
        id => id,
    }
}

/// Which of our overlays an address is: `<site>/overlay/<id>[/<which>]`.
pub fn overlay_of(url: &str) -> Option<Overlay> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    if !(host == "trigglow.com" || host.ends_with(".trigglow.com") || host == "localhost" || host == "127.0.0.1") {
        return None;
    }
    let rest = url.path().strip_prefix("/overlay/")?.trim_end_matches('/');
    let (id, suffix) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
    Overlay::ALL.iter().find(|o| !id.is_empty() && o.2 == suffix).map(|o| o.0)
}

/// Each file of this PC a source uses, to change it or just to see it.
fn each_file(kind: &str, s: &mut Settings, f: &mut dyn FnMut(&mut String)) {
    let mut one = |v: Option<&mut Value>| {
        if let Some(Value::String(file)) = v
            && !file.is_empty()
            && !file.to_lowercase().starts_with("http:")
            && !file.to_lowercase().starts_with("https:")
        {
            f(file);
        }
    };
    let is = |s: &Settings, k: &str, v: bool| s.get(k).and_then(Value::as_bool) == Some(v);
    if kind == "image_source" || kind.starts_with("text_") && is(s, "read_from_file", true) {
        one(s.get_mut("file"));
    }
    if kind.starts_with("text_ft2") && is(s, "from_file", true) {
        one(s.get_mut("text_file"));
    }
    if kind == "ffmpeg_source" && !is(s, "is_local_file", false) {
        one(s.get_mut("local_file"));
    }
    if kind == "slideshow"
        && let Some(Value::Array(files)) = s.get_mut("files")
    {
        files.iter_mut().for_each(|f| one(f.get_mut("value")));
    }
}

/// The files of this PC the collection uses go through `to`: a copy in a folder of ours keeps it working if the
/// original goes away. None leaves one as it was.
pub fn relocate_files(c: &mut Collection, mut to: impl FnMut(&str) -> Option<String>) {
    for source in &mut c.sources {
        each_file(&source.kind, &mut source.settings, &mut |file| {
            if let Some(new) = to(file) {
                *file = new;
            }
        });
    }
}

/// OBS's own docks with a web page: name and address of the https ones, but ours, which are built in here.
pub fn browser_docks(raw: Option<&str>) -> Vec<(String, String)> {
    let raw: Value = raw.and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
    let dock = |d: &Value| {
        let name = cut16(d["title"].as_str()?.trim(), 60).to_owned();
        let url = super::settings::dock_url(d["url"].as_str()?).filter(|_| !name.is_empty())?;
        let at = Url::parse(&url).ok()?;
        let host = at.host_str().unwrap_or_default();
        let ours = (host == "trigglow.com" || host.ends_with(".trigglow.com")) && matches!(at.path().trim_end_matches('/'), "/dock/activity" | "/dock/chat");
        (!ours).then_some((name, url))
    };
    list(&raw).iter().filter_map(dock).take(20).collect()
}

struct Audio {
    volume: f64,
    muted: bool,
    sync_ms: f64,
    monitoring: f64,
    mono: bool,
    channel: Option<u8>,
}

struct Widget {
    overlay: Option<Overlay>,
    label: String,
}

/// A shortcut, by our names: the ids come at the end.
struct Shortcut {
    kind: &'static str,
    scene: String,
    source: String,
    keys: String,
}

/// What both importers share.
struct Builder<'a> {
    about: &'a About<'a>,
    notes: Vec<Note>,
    sources: Vec<Source>,
    scenes: Vec<Scene>,
    names: HashSet<String>,
    /// The names of the scenes there, and here: two things may have shared one.
    renamed: HashMap<String, String>,
    shortcuts: Vec<Shortcut>,
    skipped: usize,
}

impl<'a> Builder<'a> {
    fn new(about: &'a About<'a>) -> Builder<'a> {
        Builder { about, notes: Vec::new(), sources: Vec::new(), scenes: Vec::new(), names: HashSet::new(), renamed: HashMap::new(), shortcuts: Vec::new(), skipped: 0 }
    }

    fn converted(&mut self, code: &'static str, name: &str, detail: &str) {
        self.notes.push(Note { lost: false, code, name: name.into(), detail: detail.into() });
    }
    fn lost(&mut self, code: &'static str, name: &str, detail: &str) {
        self.notes.push(Note { lost: true, code, name: name.into(), detail: detail.into() });
    }

    fn take(&mut self, name: &str) -> String {
        let name = unique_name(&clean_name(name).unwrap_or_else(|| "Source".into()), self.names.iter().map(String::as_str));
        self.names.insert(name.clone());
        name
    }
    fn reserve_scene(&mut self, original: &str) {
        let name = self.take(original);
        self.renamed.insert(original.into(), name);
    }

    /// Adds a source and says its name here. What this engine can't make stays as an empty block with its name and place.
    fn add(&mut self, original: &str, there: &str, settings: &Value, audio: Audio, filters: Vec<Filter>, widget: Option<Widget>) -> String {
        let mut kind = there.to_owned();
        let mut own = object(settings);
        let mut trigglow = None;
        let empty = |settings: &Value| ("color_source_v3".to_owned(), object(&json!({ "color": 0, "width": n(&settings["width"], 400.), "height": n(&settings["height"], 300.) })));
        match widget {
            Some(Widget { overlay: Some(overlay), label }) => {
                (kind, trigglow) = ("browser_source".into(), Some(overlay));
                self.converted("streamlabs_widget", original, &label);
            }
            Some(Widget { overlay: None, label }) => {
                self.lost("streamlabs_widget_unsupported", original, &label);
                (kind, own) = empty(settings);
            }
            None if kind == "browser_source" => {
                trigglow = overlay_of(text(&settings["url"], ""));
                if trigglow.is_some() {
                    self.converted("trigglow_overlay", original, "");
                }
            }
            None => {}
        }
        if trigglow.is_some() {
            own.remove("url");
            // One source per overlay: a second copy there is the same one here.
            if let Some(same) = self.sources.iter().find(|s| s.trigglow == trigglow) {
                return same.name.clone();
            }
        } else if !(self.about.kinds)(&kind) {
            self.lost("plugin_source", original, there);
            (kind, own) = empty(settings);
        }
        let mut missing = Vec::new();
        each_file(&kind, &mut own, &mut |file| {
            if !(self.about.file_exists)(file) {
                missing.push(file.clone());
            }
        });
        missing.iter().for_each(|file| self.lost("file_missing", original, file));
        let mut kept: Vec<Filter> = Vec::new();
        for f in filters {
            let kind = current_filter(&f.kind);
            if is_filter(kind) {
                let name = unique_name(clean_name(&f.name).as_deref().unwrap_or(kind), kept.iter().map(|x| x.name.as_str()));
                kept.push(Filter { kind: kind.into(), name, ..f });
            } else {
                self.lost("plugin_filter", original, &format!("{} ({})", f.name, f.kind));
            }
        }
        let name = self.take(original);
        self.sources.push(Source {
            id: new_id("src"),
            name: name.clone(),
            kind,
            settings: own,
            volume: audio.volume.clamp(0., 20.),
            muted: audio.muted,
            channel: audio.channel,
            trigglow,
            filters: kept,
            monitoring: [1, 2].into_iter().find(|m| audio.monitoring == f64::from(*m)),
            sync_ms: Some(audio.sync_ms.round() as i32).filter(|ms| *ms != 0),
            mono: audio.mono,
            tracks: None,
        });
        name
    }

    fn add_scene(&mut self, name: String, items: Vec<Item>, folders: Vec<Folder>) {
        self.scenes.push(Scene { id: new_id("scn"), name, items, folders, transition: None });
    }

    fn done(mut self, canvas: Size, current: Option<String>, transition: Option<Transition>) -> Imported {
        if self.scenes.is_empty() {
            self.add_scene("Scene".into(), Vec::new(), Vec::new());
        }
        if let Some(alerts) = self.sources.iter().find(|s| s.trigglow == Some(Overlay::Alerts)) {
            let side = |k: &str, default| alerts.settings.get(k).map_or(default, |v| n(v, default));
            let (w, h) = (side("width", ALERTS_SIZE.width), side("height", ALERTS_SIZE.height));
            let off = |at: f64, size: f64, whole: f64| (at + size / 2. - whole / 2.).abs() > 2.;
            let moved = |i: &Item| i.source == alerts.name && (off(i.x, w * i.scale_x, canvas.width) || off(i.y, h * i.scale_y, canvas.height));
            let name = alerts.name.clone();
            if self.scenes.iter().any(|s| s.items.iter().any(moved)) {
                self.converted("alerts_centred", &name, "");
            }
        }
        let id = |name: &str| {
            let source = self.sources.iter().find(|s| s.name == name).map(|s| &s.id);
            source.or_else(|| self.scenes.iter().find(|s| s.name == name).map(|s| &s.id)).cloned().unwrap_or_default()
        };
        let key = |s: &Shortcut| match s.kind {
            "scene" => format!("scene:{}", id(&s.scene)),
            "show" | "hide" => format!("{}:{}:{}", s.kind, id(&s.scene), id(&s.source)),
            kind => format!("{kind}:{}", id(&s.source)),
        };
        let raw = self.shortcuts.iter().map(|s| (key(s), Value::from(s.keys.as_str()))).collect();
        let hotkeys = clean_hotkeys(&Value::Object(raw));
        let (kept, lost) = (hotkeys.len(), self.skipped + self.shortcuts.len() - hotkeys.len());
        if kept > 0 {
            self.converted("hotkeys_imported", "", &kept.to_string());
        }
        if lost > 0 {
            self.lost("hotkeys", "", &lost.to_string());
        }
        let current = current.filter(|c| self.scenes.iter().any(|s| s.name == *c)).unwrap_or_else(|| self.scenes[0].name.clone());
        Imported {
            scenes: self.scenes.len(),
            sources: self.sources.iter().filter(|s| s.channel.is_none()).count(),
            collection: Collection::new(Size::new(canvas.width.round(), canvas.height.round()), current, self.sources, self.scenes, hotkeys),
            notes: self.notes,
            transition,
        }
    }

    /// Ours for one of the engine's; a plugin's becomes a fade.
    fn transition(&mut self, id: &str, ms: &Value, name: &str, settings: &Value) -> Transition {
        let ms = n(ms, 300.).clamp(50., 5000.).round() as u32;
        let name = if name.is_empty() { id } else { name };
        let kind = match id {
            "cut_transition" => "cut",
            "fade_transition" | "" => "fade",
            "swipe_transition" => "swipe",
            "slide_transition" => "slide",
            "fade_to_color_transition" => "fade_to_color",
            "wipe_transition" => "wipe",
            "obs_stinger_transition" => {
                let file = text(&settings["path"], "");
                if !file.is_empty() && (self.about.file_exists)(file) {
                    let point = n(&settings["transition_point"], 500.).max(0.).round() as u32;
                    return Transition { kind: "stinger", ms, stinger: Some((file.into(), point)) };
                }
                self.lost("file_missing", name, if file.is_empty() { id } else { file });
                "fade"
            }
            _ => {
                self.converted("transition", name, id);
                "fade"
            }
        };
        Transition { kind, ms, stinger: None }
    }
}

/// The same every time the same collection is imported.
fn folder_id(scene: &str, name: &str) -> String {
    let hash = Sha256::digest(format!("{scene}\0{name}"));
    hash.iter().take(6).fold("fld-".to_owned(), |id, b| format!("{id}{b:02x}"))
}

// ---- OBS

/// One of its shortcuts as we write them; None for the keys that can't be used here (keypad, media…). `held` ones may be
/// a single key or a mouse's side button.
pub fn obs_keys(binding: &Value, held: bool) -> Option<String> {
    let raw = binding["key"].as_str()?;
    let raw = raw.strip_prefix("OBS_KEY_").unwrap_or(raw);
    let key = match raw {
        "SPACE" => "Space",
        "TAB" => "Tab",
        "RETURN" | "ENTER" => "Enter",
        "HOME" => "Home",
        "END" => "End",
        "PAGEUP" => "PageUp",
        "PAGEDOWN" => "PageDown",
        "INSERT" => "Insert",
        "DELETE" => "Delete",
        "UP" => "Up",
        "DOWN" => "Down",
        "LEFT" => "Left",
        "RIGHT" => "Right",
        "MINUS" => "Minus",
        "EQUAL" => "Equal",
        "PLUS" => "Plus",
        "CAPSLOCK" => "CapsLock",
        "ASCIITILDE" | "QUOTELEFT" => "Backquote",
        "MOUSE4" => "Mouse4",
        "MOUSE5" => "Mouse5",
        key => key,
    };
    let on = |k: &str| binding[k] == true;
    let mods = [(on("control") || on("command"), "CommandOrControl+"), (on("alt"), "Alt+"), (on("shift"), "Shift+")];
    let keys = mods.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect::<String>() + key;
    // A function key alone could come from there, but here it would be taken from every other app.
    (if held { is_valid_hold_key(&keys) } else { is_valid_accelerator(&keys) }).then_some(keys)
}

fn obs_kind(s: &Value) -> &str {
    text(&s["versioned_id"], text(&s["id"], ""))
}

/// One of its items, in pixels of the canvas.
fn obs_item(it: &Value, source: &str, b: &mut Builder) -> Item {
    if n(&it["align"], 5.) != 5. {
        b.converted("alignment", source, "");
    }
    let (bounds, side) = (n(&it["bounds_type"], 0.) as u8, |k: &str| n(&it[k], 0.).max(0.) as u32);
    let crop = Crop { left: side("crop_left"), top: side("crop_top"), right: side("crop_right"), bottom: side("crop_bottom") };
    Item {
        visible: it["visible"] != false,
        x: n(&it["pos"]["x"], 0.),
        y: n(&it["pos"]["y"], 0.),
        scale_x: scale(&it["scale"]["x"]),
        scale_y: scale(&it["scale"]["y"]),
        bounds: (bounds != 0).then(|| Bounds { width: scale(&it["bounds"]["x"]), height: scale(&it["bounds"]["y"]), kind: bounds }),
        rotation: Some(n(&it["rot"], 0.)).filter(|r| *r != 0.),
        crop: (crop != Crop::default()).then_some(crop),
        locked: it["locked"] == true,
        ..Item::new(source)
    }
}

struct Obs<'a> {
    b: Builder<'a>,
    all: HashMap<&'a str, &'a Value>,
    made: HashMap<&'a str, String>,
}

impl<'a> Obs<'a> {
    /// The first of its shortcuts with that name.
    fn shortcut(&mut self, of: &Value, name: &str, kind: &'static str, scene: &str, source: &str) {
        let Some(first) = list(&of["hotkeys"][name]).first() else { return };
        match obs_keys(first, matches!(kind, "ptt" | "ptm")) {
            Some(keys) => self.b.shortcuts.push(Shortcut { kind, scene: scene.into(), source: source.into(), keys }),
            None => self.b.skipped += 1,
        }
    }

    fn add(&mut self, s: &Value, channel: Option<u8>) -> String {
        let filter = |f: &Value| Filter { kind: obs_kind(f).into(), name: text(&f["name"], obs_kind(f)).into(), enabled: f["enabled"] != false, settings: object(&f["settings"]) };
        let audio = Audio {
            volume: n(&s["volume"], 1.),
            muted: s["muted"] == true,
            sync_ms: n(&s["sync"], 0.) / 1e6,
            monitoring: n(&s["monitoring_type"], 0.),
            mono: n(&s["flags"], 0.) as u64 & 2 != 0, // OBS_SOURCE_FLAG_FORCE_MONO
            channel,
        };
        let name = self.b.add(text(&s["name"], ""), obs_kind(s), &s["settings"], audio, list(&s["filters"]).iter().map(filter).collect(), None);
        for (theirs, kind) in [("libobs.mute", "mute"), ("libobs.unmute", "unmute"), ("libobs.push-to-talk", "ptt"), ("libobs.push-to-mute", "ptm")] {
            self.shortcut(s, theirs, kind, "", &name);
        }
        name
    }

    /// What an item shows, by our name: a source made once and shared, or a scene.
    fn shown(&mut self, name: &'a str) -> Option<String> {
        let s = *self.all.get(name)?;
        match obs_kind(s) {
            "scene" => self.b.renamed.get(name).cloned(),
            "group" => None,
            _ => {
                if !self.made.contains_key(name) {
                    let ours = self.add(s, None);
                    self.made.insert(name, ours);
                }
                self.made.get(name).cloned()
            }
        }
    }

    fn scene(&mut self, sc: &'a Value) {
        let name = self.b.renamed[text(&sc["name"], "")].clone();
        self.shortcut(sc, "OBSBasic.SelectScene", "scene", &name, "");
        let (mut items, mut folders) = (Vec::new(), Vec::<Folder>::new());
        for it in list(&sc["settings"]["items"]) {
            let shows = text(&it["name"], "");
            let Some(target) = self.all.get(shows).copied() else { continue };
            if obs_kind(target) != "group" {
                let Some(ours) = self.shown(shows) else { continue };
                items.push(obs_item(it, &ours, &mut self.b));
                for kind in ["show", "hide"] {
                    self.shortcut(sc, &format!("libobs.{kind}_scene_item.{}", n(&it["id"], 0.) as i64), kind, &name, &ours);
                }
                continue;
            }
            // Our groups are folders of the list: what the group had goes into the scene, moved and sized with it.
            self.b.converted("group_folder", shows, "");
            let folder = folder_id(&name, shows);
            if !folders.iter().any(|f| f.id == folder) {
                folders.push(Folder { id: folder.clone(), name: clean_name(shows).unwrap_or_else(|| "Folder".into()), closed: false });
            }
            let g = obs_item(it, shows, &mut self.b);
            if g.rotation.is_some() || g.bounds.is_some() || g.crop.is_some() {
                self.b.converted("group_transform", shows, "");
            }
            for child in list(&target["settings"]["items"]) {
                let Some(ours) = self.shown(text(&child["name"], "")) else { continue };
                let c = obs_item(child, &ours, &mut self.b);
                items.push(Item {
                    x: g.x + c.x * g.scale_x,
                    y: g.y + c.y * g.scale_y,
                    scale_x: c.scale_x * g.scale_x,
                    scale_y: c.scale_y * g.scale_y,
                    bounds: c.bounds.map(|b| Bounds { width: b.width * g.scale_x, height: b.height * g.scale_y, ..b }),
                    visible: c.visible && g.visible,
                    locked: c.locked || g.locked,
                    folder: Some(folder.clone()),
                    ..c
                });
            }
        }
        self.b.add_scene(name, items, folders);
    }
}

/// `basic/scenes/<name>.json`
pub fn import_obs(c: &Value, about: &About) -> Imported {
    let named = |v: &'_ Value| v["name"].is_string();
    let sources: Vec<_> = list(&c["sources"]).iter().filter(|s| named(s)).collect();
    let all = sources.iter().copied().chain(list(&c["groups"]).iter().filter(|s| named(s)));
    let mut o = Obs { b: Builder::new(about), all: all.map(|s| (text(&s["name"], ""), s)).collect(), made: HashMap::new() };
    // In the order of its scenes dock.
    let order = list(&c["scene_order"]);
    let mut scenes: Vec<_> = sources.into_iter().filter(|s| obs_kind(s) == "scene").collect();
    scenes.sort_by_key(|s| order.iter().position(|x| x["name"] == s["name"]).unwrap_or(usize::MAX));
    scenes.iter().for_each(|s| o.b.reserve_scene(text(&s["name"], "")));
    for (key, channel) in ["DesktopAudioDevice1", "DesktopAudioDevice2", "AuxAudioDevice1", "AuxAudioDevice2", "AuxAudioDevice3", "AuxAudioDevice4"].into_iter().zip(1..) {
        if named(&c[key]) {
            o.add(&c[key], Some(channel));
        }
    }
    scenes.into_iter().for_each(|s| o.scene(s));
    let mut b = o.b;
    // The collection's own shortcuts are the app's (stream, record…): ours are in its settings.
    b.skipped += c["hotkeys"].as_object().into_iter().flatten().filter(|(_, v)| !list(v).is_empty()).count();

    let (w, h) = (n(&c["resolution"]["x"], 0.), n(&c["resolution"]["y"], 0.));
    let canvas = if w >= 320. && h >= 180. { Size::new(w, h) } else { about.canvas };
    // The usual ones aren't in the list, and only their name, in the language it had, says which it was.
    let name = text(&c["current_transition"], "");
    let mine = list(&c["transitions"]).iter().find(|t| t["name"] == name && !name.is_empty());
    let cut = ["cut", "corte", "schnitt", "coupure", "taglio"].contains(&name.to_lowercase().as_str());
    let id = mine.map_or(if cut { "cut_transition" } else { "fade_transition" }, |t| text(&t["id"], text(&t["versioned_id"], "")));
    let transition = b.transition(id, &c["transition_duration"], name, mine.map_or(&Value::Null, |t| &t["settings"]));
    let current = b.renamed.get(text(&c["current_scene"], "")).cloned();
    b.done(canvas, current, Some(transition))
}

// ---- Streamlabs Desktop

/// Its widgets, by its `WidgetType`, with the overlay of ours that does the same. How they look stays there.
const WIDGETS: [(&str, Option<Overlay>); 20] = [
    ("Alert Box", Some(Overlay::Alerts)),
    ("Donation Goal", Some(Overlay::Goals)),
    ("Follower Goal", Some(Overlay::Goals)),
    ("Subscriber Goal", Some(Overlay::Goals)),
    ("Bit Goal", Some(Overlay::Goals)),
    ("Donation Ticker", None),
    ("Chat Box", Some(Overlay::Chat)),
    ("Event List", Some(Overlay::Activity)),
    ("Tip Jar", None),
    ("Viewer Count", None),
    ("Stream Boss", None),
    ("Credits", Some(Overlay::Credits)),
    ("Spin Wheel", None),
    ("Sponsor Banner", None),
    ("Media Share", Some(Overlay::Music)),
    ("Sub Goal", Some(Overlay::Goals)),
    ("Chat Highlight", None),
    ("Super Chat Goal", Some(Overlay::Goals)),
    ("Character Goal", Some(Overlay::Goals)),
    ("Emote Wall", Some(Overlay::Emotes)),
];
/// Older collections only have the widget's address, where its name may have a hyphen or not.
const WIDGET_PATHS: [(&str, usize); 11] = [
    ("alertbox", 0),
    ("chatbox", 6),
    ("eventlist", 7),
    ("donationgoal", 1),
    ("followergoal", 1),
    ("subscribergoal", 1),
    ("bitgoal", 1),
    ("subgoal", 1),
    ("endcredits", 11),
    ("emotewall", 19),
    ("mediashare", 14),
];

fn slobs_widget(s: &Value) -> Option<Widget> {
    let said = s["propertiesManagerSettings"]["widgetType"].as_u64();
    let url = Url::parse(text(&s["settings"]["url"], "")).ok();
    let theirs = url.as_ref().is_some_and(|u| u.host_str().is_some_and(|h| h == "streamlabs.com" || h.ends_with(".streamlabs.com")));
    if s["propertiesManager"] != "widget" && said.is_none() && !theirs {
        return None;
    }
    let steps: Vec<_> = url.iter().flat_map(|u| u.path().split('/')).filter(|p| !p.is_empty()).collect();
    let by_path = || {
        let is = |step: &&str, name: &str| step.to_lowercase().replace('-', "") == name;
        WIDGET_PATHS.iter().find(|(name, _)| theirs && steps.iter().any(|s| is(s, name))).map(|(_, i)| *i)
    };
    let known = said.map(|t| t as usize).or_else(by_path).and_then(|i| WIDGETS.get(i));
    Some(match known {
        Some((label, overlay)) => Widget { overlay: *overlay, label: (*label).into() },
        None => Widget { overlay: None, label: steps.first().copied().unwrap_or("widget").into() },
    })
}

/// `SceneCollections/<id>.json`
pub fn import_streamlabs(c: &Value, about: &About) -> Imported {
    let mut b = Builder::new(about);
    let id = |v: &Value| match &v["id"] {
        Value::String(id) => id.clone(),
        Value::Null => String::new(),
        id => id.to_string(),
    };
    let (sources, scenes) = (list(&c["sources"]["items"]), list(&c["scenes"]["items"]));
    let scene_name = |s: &Value| text(&s["name"], "Scene").to_owned();
    scenes.iter().for_each(|s| b.reserve_scene(&scene_name(s)));

    let mut made = HashMap::new();
    let mut source = |b: &mut Builder, wanted: &str| -> Option<String> {
        if let Some(ours) = made.get(wanted) {
            return Some(String::clone(ours));
        }
        let s = sources.iter().find(|s| id(s) == wanted)?;
        let kind_of = |f: &Value| text(&f["type"], "").to_owned();
        let filter = |f: &Value| Filter { kind: kind_of(f), name: text(&f["name"], &kind_of(f)).into(), enabled: f["visible"] != false, settings: object(&f["settings"]) };
        let audio = Audio {
            volume: n(&s["volume"], 1.),
            muted: s["muted"] == true,
            sync_ms: n(&s["syncOffset"]["sec"], 0.) * 1000. + n(&s["syncOffset"]["nsec"], 0.) / 1e6,
            monitoring: n(&s["monitoringType"], 0.),
            mono: s["forceMono"] == true,
            channel: s["channel"].as_u64().filter(|c| (1..=6).contains(c)).map(|c| c as u8),
        };
        let filters = list(&s["filters"]["items"]).iter().map(filter).collect();
        let ours = b.add(text(&s["name"], wanted), &kind_of(s), &s["settings"], audio, filters, slobs_widget(s));
        made.insert(wanted.to_owned(), ours.clone());
        Some(ours)
    };
    for s in sources {
        match s["channel"].as_u64() {
            Some(1..=6) => drop(source(&mut b, &id(s))),
            Some(7..) => b.lost("audio_channel", text(&s["name"], ""), ""),
            _ => {}
        }
    }
    for sc in scenes {
        let name = b.renamed[&scene_name(sc)].clone();
        let nodes = list(&sc["sceneItems"]["items"]);
        let is_folder = |f: &Value| f["sceneNodeType"] == "folder";
        let mut folders = Vec::new();
        for f in nodes.iter().filter(|f| is_folder(f)) {
            let label = text(&f["name"], "");
            b.converted("group_folder", label, "");
            folders.push(Folder { id: folder_id(&name, &id(f)), name: clean_name(label).unwrap_or_else(|| "Folder".into()), closed: false });
        }
        // It lists what is on top first; here that goes last.
        let mut items = Vec::new();
        for it in nodes.iter().rev().filter(|n| !is_folder(n)) {
            let shows = text(&it["sourceId"], "");
            let scene = scenes.iter().find(|s| id(s) == shows);
            let ours = match scene {
                Some(s) => b.renamed.get(&scene_name(s)).cloned(),
                None => source(&mut b, shows),
            };
            let Some(ours) = ours else { continue };
            let parent = nodes.iter().find(|f| is_folder(f) && it["parentId"].is_string() && f["id"] == it["parentId"]);
            items.push(Item {
                visible: it["visible"] != false && parent.is_none_or(|p| p["visible"] != false),
                x: n(&it["x"], 0.),
                y: n(&it["y"], 0.),
                scale_x: scale(&it["scaleX"]),
                scale_y: scale(&it["scaleY"]),
                rotation: Some(n(&it["rotation"], 0.)).filter(|r| *r != 0.),
                crop: Crop::read(&it["crop"]),
                locked: it["locked"] == true,
                folder: parent.map(|p| folder_id(&name, &id(p))),
                ..Item::new(&ours)
            });
        }
        b.add_scene(name, items, folders);
    }
    let t = &c["transitions"];
    let transitions = list(&t["transitions"]);
    let usual = transitions.iter().find(|x| x["id"] == t["defaultTransitionId"]).or(transitions.first());
    let transition = usual.map(|t| b.transition(text(&t["type"], ""), &t["duration"], text(&t["name"], ""), &t["settings"]));
    let active = scenes.iter().find(|s| s["id"] == c["scenes"]["activeId"]);
    let current = active.and_then(|s| b.renamed.get(&scene_name(s)).cloned());
    b.done(about.canvas, current, transition)
}

// ---- OBS's profile

/// What it says about video and recording, in our settings' names, and its canvas.
pub fn profile_settings(ini: &Ini) -> (Option<Size>, Value) {
    let video = |k: &str| ini.get("Video", k);
    let whole = |k: &str| video(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.);
    let size = |w: f64, h: f64| (w >= 320. && h >= 180.).then_some(Size::new(w, h));
    let mut out = json!({});
    if let Some(s) = size(whole("OutputCX"), whole("OutputCY")) {
        out["output"] = format!("{}x{}", s.width, s.height).into();
    }
    let fps = match video("FPSType") {
        Some("1") => whole("FPSInt"),
        Some("2") => whole("FPSNum") / whole("FPSDen").max(1.),
        _ => video("FPSCommon").and_then(|v| v.split(' ').next()?.parse().ok()).unwrap_or(0.),
    };
    if fps > 0. {
        out["fps"] = json!(if fps >= 45. { 60. } else { 30. });
    }
    let (section, folder) = if ini.get("Output", "Mode") == Some("Advanced") { ("AdvOut", "RecFilePath") } else { ("SimpleOutput", "FilePath") };
    if let Some(folder) = ini.get(section, folder).filter(|f| !f.is_empty()) {
        out["recordFolder"] = folder.replace("\\\\", "\\").into();
    }
    let format = ini.get(section, "RecFormat2").or_else(|| ini.get(section, "RecFormat")).unwrap_or_default().to_lowercase();
    if let Some(format) = ["mp4", "mkv"].into_iter().find(|f| format.contains(f)) {
        out["recordFormat"] = format.into();
    }
    (size(whole("BaseCX"), whole("BaseCY")), out)
}

/// Where its `service.json` streams to: platform, server and key. None without a key, or if it can't be used here.
pub fn obs_service(raw: &Value) -> Option<(&'static str, String, String)> {
    let s = &raw["settings"];
    let key = Some(s["key"].as_str()?.trim()).filter(|k| !k.is_empty())?.to_owned();
    let service = text(&s["service"], "").to_lowercase();
    if let Some(known) = ["twitch", "youtube"].into_iter().find(|p| service.starts_with(p)) {
        return Some((known, String::new(), key));
    }
    Some(("custom", valid_server(text(&s["server"], ""))?.to_owned(), key))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABOUT: About = About {
        kinds: &|k| {
            ["game_capture", "browser_source", "image_source", "ffmpeg_source", "color_source_v3", "wasapi_input_capture", "wasapi_output_capture", "dshow_input", "slideshow"]
                .contains(&k)
        },
        file_exists: &|f| f == "C:/pics/logo.png",
        canvas: CANVAS,
    };

    /// As OBS 31 writes them, without what doesn't matter here.
    fn obs() -> Value {
        let at = |name: &str, x: i32, y: i32| json!({ "name": name, "pos": { "x": x, "y": y }, "scale": { "x": 1, "y": 1 }, "visible": true, "align": 5 });
        let with = |mut item: Value, more: Value| {
            item.as_object_mut().unwrap().extend(object(&more));
            item
        };
        json!({
            "name": "Stream",
            "resolution": { "x": 2560, "y": 1440 },
            "current_scene": "Juego",
            "current_transition": "Barrido",
            "transition_duration": 500,
            "transitions": [{ "name": "Barrido", "id": "swipe_transition", "settings": {} }],
            "scene_order": [{ "name": "Juego" }, { "name": "Pausa" }],
            "DesktopAudioDevice1": { "name": "Audio del escritorio", "id": "wasapi_output_capture", "settings": { "device_id": "default" }, "volume": 0.5 },
            "AuxAudioDevice1": { "name": "Mic/Aux", "id": "wasapi_input_capture", "settings": {}, "volume": 1, "muted": true, "sync": 150_000_000, "flags": 2, "monitoring_type": 1,
                "hotkeys": { "libobs.push-to-talk": [{ "key": "OBS_KEY_MOUSE4" }], "libobs.mute": [] },
                "filters": [{ "id": "noise_suppress_filter", "versioned_id": "noise_suppress_filter_v2", "name": "Ruido", "enabled": true, "settings": {} }, { "id": "vst_filter", "name": "VST", "settings": {} }] },
            "hotkeys": { "OBSBasic.StartStreaming": [{ "key": "OBS_KEY_F1" }], "OBSBasic.StopStreaming": [] },
            "groups": [{ "name": "Cámara", "id": "group", "settings": { "items": [at("Webcam", 10, 10), at("Marco", 0, 0)] } }],
            "sources": [
                { "name": "Pausa", "id": "scene", "settings": { "items": [at("Fondo", 0, 0), with(at("Otra web", 5, 5), json!({ "align": 4 })), at("Trigglow Alerts", 0, 0)] } },
                { "name": "Captura de juego", "id": "game_capture", "settings": { "capture_mode": "any_fullscreen" } },
                { "name": "Trigglow Alerts", "id": "browser_source", "settings": { "url": "https://www.trigglow.com/overlay/abc123", "width": 700, "height": 440 } },
                { "name": "Trigglow Chat", "id": "browser_source", "settings": { "url": "https://www.trigglow.com/overlay/abc123/chat" }, "filters": [{ "id": "color_filter", "name": "Color", "settings": { "opacity": 0.8 } }] },
                { "name": "Otra web", "id": "browser_source", "settings": { "url": "https://example.com/widget" } },
                { "name": "Logo", "id": "image_source", "settings": { "file": "C:/pics/logo.png" } },
                { "name": "Fondo", "id": "image_source", "settings": { "file": "C:/pics/missing.png" } },
                { "name": "Shader", "id": "shader_filter_source", "settings": { "width": 500, "height": 200 } },
                { "name": "Webcam", "id": "dshow_input", "settings": {} },
                { "name": "Marco", "id": "color_source", "versioned_id": "color_source_v3", "settings": { "color": 4278190335_u32 } },
                { "name": "Juego", "id": "scene",
                    "hotkeys": { "OBSBasic.SelectScene": [{ "key": "OBS_KEY_1", "control": true, "alt": true }], "libobs.hide_scene_item.7": [{ "key": "OBS_KEY_H", "control": true }], "libobs.show_scene_item.7": [{ "key": "OBS_KEY_NUMASTERISK" }] },
                    "settings": { "items": [
                        with(at("Captura de juego", 0, 0), json!({ "bounds_type": 2, "bounds": { "x": 2560, "y": 1440 }, "locked": true })),
                        at("Shader", 100, 100),
                        with(at("Cámara", 2000, 1000), json!({ "scale": { "x": 2, "y": 2 } })),
                        with(at("Trigglow Chat", 50, 600), json!({ "crop_left": 10 })),
                        at("Trigglow Alerts", 0, 0),
                        with(at("Logo", 10, 10), json!({ "id": 7, "scale": { "x": -1, "y": 1 }, "rot": 90, "visible": false })),
                        with(at("Pausa", 0, 0), json!({ "scale": { "x": 0.25, "y": 0.25 } })),
                    ] } },
            ],
        })
    }

    /// As it is after being saved and read.
    fn saved(c: &Collection) -> Collection {
        read_collection(&serde_json::to_value(c).unwrap()).unwrap()
    }
    fn source<'a>(c: &'a Collection, name: &str) -> &'a Source {
        c.sources.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no {name}"))
    }
    fn item<'a>(s: &'a Scene, name: &str) -> &'a Item {
        s.items.iter().find(|i| i.source == name).unwrap_or_else(|| panic!("no {name}"))
    }
    fn shows(s: &Scene) -> Vec<&str> {
        s.items.iter().map(|i| i.source.as_str()).collect()
    }
    fn has_note(r: &Imported, lost: bool, code: &str, name: &str) -> bool {
        r.notes.iter().any(|n| (n.lost, n.code, n.name.as_str()) == (lost, code, name))
    }

    #[test]
    fn a_collection_of_obs() {
        let r = import_obs(&obs(), &ABOUT);
        let c = saved(&r.collection);
        assert_eq!((c.canvas, c.current.as_str(), r.scenes, r.sources), (Size::new(2560., 1440.), "Juego", 2, 9));
        assert_eq!(c.scenes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Juego", "Pausa"]);
        let mic = source(&c, "Mic/Aux");
        assert_eq!((mic.channel, mic.muted, mic.mono, mic.sync_ms, mic.monitoring), (Some(3), true, true, Some(150), Some(1)));
        assert_eq!(mic.filters.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>(), ["noise_suppress_filter_v2"]);
        assert_eq!((source(&c, "Audio del escritorio").channel, source(&c, "Audio del escritorio").volume), (Some(1), 0.5));
        assert_eq!((source(&c, "Trigglow Alerts").trigglow, source(&c, "Trigglow Alerts").settings.get("url")), (Some(Overlay::Alerts), None));
        assert_eq!((source(&c, "Trigglow Chat").trigglow, source(&c, "Trigglow Chat").filters[0].kind.as_str()), (Some(Overlay::Chat), "color_filter_v2"));
        assert_eq!(source(&c, "Otra web").trigglow, None);
        assert_eq!((source(&c, "Shader").kind.as_str(), &source(&c, "Shader").settings["width"]), ("color_source_v3", &json!(500.)));

        let game = &c.scenes[0];
        let webcam = item(game, "Webcam");
        assert_eq!((webcam.x, webcam.y, webcam.scale_x), (2020., 1020., 2.), "moved and sized with its group");
        assert_eq!((game.folders[0].name.as_str(), &webcam.folder, &item(game, "Marco").folder), ("Cámara", &Some(game.folders[0].id.clone()), &webcam.folder));
        let capture = item(game, "Captura de juego");
        assert_eq!((capture.locked, capture.bounds), (true, Some(Bounds { width: 2560., height: 1440., kind: 2 })));
        let logo = item(game, "Logo");
        assert_eq!((logo.scale_x, logo.rotation, logo.visible), (-1., Some(90.), false));
        assert_eq!(item(game, "Trigglow Chat").crop.unwrap().left, 10);
        assert_eq!(item(game, "Pausa").scale_x, 0.25);
        let alerts = item(game, "Trigglow Alerts");
        assert_eq!((alerts.x + 350., alerts.y + 220.), (1280., 720.), "centred, whatever it was there");

        // The keypad's and the app's own can't come.
        let (game_id, logo_id) = (&game.id, &source(&c, "Logo").id);
        let mut keys = vec![
            (format!("scene:{game_id}"), "CommandOrControl+Alt+1".to_owned()),
            (format!("hide:{game_id}:{logo_id}"), "CommandOrControl+H".into()),
            (format!("ptt:{}", mic.id), "Mouse4".into()),
        ];
        keys.sort();
        assert_eq!(c.hotkeys.clone().into_iter().collect::<Vec<_>>(), keys);
        assert_eq!(r.notes.iter().find(|n| n.code == "hotkeys").unwrap().detail, "2");
        assert_eq!(r.transition, Some(Transition { kind: "swipe", ms: 500, stinger: None }));
        for (lost, code, name) in [
            (false, "trigglow_overlay", "Trigglow Alerts"),
            (false, "trigglow_overlay", "Trigglow Chat"),
            (true, "plugin_source", "Shader"),
            (true, "plugin_filter", "Mic/Aux"),
            (false, "group_folder", "Cámara"),
            (false, "hotkeys_imported", ""),
            (true, "file_missing", "Fondo"),
            (false, "alignment", "Otra web"),
            (false, "alerts_centred", "Trigglow Alerts"),
        ] {
            assert!(has_note(&r, lost, code, name), "{code} {name}: {:?}", r.notes);
        }
        assert!(!has_note(&r, true, "file_missing", "Logo"));
    }

    #[test]
    fn a_collection_of_streamlabs() {
        let at =
            |id: &str, source: &str, x: i32, y: i32| json!({ "id": id, "sourceId": source, "x": x, "y": y, "scaleX": 1, "scaleY": 1, "visible": true, "sceneNodeType": "item" });
        let mut cam = at("i3", "cam", 1400, 700);
        (cam["parentId"], cam["crop"]) = (json!("f1"), json!({ "left": 5, "right": 0, "top": 0, "bottom": 0 }));
        let raw = json!({
            "sources": { "items": [
                { "id": "desk", "name": "Desktop Audio", "type": "wasapi_output_capture", "settings": {}, "volume": 0.8, "channel": 1 },
                { "id": "mic", "name": "Mic", "type": "wasapi_input_capture", "settings": {}, "forceMono": true, "syncOffset": { "sec": 0, "nsec": 200_000_000 }, "channel": 3, "filters": { "items": [{ "name": "Gate", "type": "noise_gate_filter", "settings": {}, "visible": false }] } },
                { "id": "ab", "name": "Alert Box", "type": "browser_source", "settings": { "url": "https://streamlabs.com/alert-box/v3/TOKEN", "width": 800, "height": 600 }, "propertiesManager": "widget", "propertiesManagerSettings": { "widgetType": 0 } },
                { "id": "cb", "name": "Chat Box", "type": "browser_source", "settings": { "url": "https://streamlabs.com/widgets/chat-box/v1/TOKEN" } },
                { "id": "sw", "name": "Spin Wheel", "type": "browser_source", "settings": { "url": "https://streamlabs.com/widgets/wheel/TOKEN" }, "propertiesManager": "widget", "propertiesManagerSettings": { "widgetType": 12 } },
                { "id": "cam", "name": "Webcam", "type": "dshow_input", "settings": {} },
                { "id": "game", "name": "Game", "type": "game_capture", "settings": {} },
            ] },
            "scenes": { "activeId": "s1", "items": [
                { "id": "s1", "name": "Live", "sceneItems": { "items": [at("i1", "ab", 0, 0), at("i2", "cb", 1500, 300), { "id": "f1", "name": "Cam stuff", "sceneNodeType": "folder" }, cam, at("i4", "sw", 10, 10), at("i5", "game", 0, 0)] } },
                { "id": "s2", "name": "BRB", "sceneItems": { "items": [at("j1", "s1", 0, 0)] } },
            ] },
            "transitions": { "defaultTransitionId": "t1", "transitions": [{ "id": "t1", "name": "Global Transition", "type": "cut_transition", "duration": 0 }] },
        });
        let r = import_streamlabs(&raw, &ABOUT);
        let c = saved(&r.collection);
        assert_eq!((c.current.as_str(), c.scenes.len()), ("Live", 2));
        assert_eq!(shows(&c.scenes[0]), ["Game", "Spin Wheel", "Webcam", "Chat Box", "Alert Box"]);
        assert_eq!(shows(&c.scenes[1]), ["Live"]);
        assert_eq!((source(&c, "Alert Box").trigglow, source(&c, "Chat Box").trigglow), (Some(Overlay::Alerts), Some(Overlay::Chat)));
        assert!(!serde_json::to_string(&c).unwrap().contains("TOKEN"), "their addresses carry a secret");
        assert_eq!(source(&c, "Spin Wheel").kind, "color_source_v3");
        let mic = source(&c, "Mic");
        assert_eq!((mic.channel, mic.mono, mic.sync_ms, mic.filters[0].enabled), (Some(3), true, Some(200), false));
        let cam = item(&c.scenes[0], "Webcam");
        assert_eq!((cam.crop.unwrap().left, cam.folder.as_ref()), (5, Some(&c.scenes[0].folders[0].id)));
        assert_eq!(r.transition, Some(Transition { kind: "cut", ms: 50, stinger: None }));
        for (lost, code, name) in [
            (false, "streamlabs_widget", "Alert Box"),
            (false, "streamlabs_widget", "Chat Box"),
            (true, "streamlabs_widget_unsupported", "Spin Wheel"),
            (false, "group_folder", "Cam stuff"),
        ] {
            assert!(has_note(&r, lost, code, name), "{code} {name}: {:?}", r.notes);
        }
    }

    #[test]
    fn transitions() {
        let with = |transitions: Value, current: &str| {
            let mut c = obs();
            (c["transitions"], c["current_transition"]) = (transitions, current.into());
            import_obs(&c, &ABOUT)
        };
        let stinger = |path: &str| with(json!([{ "name": "S", "id": "obs_stinger_transition", "settings": { "path": path, "transition_point": 800 } }]), "S");
        assert_eq!(stinger("C:/pics/logo.png").transition, Some(Transition { kind: "stinger", ms: 500, stinger: Some(("C:/pics/logo.png".into(), 800)) }));
        let missing = stinger("C:/nope.webm");
        assert_eq!(missing.transition.as_ref().unwrap().kind, "fade");
        assert!(missing.notes.iter().any(|n| n.code == "file_missing" && n.detail == "C:/nope.webm"));
        let plugin = with(json!([{ "name": "Move", "id": "move_transition", "settings": {} }]), "Move");
        assert_eq!(plugin.transition.as_ref().unwrap().kind, "fade");
        assert!(has_note(&plugin, false, "transition", "Move"));
        assert_eq!(with(json!([]), "Corte").transition.unwrap().kind, "cut");
    }

    #[test]
    fn junk_still_gives_a_collection() {
        let twice = json!({ "sources": [{ "name": "X", "id": "scene", "settings": { "items": [{ "name": "X2" }] } }, { "name": "X2", "id": "color_source_v3", "settings": {} }] });
        for (raw, items) in [(twice, 1), (Value::Null, 0), (json!("nope"), 0)] {
            let c = import_obs(&raw, &ABOUT).collection;
            assert_eq!((c.scenes.len(), c.scenes[0].items.len()), (1, items));
            assert_eq!(import_streamlabs(&raw, &ABOUT).collection.scenes.len(), 1);
        }
    }

    #[test]
    fn overlays_by_their_address() {
        assert_eq!(overlay_of("https://trigglow.com/overlay/x"), Some(Overlay::Alerts));
        assert_eq!(overlay_of("https://www.trigglow.com/overlay/x/music-requests"), Some(Overlay::Music));
        for other in ["https://evil.com/overlay/x/chat", "https://trigglow.com/overlay/x/unknown", "https://trigglow.com/overlay/", "https://nottrigglow.com/overlay/x", ""] {
            assert_eq!(overlay_of(other), None, "{other}");
        }
    }

    #[test]
    fn a_profile_of_obs() {
        let ini = "[Video]\r\nBaseCX=2560\r\nBaseCY=1440\r\nOutputCX=1920\r\nOutputCY=1080\r\nFPSType=0\r\nFPSCommon=60\r\n[Output]\r\nMode=Simple\r\n[SimpleOutput]\r\nFilePath=C:\\\\Users\\\\me\\\\Videos\r\nRecFormat2=mp4\r\n";
        let (canvas, settings) = profile_settings(&Ini::parse(Some(ini)));
        assert_eq!(canvas, Some(Size::new(2560., 1440.)));
        assert_eq!(settings, json!({ "output": "1920x1080", "fps": 60., "recordFolder": "C:\\Users\\me\\Videos", "recordFormat": "mp4" }));
        assert_eq!(profile_settings(&Ini::parse(None)), (None, json!({})));
        let service = |s: Value| obs_service(&json!({ "settings": s }));
        assert_eq!(service(json!({ "service": "Twitch", "server": "auto", "key": " live_123 " })), Some(("twitch", String::new(), "live_123".into())));
        assert_eq!(service(json!({ "server": "rtmp://ingest.example/live", "key": "k" })), Some(("custom", "rtmp://ingest.example/live".into(), "k".into())));
        assert_eq!(service(json!({ "server": "rtmp://x", "key": "" })), None);
    }

    #[test]
    fn files_move_and_the_rest_stays() {
        let raw = json!({ "version": 1, "scenes": [{ "name": "S", "items": [] }], "sources": [
            { "name": "Img", "type": "image_source", "settings": { "file": "C:/a.png" } },
            { "name": "Vid", "type": "ffmpeg_source", "settings": { "local_file": "C:/v.mp4", "is_local_file": true } },
            { "name": "Web", "type": "ffmpeg_source", "settings": { "input": "https://x", "is_local_file": false, "local_file": "C:/keep.mp4" } },
            { "name": "Show", "type": "slideshow", "settings": { "files": [{ "value": "C:/1.png" }, { "value": "https://y/2.png" }] } },
            { "name": "Text", "type": "text_gdiplus_v3", "settings": { "file": "C:/t.txt", "read_from_file": true } },
        ] });
        let mut c = read_collection(&raw).unwrap();
        relocate_files(&mut c, |f| Some(format!("D:/studio/{}", &f[3..])));
        let of = |name: &str, key: &str| source(&c, name).settings[key].clone();
        assert_eq!(
            [of("Img", "file"), of("Vid", "local_file"), of("Web", "local_file"), of("Text", "file")],
            ["D:/studio/a.png", "D:/studio/v.mp4", "C:/keep.mp4", "D:/studio/t.txt"]
        );
        assert_eq!(of("Show", "files"), json!([{ "value": "D:/studio/1.png" }, { "value": "https://y/2.png" }]));
    }

    #[test]
    fn docks_of_obs() {
        let raw = json!([
            { "title": "Trigglow Chat", "url": "https://www.trigglow.com/dock/chat" },
            { "title": "Música", "url": "https://example.com/player?x=1" },
            { "title": "Local", "url": "http://localhost:3000" },
            { "title": "", "url": "https://nameless.example" },
            { "title": "Bad", "url": "not a url" },
        ]);
        assert_eq!(browser_docks(Some(&raw.to_string())), [("Música".to_owned(), "https://example.com/player?x=1".to_owned())]);
        assert!(browser_docks(Some("{oops")).is_empty() && browser_docks(None).is_empty());
    }
}
