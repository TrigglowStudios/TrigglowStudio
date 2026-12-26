//! Everything the editor can do to a collection. The engine is then told to show the result; nothing here needs it but
//! the sizes of the sources, which only it knows.
use super::scenes::*;
use super::settings::TRANSITIONS;
use crate::overlay_layout::{overlay_placement, scale_placement};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn holds(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }
    pub fn centre(&self) -> (f64, f64) {
        (self.x + self.width / 2., self.y + self.height / 2.)
    }
    /// The one around all of them.
    pub fn around(all: impl IntoIterator<Item = Rect>) -> Option<Rect> {
        all.into_iter().reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
        })
    }
}

/// The outline of something of that size (negative when flipped) at `at`, turned clockwise around it.
pub fn box_of(at: (f64, f64), size: (f64, f64), degrees: f64) -> Rect {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let corners = [(0., 0.), (size.0, 0.), (0., size.1), size];
    let points = corners.map(|(x, y)| Rect { x: at.0 + x * cos - y * sin, y: at.1 + x * sin + y * cos, width: 0., height: 0. });
    Rect::around(points).expect("four of them")
}

/// Whether it sounds, so the mixer lists it.
pub fn has_sound(s: &Source) -> bool {
    s.channel.is_some()
        || s.kind.starts_with("wasapi_")
        || s.kind.starts_with("pulse_")
        || ["ffmpeg_source", "browser_source", "dshow_input", "game_capture"].contains(&s.kind.as_str())
}
pub fn has_picture(s: &Source) -> bool {
    s.channel.is_none() && !s.kind.starts_with("wasapi_") && !s.kind.starts_with("pulse_")
}

/// The mixer's slider (0–1) as OBS's own: its marks, in dB, are where a mixing desk has them.
const FADER: [(f64, f64); 9] = [(0.001, -150.), (0.025, -60.), (0.075, -50.), (0.15, -40.), (0.3, -30.), (0.5, -20.), (0.75, -9.), (1., 0.), (f64::MAX, 0.)];
pub fn slider_to_db(at: f64) -> f64 {
    match FADER.windows(2).find(|w| at < w[1].0) {
        _ if at < FADER[0].0 => f64::NEG_INFINITY,
        Some(&[(a, from), (b, to)]) => from + (at - a) / (b - a) * (to - from),
        _ => 0.,
    }
}
pub fn db_to_slider(db: f64) -> f64 {
    match FADER[..8].windows(2).find(|w| db < w[1].1) {
        _ if db < FADER[0].1 => 0.,
        Some(&[(a, from), (b, to)]) => a + (db - from) / (to - from) * (b - a),
        _ => 1.,
    }
}
pub fn volume_to_db(volume: f64) -> f64 {
    20. * volume.log10()
}
pub fn db_to_volume(db: f64) -> f64 {
    10f64.powf(db / 20.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    Reset,
    RotateRight,
    RotateLeft,
    Rotate180,
    FlipAcross,
    FlipDown,
    Fit,
    Stretch,
    Centre,
    CentreDown,
    CentreAcross,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderAction {
    Fold,
    Show(bool),
    Lock(bool),
    Ungroup,
}

/// The Edit transform window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub width: f64,
    pub height: f64,
    /// `obs_bounds_type`; 0: none.
    pub fitted: u8,
    pub crop: Crop,
}

pub struct Editor {
    pub collection: Collection,
    /// By source id, before cropping, as the engine says; the scenes' is the canvas.
    pub sizes: HashMap<String, Size>,
    /// Items of the current scene.
    pub selected: HashSet<u32>,
    /// Studio mode: what goes out (a scene's id) while another one is edited.
    pub program: Option<String>,
    kinds: Kinds,
    last_id: u32,
    past: Vec<Collection>,
    future: Vec<Collection>,
    /// What the last change was: more of the same is undone with it.
    tag: String,
}

impl Editor {
    pub fn new(collection: Collection, kinds: Kinds) -> Editor {
        let mut e =
            Editor { collection, sizes: HashMap::new(), selected: HashSet::new(), program: None, kinds, last_id: 0, past: Vec::new(), future: Vec::new(), tag: String::new() };
        e.settle();
        e
    }

    // ---- what there is

    pub fn scene(&self) -> &Scene {
        self.scene_named(&self.collection.current).expect("the current one is there")
    }
    fn scene_mut(&mut self) -> &mut Scene {
        let c = &mut self.collection;
        c.scenes.iter_mut().find(|s| s.name == c.current).expect("the current one is there")
    }
    pub fn scene_named(&self, name: &str) -> Option<&Scene> {
        self.collection.scenes.iter().find(|s| s.name == name)
    }
    fn scene_by_id(&self, id: &str) -> Option<&Scene> {
        self.collection.scenes.iter().find(|s| s.id == id)
    }
    pub fn source(&self, name: &str) -> Option<&Source> {
        self.collection.sources.iter().find(|s| s.name == name)
    }
    fn source_mut(&mut self, name: &str) -> Option<&mut Source> {
        self.collection.sources.iter_mut().find(|s| s.name == name)
    }
    pub fn item(&self, id: u32) -> Option<&Item> {
        self.scene().items.iter().find(|i| i.id == id)
    }
    fn item_mut(&mut self, id: u32) -> Option<&mut Item> {
        self.scene_mut().items.iter_mut().find(|i| i.id == id)
    }
    pub fn is_alerts(&self, item: &Item) -> bool {
        self.source(&item.source).is_some_and(|s| s.trigglow == Some(Overlay::Alerts))
    }
    /// What goes out.
    pub fn on_air(&self) -> &Scene {
        self.program.as_deref().and_then(|id| self.scene_by_id(id)).unwrap_or_else(|| self.scene())
    }

    /// Before scaling and cropping; nothing until the engine says.
    pub fn natural_size(&self, item: &Item) -> Size {
        let Some(source) = self.source(&item.source) else { return self.collection.canvas };
        if source.kind == "browser_source" {
            let side = |k: &str, d: f64| source.settings.get(k).and_then(Value::as_f64).unwrap_or(d);
            return Size::new(side("width", 800.), side("height", 600.));
        }
        self.sizes.get(&source.id).copied().unwrap_or(Size::new(0., 0.))
    }
    fn cropped_size(&self, item: &Item) -> (f64, f64) {
        let (all, crop) = (self.natural_size(item), item.crop.unwrap_or_default());
        ((all.width - (crop.left + crop.right) as f64).max(0.), (all.height - (crop.top + crop.bottom) as f64).max(0.))
    }
    /// On the canvas, unturned; negative when flipped.
    fn size(&self, item: &Item) -> (f64, f64) {
        if let Some(b) = item.bounds.filter(|b| b.kind != 0) {
            return (b.width, b.height);
        }
        let (w, h) = self.cropped_size(item);
        (w * item.scale_x, h * item.scale_y)
    }
    /// Where it is on the canvas, all around.
    pub fn outline(&self, item: &Item) -> Rect {
        box_of((item.x, item.y), self.size(item), item.rotation.unwrap_or(0.))
    }

    // ---- undoing

    /// To be called before a change. Changes with the same `tag` in a row (a drag) are undone together; "" never are.
    fn keep(&mut self, tag: &str) {
        if tag.is_empty() || self.tag != tag {
            self.past.push(self.collection.clone());
            let extra = self.past.len().saturating_sub(100);
            self.past.drain(..extra);
        }
        self.future.clear();
        self.tag = tag.to_owned();
    }
    /// The next change is undone on its own, even if it is more of the same.
    pub fn new_step(&mut self) {
        self.tag.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some(before) = self.past.pop() {
            let now = self.go_to(before);
            self.future.push(now);
        }
    }
    pub fn redo(&mut self) {
        if let Some(after) = self.future.pop() {
            let now = self.go_to(after);
            self.past.push(now);
        }
    }
    /// What can be heard and which scene is on never change by undoing: that would be noticed live.
    fn go_to(&mut self, mut to: Collection) -> Collection {
        for s in &mut to.sources {
            if let Some(now) = self.collection.sources.iter().find(|x| x.id == s.id) {
                (s.volume, s.muted) = (now.volume, now.muted);
            }
        }
        let current = self.scene().id.clone();
        if let Some(same) = to.scenes.iter().find(|s| s.id == current) {
            to.current = same.name.clone();
        }
        self.tag.clear();
        let before = std::mem::replace(&mut self.collection, to);
        self.settle();
        before
    }

    /// After any change: what is new gets its number, the alerts go back to the centre, and what nothing uses goes.
    fn settle(&mut self) {
        let last = &mut self.last_id;
        for item in self.collection.scenes.iter_mut().flat_map(|s| &mut s.items) {
            if item.id == 0 {
                *last += 1;
                item.id = *last;
            }
            *last = item.id.max(*last);
        }
        let canvas = self.collection.canvas;
        let alerts = self.collection.sources.iter().find(|s| s.trigglow == Some(Overlay::Alerts)).map(|s| s.name.clone());
        for scene in 0..self.collection.scenes.len() {
            for i in 0..self.collection.scenes[scene].items.len() {
                let item = &mut self.collection.scenes[scene].items[i];
                if Some(&item.source) != alerts.as_ref() {
                    continue;
                }
                (item.rotation, item.crop) = (None, None);
                (item.scale_x, item.scale_y) = (item.scale_x.abs(), item.scale_y.abs());
                let (w, h) = self.size(&self.collection.scenes[scene].items[i]);
                let item = &mut self.collection.scenes[scene].items[i];
                (item.x, item.y) = centred(Size::new(w, h), canvas);
            }
        }
        let c = &mut self.collection;
        for s in &mut c.scenes {
            s.folders.retain(|f| s.items.iter().any(|i| i.folder.as_ref() == Some(&f.id)));
        }
        let used: HashSet<&str> = c.scenes.iter().flat_map(|s| &s.items).map(|i| i.source.as_str()).collect();
        c.sources.retain(|s| s.channel.is_some() || used.contains(s.name.as_str()));
        let here: HashSet<u32> = self.scene().items.iter().map(|i| i.id).collect();
        self.selected.retain(|id| here.contains(id));
        if self.program.as_deref().is_some_and(|id| self.scene_by_id(id).is_none()) {
            self.program = Some(self.scene().id.clone());
        }
    }

    // ---- scenes

    fn free_name(&self, wanted: &str, fallback: &str, but: Option<&str>) -> String {
        let c = &self.collection;
        let taken = c.sources.iter().map(|s| s.name.as_str()).chain(c.scenes.iter().map(|s| s.name.as_str()));
        unique_name(&clean_name(wanted).unwrap_or_else(|| fallback.into()), taken.filter(|n| Some(*n) != but))
    }

    /// Whether what goes out changed with it.
    pub fn select_scene(&mut self, name: &str) -> bool {
        if self.scene_named(name).is_none() || self.collection.current == name {
            return false;
        }
        self.collection.current = name.into();
        self.selected.clear();
        self.tag.clear();
        self.program.is_none()
    }
    pub fn set_studio_mode(&mut self, on: bool) {
        if on != self.program.is_some() {
            self.program = on.then(|| self.scene().id.clone());
        }
    }
    /// Studio mode: what is being edited goes out. False when it already was.
    pub fn send_to_program(&mut self) -> bool {
        let id = self.scene().id.clone();
        let changes = self.program.as_ref().is_some_and(|p| *p != id);
        if changes {
            self.program = Some(id);
        }
        changes
    }

    pub fn add_scene(&mut self, wanted: &str) -> String {
        self.keep("");
        let name = self.free_name(wanted, "Scene", None);
        self.collection.scenes.push(Scene { id: new_id("scn"), name: name.clone(), items: Vec::new(), folders: Vec::new(), transition: None });
        self.select_scene(&name);
        name
    }
    /// One with the usual overlays in place. If there is one of that name, what it lacks is added to it.
    pub fn add_trigglow_scene(&mut self, wanted: &str) {
        let name = clean_name(wanted).unwrap_or_else(|| "Trigglow".into());
        if self.scene_named(&name).is_some() {
            self.keep("");
            self.select_scene(&name);
        } else {
            self.add_scene(&name);
        }
        Overlay::SCENE.iter().for_each(|o| self.put_overlay(*o));
        self.settle();
    }
    /// The same sources, in the same places.
    pub fn duplicate_scene(&mut self, from: &str, wanted: &str) {
        let Some(at) = self.collection.scenes.iter().position(|s| s.name == from) else { return };
        self.keep("");
        let name = self.free_name(wanted, from, None);
        let mut copy = Scene { id: new_id("scn"), name: name.clone(), ..self.collection.scenes[at].clone() };
        copy.items.iter_mut().for_each(|i| i.id = 0);
        self.collection.scenes.insert(at + 1, copy);
        self.settle();
        self.select_scene(&name);
    }
    pub fn move_scene(&mut self, name: &str, up: bool) {
        let scenes = &self.collection.scenes;
        let Some(at) = scenes.iter().position(|s| s.name == name) else { return };
        if let Some(to) = if up { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < scenes.len()) } {
            self.keep("");
            self.collection.scenes.swap(at, to);
        }
    }
    pub fn remove_scene(&mut self, name: &str) {
        let c = &self.collection;
        if c.scenes.len() < 2 || self.scene_named(name).is_none() {
            return;
        }
        self.keep("");
        let c = &mut self.collection;
        c.scenes.retain(|s| s.name != name);
        c.scenes.iter_mut().for_each(|s| s.items.retain(|i| i.source != name));
        if c.current == name {
            c.current = c.scenes[0].name.clone();
        }
        self.settle();
    }
    /// None: the one in the settings.
    pub fn set_scene_transition(&mut self, name: &str, to: Option<(&str, u32)>) {
        let to = to.and_then(|(kind, ms)| Some(SceneTransition { kind: TRANSITIONS.iter().find(|t| **t == kind)?, ms: ms.clamp(50, 5000) }));
        self.keep("");
        if let Some(scene) = self.collection.scenes.iter_mut().find(|s| s.name == name) {
            scene.transition = to;
        }
    }

    /// Of a source or a scene; what it ends up being called.
    pub fn rename(&mut self, from: &str, wanted: &str) -> String {
        let known = self.source(from).is_some() || self.scene_named(from).is_some();
        let Some(clean) = clean_name(wanted).filter(|n| known && n != from) else { return from.into() };
        self.keep("");
        let name = self.free_name(&clean, from, Some(from));
        let c = &mut self.collection;
        let items = c.scenes.iter_mut().flat_map(|s| &mut s.items).map(|i| &mut i.source);
        items.filter(|s| *s == from).for_each(|s| *s = name.clone());
        let names = c.sources.iter_mut().map(|s| &mut s.name).chain(c.scenes.iter_mut().map(|s| &mut s.name)).chain([&mut c.current]);
        names.filter(|n| *n == from).for_each(|n| *n = name.clone());
        name
    }

    // ---- sources

    fn fits_canvas(&self, name: &str) -> bool {
        let screens = ["game_capture", "monitor_capture", "window_capture", "xshm_input_v2", "xcomposite_input", "pipewire-screen-capture-source"];
        self.source(name).is_none_or(|s| screens.contains(&s.kind.as_str()))
    }
    /// On top of the current scene, and selected.
    fn put(&mut self, item: Item) {
        let canvas = self.collection.canvas;
        let bounds = item.bounds.or_else(|| self.fits_canvas(&item.source).then_some(Bounds { width: canvas.width, height: canvas.height, kind: 2 }));
        self.scene_mut().items.push(Item { bounds, ..item });
        self.settle();
        let id = self.scene().items.last().map(|i| i.id);
        self.selected = id.into_iter().collect();
    }

    /// What it was called; None for a kind that isn't offered.
    pub fn add_source(&mut self, kind: &str, wanted: &str) -> Option<String> {
        let kind = *self.kinds.all.iter().find(|k| **k == kind)?;
        self.keep("");
        let name = self.free_name(wanted, kind, None);
        let settings = match kind {
            "game_capture" => json!({ "capture_mode": "any_fullscreen" }),
            "monitor_capture" => json!({ "monitor": 0 }),
            "browser_source" => json!({ "url": "https://trigglow.com", "width": 800, "height": 600 }),
            k if k == self.kinds.text => json!({ "text": "Trigglow" }),
            k if k == self.kinds.mic || k == self.kinds.desktop => json!({ "device_id": "default" }),
            _ => json!({}),
        };
        self.collection.sources.push(Source { id: new_id("src"), name: name.clone(), kind: kind.into(), settings: super::object(&settings), volume: 1., ..Default::default() });
        self.put(Item::new(&name));
        Some(name)
    }
    /// One source per overlay, shared by the scenes that show it.
    pub fn add_overlay(&mut self, overlay: Overlay) {
        self.keep("");
        self.put_overlay(overlay);
    }
    /// In that scene, whichever is being edited: whether the overlay is new, and whether it wasn't in the scene. None: no such scene.
    pub fn add_overlay_to(&mut self, scene: &str, overlay: Overlay) -> Option<(bool, bool)> {
        let id = self.scene_named(scene)?.id.clone();
        let count = |e: &Editor| (e.collection.sources.len(), e.scene_by_id(&id).map_or(0, |s| s.items.len()));
        let (before, editing) = (count(self), self.scene().name.clone());
        self.keep("");
        self.collection.current = scene.to_owned();
        self.put_overlay(overlay);
        self.collection.current = editing;
        self.settle();
        let after = count(self);
        Some((after.0 > before.0, after.1 > before.1))
    }
    fn put_overlay(&mut self, overlay: Overlay) {
        let canvas = self.collection.canvas;
        let place = overlay_placement(&format!("/overlay/x{}", overlay.suffix())).map(|p| scale_placement(p, (canvas.width as u32, canvas.height as u32)));
        let (x, y, w, h) = place.map_or((0., 0., 800., 600.), |p| (p.x as f64, p.y as f64, p.width as f64, p.height as f64));
        let size = if overlay == Overlay::Alerts { alerts_size(canvas) } else { Size::new(w, h) };
        let name = match self.collection.sources.iter().find(|s| s.trigglow == Some(overlay)) {
            Some(s) => s.name.clone(),
            None => {
                let name = self.free_name(overlay.source_name(), "Trigglow", None);
                let settings = super::object(&json!({ "width": size.width as u32, "height": size.height as u32, "shutdown": false }));
                let source = Source { id: new_id("src"), name: name.clone(), kind: "browser_source".into(), settings, volume: 1., trigglow: Some(overlay), ..Default::default() };
                self.collection.sources.push(source);
                name
            }
        };
        if !self.scene().items.iter().any(|i| i.source == name) {
            self.put(Item { x, y, ..Item::new(&name) });
        }
    }
    /// What can be added that is already somewhere: sources, and scenes that wouldn't end up inside themselves.
    pub fn existing(&self) -> Vec<&str> {
        let c = &self.collection;
        let sources = c.sources.iter().filter(|s| s.channel.is_none()).map(|s| s.name.as_str());
        sources.chain(c.scenes.iter().map(|s| s.name.as_str()).filter(|n| !scene_contains(&c.scenes, n, &c.current))).collect()
    }
    pub fn add_existing(&mut self, name: &str) {
        if self.existing().contains(&name) {
            self.keep("");
            self.put(Item::new(name));
        }
    }
    /// Another source like it, in the same place.
    pub fn duplicate_item(&mut self, id: u32) {
        let Some(item) = self.item(id).cloned() else { return };
        let Some(source) = self.source(&item.source).filter(|s| s.trigglow.is_none()).cloned() else { return };
        self.keep("");
        let name = self.free_name(&source.name, "Source", None);
        self.collection.sources.push(Source { id: new_id("src"), name: name.clone(), ..source });
        self.put(Item { id: 0, source: name, locked: false, ..item });
    }
    /// A text source, for whatever writes into it. False if the name is something else's.
    pub fn add_text(&mut self, scene: Option<&str>, name: &str, text: &str) -> bool {
        if let Some(s) = self.source(name) {
            return s.kind.starts_with("text_");
        }
        self.keep("");
        let (name, scene) = (self.free_name(name, "Text", None), scene.and_then(|s| self.scene_named(s)).unwrap_or(self.scene()).id.clone());
        let settings = super::object(&json!({ "text": super::cut16(text, 10_000) }));
        self.collection.sources.push(Source { id: new_id("src"), name: name.clone(), kind: self.kinds.text.into(), settings, volume: 1., ..Default::default() });
        let scene = self.collection.scenes.iter_mut().find(|s| s.id == scene).expect("just found");
        scene.items.push(Item::new(&name));
        self.settle();
        true
    }
    /// False when there is no text source called that. Not a change to undo: it isn't the streamer's.
    pub fn set_text(&mut self, name: &str, text: &str) -> bool {
        let source = self.source_mut(name).filter(|s| s.kind.starts_with("text_"));
        source.map(|s| s.settings.insert("text".into(), super::cut16(text, 10_000).into())).is_some()
    }
    /// What the engine has after its own window changed something.
    pub fn set_settings(&mut self, name: &str, filter: Option<&str>, mut settings: Settings) {
        self.keep(&format!("settings:{name}:{filter:?}"));
        if let Some(s) = self.source_mut(name) {
            match filter {
                Some(f) => s.filters.iter_mut().filter(|x| x.name == f).for_each(|f| f.settings = std::mem::take(&mut settings)),
                None => {
                    if s.trigglow.is_some() {
                        settings.remove("url");
                    }
                    s.settings = settings;
                }
            }
        }
        self.settle();
    }

    // ---- items

    /// `add` puts it in or takes it out of what is selected.
    pub fn select(&mut self, id: Option<u32>, add: bool) {
        if !add {
            self.selected = id.into_iter().collect();
        } else if let Some(id) = id
            && !self.selected.remove(&id)
        {
            self.selected.insert(id);
        }
    }
    pub fn remove_items(&mut self, ids: &[u32]) {
        self.keep("");
        self.scene_mut().items.retain(|i| !ids.contains(&i.id));
        self.settle();
    }
    pub fn set_visible(&mut self, id: u32, visible: bool) {
        self.keep("");
        if let Some(i) = self.item_mut(id) {
            i.visible = visible;
        }
    }
    /// By name, for shortcuts and automations. False if that scene doesn't show it.
    pub fn set_visible_in(&mut self, scene: &str, source: &str, visible: bool) -> bool {
        let scene = self.collection.scenes.iter_mut().find(|s| s.name == scene);
        scene.and_then(|s| s.items.iter_mut().find(|i| i.source == source)).map(|i| i.visible = visible).is_some()
    }
    pub fn set_locked(&mut self, id: u32, locked: bool) {
        self.keep("");
        if let Some(i) = self.item_mut(id) {
            i.locked = locked;
        }
    }
    /// The last of the list is drawn over the rest.
    pub fn move_item(&mut self, id: u32, to: Move) {
        let items = &self.scene().items;
        let Some(at) = items.iter().position(|i| i.id == id) else { return };
        let last = items.len() - 1;
        let to = match to {
            Move::Up => (at + 1).min(last),
            Move::Down => at.saturating_sub(1),
            Move::Top => last,
            Move::Bottom => 0,
        };
        if to != at {
            self.keep("");
            let items = &mut self.scene_mut().items;
            let item = items.remove(at);
            items.insert(to, item);
        }
    }

    /// So its outline starts at `to`.
    fn place(&mut self, id: u32, to: (f64, f64)) {
        let Some(now) = self.item(id).map(|i| self.outline(i)) else { return };
        if let Some(i) = self.item_mut(id) {
            (i.x, i.y) = (i.x + to.0 - now.x, i.y + to.1 - now.y);
        }
    }
    /// Moved or resized by its outline, as when dragging it. Locked ones stay; the alerts only change size.
    pub fn set_outline(&mut self, id: u32, to: Rect, tag: &str) {
        let Some(item) = self.item(id).filter(|i| !i.locked) else { return };
        let before = self.outline(item);
        self.keep(tag);
        if before.width > 0. && before.height > 0. {
            let (kx, ky) = (to.width.clamp(8., 16384.) / before.width, to.height.clamp(8., 16384.) / before.height);
            let item = self.item_mut(id).expect("just seen");
            match &mut item.bounds {
                Some(b) if b.kind != 0 => (b.width, b.height) = (b.width * kx, b.height * ky),
                _ => (item.scale_x, item.scale_y) = (item.scale_x * kx, item.scale_y * ky),
            }
        }
        self.place(id, (to.x.clamp(-16384., 16384.), to.y.clamp(-16384., 16384.)));
        self.settle();
    }

    pub fn transform(&self, id: u32) -> Option<Transform> {
        let i = self.item(id)?;
        let (w, h) = self.size(i);
        let fitted = i.bounds.map_or(0, |b| b.kind);
        Some(Transform { x: i.x, y: i.y, rotation: i.rotation.unwrap_or(0.), width: w.abs(), height: h.abs(), fitted, crop: i.crop.unwrap_or_default() })
    }
    pub fn set_transform(&mut self, id: u32, to: Transform, tag: &str) {
        let Some(was) = self.transform(id) else { return };
        self.keep(tag);
        let i = self.item_mut(id).expect("just seen");
        i.crop = Some(to.crop).filter(|c| *c != Crop::default());
        i.rotation = Some(to.rotation.clamp(-360., 360.)).filter(|r| *r != 0.);
        let (w, h) = (to.width.clamp(1., 16384.), to.height.clamp(1., 16384.));
        i.bounds = (to.fitted != 0).then_some(Bounds { width: w, height: h, kind: to.fitted.min(6) });
        (i.x, i.y) = (to.x.clamp(-16384., 16384.), to.y.clamp(-16384., 16384.));
        // Only if the size was changed: cropping alone keeps the scale.
        if to.fitted == 0 && ((w - was.width).abs() > 0.5 || (h - was.height).abs() > 0.5) {
            let (cw, ch) = self.cropped_size(self.item(id).expect("just seen"));
            let i = self.item_mut(id).expect("just seen");
            if cw > 0. && ch > 0. {
                (i.scale_x, i.scale_y) = ((w / cw).copysign(i.scale_x), (h / ch).copysign(i.scale_y));
            }
        }
        self.settle();
    }

    /// The Transform menu. Turning keeps the centre, and flipping the outline.
    pub fn arrange(&mut self, id: u32, how: Arrange) {
        let Some(item) = self.item(id) else { return };
        let (canvas, before) = (self.collection.canvas, self.outline(item));
        let only_size = self.is_alerts(item);
        if only_size && !matches!(how, Arrange::Reset | Arrange::Fit) {
            return;
        }
        self.keep("");
        let i = self.item_mut(id).expect("just seen");
        let whole = |kind| Some(Bounds { width: canvas.width, height: canvas.height, kind });
        match how {
            Arrange::Reset => *i = Item { id, visible: i.visible, locked: i.locked, folder: i.folder.clone(), ..Item::new(&i.source) },
            Arrange::Fit | Arrange::Stretch => (i.rotation, i.x, i.y, i.bounds) = (None, 0., 0., whole(if how == Arrange::Fit { 2 } else { 1 })),
            Arrange::RotateRight | Arrange::RotateLeft | Arrange::Rotate180 => {
                let by = [(Arrange::RotateRight, 90.), (Arrange::RotateLeft, 270.), (Arrange::Rotate180, 180.)].into_iter().find(|(h, _)| *h == how).map_or(0., |(_, d)| d);
                i.rotation = Some((i.rotation.unwrap_or(0.) + by).rem_euclid(360.)).filter(|r| *r != 0.);
                let (x, y) = before.centre();
                let now = self.outline(self.item(id).expect("just seen"));
                self.place(id, (x - now.width / 2., y - now.height / 2.));
            }
            Arrange::FlipAcross | Arrange::FlipDown => {
                let side = if how == Arrange::FlipAcross { &mut i.scale_x } else { &mut i.scale_y };
                *side = -*side;
                self.place(id, (before.x, before.y));
            }
            Arrange::Centre | Arrange::CentreAcross | Arrange::CentreDown => {
                let x = if how == Arrange::CentreDown { before.x } else { (canvas.width - before.width) / 2. };
                let y = if how == Arrange::CentreAcross { before.y } else { (canvas.height - before.height) / 2. };
                self.place(id, (x, y));
            }
        }
        self.settle();
    }

    // ---- folders

    /// A new one with these, next to the top one of them.
    pub fn add_folder(&mut self, ids: &[u32], wanted: &str) {
        if !self.scene().items.iter().any(|i| ids.contains(&i.id)) {
            return;
        }
        self.keep("");
        let folder = Folder { id: new_id("fld"), name: clean_name(wanted).unwrap_or_else(|| "Folder".into()), closed: false };
        let scene = self.scene_mut();
        scene.items.iter_mut().filter(|i| ids.contains(&i.id)).for_each(|i| i.folder = Some(folder.id.clone()));
        gather(scene, &folder.id);
        scene.folders.push(folder);
        self.settle();
    }
    pub fn rename_folder(&mut self, id: &str, wanted: &str) {
        let Some(name) = clean_name(wanted) else { return };
        self.keep("");
        self.scene_mut().folders.iter_mut().filter(|f| f.id == id).for_each(|f| f.name = name.clone());
    }
    pub fn folder(&mut self, id: &str, action: FolderAction) {
        if action != FolderAction::Fold {
            self.keep("");
        }
        let scene = self.scene_mut();
        if action == FolderAction::Fold {
            scene.folders.iter_mut().filter(|f| f.id == id).for_each(|f| f.closed = !f.closed);
        }
        for item in scene.items.iter_mut().filter(|i| i.folder.as_deref() == Some(id)) {
            match action {
                FolderAction::Fold => {}
                FolderAction::Show(on) => item.visible = on,
                FolderAction::Lock(on) => item.locked = on,
                FolderAction::Ungroup => item.folder = None,
            }
        }
        self.settle();
    }
    /// None: out of it.
    pub fn set_item_folder(&mut self, id: u32, folder: Option<&str>) {
        if folder.is_some_and(|f| !self.scene().folders.iter().any(|x| x.id == f)) {
            return;
        }
        self.keep("");
        let scene = self.scene_mut();
        scene.items.iter_mut().filter(|i| i.id == id).for_each(|i| i.folder = folder.map(Into::into));
        if let Some(folder) = folder {
            gather(scene, folder);
        }
        self.settle();
    }

    // ---- sound

    pub fn mixer(&self) -> impl Iterator<Item = &Source> {
        self.collection.sources.iter().filter(|s| has_sound(s))
    }
    /// 0–1, where the slider is.
    pub fn set_slider(&mut self, name: &str, at: f64) {
        self.set_db(name, slider_to_db(at.clamp(0., 1.)));
    }
    pub fn set_db(&mut self, name: &str, db: f64) {
        if let Some(s) = self.source_mut(name) {
            s.volume = db_to_volume(db.min(26.));
        }
    }
    /// Whether it changed.
    pub fn set_muted(&mut self, name: &str, muted: bool) -> bool {
        let source = self.source_mut(name).filter(|s| s.muted != muted);
        source.map(|s| s.muted = muted).is_some()
    }
    pub fn set_audio(&mut self, name: &str, mono: bool, sync_ms: i32, monitoring: u8, tracks: u8) {
        self.keep(&format!("audio:{name}"));
        if let Some(s) = self.source_mut(name) {
            s.mono = mono;
            s.sync_ms = Some(sync_ms.clamp(-950, 20000)).filter(|ms| *ms != 0);
            s.monitoring = Some(monitoring).filter(|m| matches!(m, 1 | 2));
            s.tracks = Some(tracks).filter(|t| *t < 63);
        }
    }
    /// What each of the six channels heard in every scene uses (1–2 desktop, 3–6 microphones); None turns one off.
    pub fn set_global_audio(&mut self, channel: u8, device: Option<&str>, name: &str) {
        if !(1..=6).contains(&channel) {
            return;
        }
        self.keep("");
        let known = self.collection.sources.iter().position(|s| s.channel == Some(channel));
        let device = device.map(|d| Value::from(super::cut16(d, 300)));
        match (known, device) {
            (Some(at), None) => drop(self.collection.sources.remove(at)),
            (Some(at), Some(device)) => drop(self.collection.sources[at].settings.insert("device_id".into(), device)),
            (None, None) => {}
            (None, Some(device)) => {
                let (name, kind) = (self.free_name(name, "Audio", None), if channel <= 2 { self.kinds.desktop } else { self.kinds.mic });
                let settings = Settings::from_iter([("device_id".into(), device)]);
                self.collection.sources.push(Source { id: new_id("src"), name, kind: kind.into(), settings, volume: 1., channel: Some(channel), ..Default::default() });
            }
        }
    }

    // ---- filters

    /// The kinds a source can get.
    pub fn filters_for(&self, name: &str) -> Vec<&'static str> {
        let Some(s) = self.source(name) else { return Vec::new() };
        let (video, audio) = (VIDEO_FILTERS.iter().filter(|_| has_picture(s)), AUDIO_FILTERS.iter().filter(|_| has_sound(s)));
        video.chain(audio).map(|f| f.0).collect()
    }
    pub fn add_filter(&mut self, to: &str, kind: &str, label: &str) {
        self.put_filters(to, vec![Filter { kind: kind.into(), name: label.into(), enabled: true, settings: Settings::new() }]);
    }
    /// All of one source's onto another, keeping what it has.
    pub fn paste_filters(&mut self, from: &str, to: &str) {
        let copied = self.source(from).filter(|_| from != to).map(|s| s.filters.clone());
        self.put_filters(to, copied.unwrap_or_default());
    }
    fn put_filters(&mut self, to: &str, filters: Vec<Filter>) {
        let fits = self.filters_for(to);
        self.keep("");
        let Some(s) = self.source_mut(to) else { return };
        for f in filters.into_iter().filter(|f| fits.contains(&f.kind.as_str())) {
            if s.filters.len() < 30 {
                let name = unique_name(&f.name, s.filters.iter().map(|x| x.name.as_str()));
                s.filters.push(Filter { name, ..f });
            }
        }
    }
    pub fn remove_filter(&mut self, of: &str, filter: &str) {
        self.keep("");
        if let Some(s) = self.source_mut(of) {
            s.filters.retain(|f| f.name != filter);
        }
    }
    pub fn enable_filter(&mut self, of: &str, filter: &str, on: bool) {
        self.keep("");
        let filters = self.source_mut(of).map(|s| s.filters.iter_mut());
        filters.into_iter().flatten().filter(|f| f.name == filter).for_each(|f| f.enabled = on);
    }
    /// They run in order: `up` makes it run earlier.
    pub fn move_filter(&mut self, of: &str, filter: &str, up: bool) {
        self.keep("");
        let Some(s) = self.source_mut(of) else { return };
        let Some(at) = s.filters.iter().position(|f| f.name == filter) else { return };
        if let Some(to) = if up { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < s.filters.len()) } {
            s.filters.swap(at, to);
        }
    }

    // ---- shortcuts

    /// "" clears it. False when those keys can't be used for that.
    pub fn set_hotkey(&mut self, key: &str, keys: &str) -> bool {
        if keys.is_empty() {
            self.collection.hotkeys.remove(key);
            return true;
        }
        let clean = clean_hotkeys(&json!({ key: keys }));
        let valid = !clean.is_empty();
        self.collection.hotkeys.extend(clean);
        valid
    }
    /// What a shortcut is for: its scene and source, by name. None if they are gone.
    pub fn hotkey_target(&self, key: &str) -> Option<HotkeyTarget> {
        let c = &self.collection;
        let scene = |id: &str| self.scene_by_id(id).map(|s| s.name.clone());
        let source = |id: &str| c.sources.iter().find(|s| s.id == id).map(|s| s.name.clone());
        let parts: Vec<_> = key.split(':').collect();
        Some(match parts[..] {
            ["scene", id] => HotkeyTarget::Scene(scene(id)?),
            [kind @ ("show" | "hide"), of, id] => HotkeyTarget::Show(scene(of)?, source(id).or_else(|| scene(id))?, kind == "show"),
            [kind @ ("mute" | "unmute"), id] => HotkeyTarget::Mute(source(id)?, kind == "mute"),
            // Muted when released, or while pressed.
            [kind @ ("ptt" | "ptm"), id] => HotkeyTarget::Hold(source(id)?, kind == "ptm"),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyTarget {
    Scene(String),
    /// In a scene, a source, shown or hidden.
    Show(String, String, bool),
    Mute(String, bool),
    /// Whether holding it mutes.
    Hold(String, bool),
}

/// A folder's items go together in the list, right under the top one.
fn gather(scene: &mut Scene, folder: &str) {
    let is_in = |i: &Item| i.folder.as_deref() == Some(folder);
    let Some(top) = scene.items.iter().rposition(is_in) else { return };
    let above = scene.items.split_off(top + 1);
    let (inside, mut below): (Vec<_>, Vec<_>) = scene.items.drain(..).partition(is_in);
    below.extend(inside.into_iter().chain(above));
    scene.items = below;
}

#[cfg(test)]
mod tests {
    use super::super::scenes::tests::NAMES;
    use super::*;

    fn editor() -> Editor {
        let mut e = Editor::new(default_collection(&NAMES, &WINDOWS, CANVAS), WINDOWS);
        let logo = e.add_source("image_source", "Logo").unwrap();
        e.sizes.insert(e.source(&logo).unwrap().id.clone(), Size::new(200., 100.));
        e
    }
    fn id(e: &Editor, source: &str) -> u32 {
        e.scene().items.iter().find(|i| i.source == source).unwrap_or_else(|| panic!("no {source}")).id
    }
    fn at(e: &Editor, source: &str) -> [f64; 4] {
        let r = e.outline(e.item(id(e, source)).unwrap());
        [r.x, r.y, r.width, r.height].map(|n| (n * 10.).round() / 10.)
    }
    fn listed(e: &Editor) -> Vec<&str> {
        e.scene().items.iter().map(|i| i.source.as_str()).collect()
    }

    #[test]
    fn outlines() {
        assert_eq!(box_of((10., 20.), (100., 50.), 0.), Rect { x: 10., y: 20., width: 100., height: 50. });
        let turned = box_of((100., 0.), (100., 50.), 90.);
        assert_eq!([turned.x, turned.y, turned.width, turned.height].map(f64::round), [50., 0., 50., 100.]);
        assert_eq!(box_of((200., 0.), (-100., 50.), 0.).x, 100.);
    }

    #[test]
    fn the_slider_is_the_one_of_obs() {
        for (at, db) in [(1., 0.), (0.75, -9.), (0.5, -20.), (0.3, -30.), (0.025, -60.), (0.625, -14.5)] {
            assert!((slider_to_db(at) - db).abs() < 1e-9 && (db_to_slider(db) - at).abs() < 1e-9, "{at} {db}");
        }
        assert_eq!((slider_to_db(0.), db_to_slider(f64::NEG_INFINITY), db_to_slider(6.)), (f64::NEG_INFINITY, 0., 1.));
        let mut e = editor();
        e.set_slider("Mic", 0.);
        assert_eq!(e.source("Mic").unwrap().volume, 0.);
        e.set_slider("Mic", 1.);
        assert_eq!(e.source("Mic").unwrap().volume, 1.);
    }

    #[test]
    fn dragging_and_undoing() {
        let mut e = editor();
        let logo = id(&e, "Logo");
        for x in [10., 20., 30.] {
            e.set_outline(logo, Rect { x, y: 5., width: 400., height: 100. }, "drag:1");
        }
        assert_eq!(at(&e, "Logo"), [30., 5., 400., 100.]);
        e.undo();
        assert_eq!(at(&e, "Logo"), [0., 0., 200., 100.], "one drag, one undo");
        e.redo();
        assert_eq!(at(&e, "Logo"), [30., 5., 400., 100.]);
        e.set_locked(logo, true);
        e.set_outline(logo, Rect::default(), "");
        assert_eq!(at(&e, "Logo"), [30., 5., 400., 100.]);
        // What is heard doesn't change by undoing.
        e.set_muted("Mic", true);
        while e.can_undo() {
            e.undo();
        }
        assert!(e.source("Mic").unwrap().muted && e.source("Logo").is_none());
    }

    #[test]
    fn the_alerts_never_leave_the_centre() {
        let mut e = editor();
        let name = Overlay::Alerts.source_name();
        let alerts = id(&e, name);
        let centre = |e: &Editor| e.outline(e.item(alerts).unwrap()).centre();
        e.set_outline(alerts, Rect { x: 0., y: 0., width: 1000., height: 500. }, "");
        assert_eq!((centre(&e), at(&e, name)[2]), ((960., 540.), 1000.));
        for how in [Arrange::RotateRight, Arrange::FlipAcross, Arrange::CentreAcross, Arrange::Stretch] {
            e.arrange(alerts, how);
            assert_eq!((centre(&e), at(&e, name)[2]), ((960., 540.), 1000.), "{how:?}");
        }
        let t = Transform { x: 3., y: 3., rotation: 45., crop: Crop { left: 9, ..Default::default() }, ..e.transform(alerts).unwrap() };
        e.set_transform(alerts, t, "");
        assert_eq!((centre(&e), e.item(alerts).unwrap().rotation, e.item(alerts).unwrap().crop), ((960., 540.), None, None));
        let size = super::super::object(&json!({ "width": 300, "height": 300, "url": "https://evil.example" }));
        e.set_settings(name, None, size);
        let (x, y) = centre(&e);
        assert!((x - 960.).abs() < 1. && (y - 540.).abs() < 1. && !e.source(name).unwrap().settings.contains_key("url"));
        e.arrange(alerts, Arrange::Reset);
        assert_eq!(at(&e, name), [810., 390., 300., 300.]);
    }

    #[test]
    fn arranging() {
        let mut e = editor();
        let logo = id(&e, "Logo");
        let mut then = |how| {
            e.arrange(logo, how);
            at(&e, "Logo")
        };
        assert_eq!(then(Arrange::Centre), [860., 490., 200., 100.]);
        assert_eq!(then(Arrange::RotateRight), [910., 440., 100., 200.]);
        assert_eq!(then(Arrange::RotateLeft), [860., 490., 200., 100.]);
        assert_eq!(then(Arrange::FlipAcross), [860., 490., 200., 100.]);
        assert_eq!(then(Arrange::Fit), [0., 0., 1920., 1080.]);
        assert_eq!(then(Arrange::Reset), [0., 0., 200., 100.]);
        assert_eq!(then(Arrange::CentreDown), [0., 490., 200., 100.]);
        // Cropping keeps the scale; asking for a size changes it.
        let t = e.transform(logo).unwrap();
        e.set_transform(logo, Transform { crop: Crop { left: 100, ..Default::default() }, ..t }, "");
        assert_eq!((at(&e, "Logo")[2], e.item(logo).unwrap().scale_x), (100., 1.));
        let t = e.transform(logo).unwrap();
        e.set_transform(logo, Transform { width: 300., ..t }, "");
        assert_eq!((at(&e, "Logo")[2], e.item(logo).unwrap().scale_x), (300., 3.));
    }

    #[test]
    fn scenes() {
        let mut e = editor();
        assert_eq!(e.add_scene("Main"), "Main 2");
        e.add_existing("Main");
        e.add_existing("Logo");
        assert_eq!(listed(&e), ["Main", "Logo"]);
        assert_eq!((e.scene().items[0].bounds.map(|b| b.kind), e.scene().items[1].bounds), (Some(2), None));
        e.select_scene("Main");
        assert!(!e.existing().contains(&"Main 2") && !e.existing().contains(&"Main"), "it would never end");
        e.rename("Main", "Live");
        assert_eq!((e.collection.current.as_str(), e.scene_named("Main 2").unwrap().items[0].source.as_str()), ("Live", "Live"));
        assert_eq!(e.rename("Logo", "Live"), "Live 2");
        e.duplicate_scene("Live", "Live copy");
        assert_eq!(e.collection.scenes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Live", "Live copy", "Main 2"]);
        let ids: HashSet<u32> = e.collection.scenes.iter().flat_map(|s| &s.items).map(|i| i.id).collect();
        assert_eq!(ids.len(), 4 + 4 + 2);
        e.remove_scene("Live");
        assert_eq!(e.scene_named("Main 2").unwrap().items.len(), 1);
        e.remove_scene("Main 2");
        e.remove_scene("Live copy");
        assert_eq!(e.collection.current, "Live copy", "one always stays");
    }

    #[test]
    fn studio_mode() {
        let mut e = editor();
        e.add_scene("B");
        e.set_studio_mode(true);
        assert!(!e.select_scene("Main"));
        assert_eq!((e.on_air().name.as_str(), e.scene().name.as_str()), ("B", "Main"));
        assert!(e.send_to_program() && !e.send_to_program());
        e.select_scene("B");
        e.remove_scene("Main");
        assert_eq!(e.on_air().name, "B");
        e.set_studio_mode(false);
        e.add_scene("C");
        assert!(e.select_scene("B"));
    }

    #[test]
    fn what_nothing_shows_goes() {
        let mut e = editor();
        e.remove_items(&[id(&e, "Logo")]);
        assert!(e.source("Logo").is_none() && e.source("Mic").is_some());
        e.undo();
        assert!(e.source("Logo").is_some());
        e.duplicate_item(id(&e, "Logo"));
        assert_eq!(listed(&e).last(), Some(&"Logo 2"));
        assert_ne!(e.source("Logo").unwrap().id, e.source("Logo 2").unwrap().id);
        e.set_global_audio(3, None, "");
        e.set_global_audio(4, Some("usb"), "Mic 2");
        assert!(e.source("Mic").is_none());
        assert_eq!((e.source("Mic 2").unwrap().channel, e.source("Mic 2").unwrap().kind.as_str()), (Some(4), "wasapi_input_capture"));
    }

    #[test]
    fn overlays_and_texts() {
        let mut e = editor();
        e.add_trigglow_scene("Trigglow");
        assert_eq!(e.scene().items.len(), Overlay::SCENE.len());
        e.add_trigglow_scene("Trigglow");
        assert_eq!((e.scene().items.len(), e.collection.scenes.len()), (Overlay::SCENE.len(), 2));
        assert!(e.add_text(Some("Main"), "Last sub", "—") && !e.add_text(None, "Mic", ""));
        assert!(e.set_text("Last sub", "Ana") && !e.set_text("Logo", "x"));
        assert_eq!(e.source("Last sub").unwrap().settings["text"], "Ana");
        assert!(e.set_visible_in("Main", "Last sub", false) && !e.set_visible_in("Trigglow", "Last sub", false));
    }

    #[test]
    fn folders() {
        let mut e = editor();
        let (display, logo) = (id(&e, "Display"), id(&e, "Logo"));
        e.add_folder(&[display, logo], " Cam ");
        assert_eq!(listed(&e), ["Game", Overlay::Alerts.source_name(), "Display", "Logo"]);
        let folder = e.scene().folders[0].id.clone();
        assert_eq!(e.scene().folders[0].name, "Cam");
        e.folder(&folder, FolderAction::Show(false));
        assert_eq!(e.scene().items.iter().filter(|i| !i.visible).count(), 2);
        e.set_item_folder(display, None);
        e.set_item_folder(logo, None);
        assert!(e.scene().folders.is_empty(), "empty ones go");
        e.undo();
        e.set_item_folder(display, Some(&folder));
        e.folder(&folder, FolderAction::Ungroup);
        assert!(e.scene().folders.is_empty());
    }

    #[test]
    fn filters_and_order() {
        let mut e = editor();
        assert!(!e.filters_for("Mic").contains(&"crop_filter") && !e.filters_for("Logo").contains(&"noise_gate_filter"));
        e.add_filter("Logo", "crop_filter", "Crop");
        e.add_filter("Logo", "crop_filter", "Crop");
        e.add_filter("Logo", "noise_gate_filter", "Gate");
        e.move_filter("Logo", "Crop 2", true);
        e.paste_filters("Logo", "Display");
        e.paste_filters("Logo", "Mic");
        let names = |e: &Editor, s| e.source(s).unwrap().filters.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!((names(&e, "Display"), names(&e, "Mic").len()), (vec!["Crop 2".to_owned(), "Crop".into()], 0));
        e.move_item(id(&e, "Logo"), Move::Bottom);
        e.move_item(id(&e, "Logo"), Move::Up);
        assert_eq!(listed(&e)[..2], ["Display", "Logo"]);
    }

    #[test]
    fn shortcuts() {
        let mut e = editor();
        let (scene, mic) = (e.scene().id.clone(), e.source("Mic").unwrap().id.clone());
        let (go, hold) = (format!("scene:{scene}"), format!("ptt:{mic}"));
        assert!(e.set_hotkey(&go, "CommandOrControl+1") && e.set_hotkey(&hold, "Mouse4") && !e.set_hotkey(&go, "Mouse4"));
        assert_eq!((e.hotkey_target(&go), e.hotkey_target(&hold)), (Some(HotkeyTarget::Scene("Main".into())), Some(HotkeyTarget::Hold("Mic".into(), false))));
        e.set_global_audio(3, None, "");
        assert_eq!(e.hotkey_target(&hold), None);
        e.set_hotkey(&go, "");
        assert_eq!(e.collection.hotkeys.len(), 1);
    }
}
