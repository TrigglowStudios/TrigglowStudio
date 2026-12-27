//! The broadcast editor: the engine, the scenes and what the streamer does to them. It lives on while another screen
//! shows, so the stream does too.
pub mod advise;
mod delay;
mod dialog;
pub mod discord;
mod docks;
pub mod form;
mod menu;
pub mod output;
mod pane;
mod projectors;
mod seat;
mod view;
mod windows;

use crate::system::{Held, set_ducking, set_priority};
use docks::Docks;
use gpui::*;
use menu::{Entry, Menus};
use output::canvas_of;
use pane::{Pane, Place};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use studio_core::locale::Locale;
use studio_core::studio::editor::{Editor, Transform};
use studio_core::studio::mouse::{Cursor, Keys, Mouse, Region};
pub use studio_core::studio::scenes::HERE;
use studio_core::studio::scenes::{Collection, DefaultNames, Size, canvas_for, default_collection, rescale_collection};
use studio_core::studio::settings::{Broadcast, size_of};
use studio_core::texts::{tr, tr_with};

use studio_engine::{Display, Engine, Marks, Out, Shows, Signal, Start, Stats, Target, What};
use studio_services::app::Studio;
use studio_services::broadcast::Files;

/// The scene being edited (what goes out, outside studio mode), and what goes out in studio mode.
const PREVIEW: usize = 0;
const PROGRAM: usize = 1;

/// One of the two pictures.
#[derive(Default)]
struct Screen {
    // The engine lets go of it before it is gone.
    display: Option<Display>,
    pane: Option<Pane>,
}
impl Screen {
    /// None hides it. Whether it has just been made.
    fn place(&mut self, engine: &Engine, at: Option<Place>, shows: &Shows, window: &Window) -> bool {
        if self.pane.is_none() && at.is_some() {
            self.pane = Pane::new(window);
        }
        let Some(pane) = &mut self.pane else { return false };
        let resized = pane.place(at);
        let new = self.display.is_none() && at.is_some();
        match &self.display {
            Some(d) if resized => d.resize(pane.size().0, pane.size().1),
            None if new => self.display = engine.display(Target::new(pane.id()), pane.size(), shows.clone()),
            _ => {}
        }
        if let Some(d) = &self.display {
            d.set_enabled(at.is_some());
        }
        new
    }
}
/// In the screen's own pixels.
fn physical(b: Bounds<Pixels>, window: &Window) -> Place {
    let n = |v: Pixels| (f32::from(v) * window.scale_factor()).round();
    (n(b.origin.x) as i32, n(b.origin.y) as i32, n(b.size.width) as u32, n(b.size.height) as u32)
}

pub enum Power {
    Starting,
    On,
    /// What went wrong.
    Off(String),
}

/// It asks for the broadcast's settings.
pub struct Settings;
impl EventEmitter<Settings> for Desk {}
/// What a page next to it wants.
impl EventEmitter<crate::web::Ask> for Desk {}

pub struct Desk {
    seat: seat::Mine,
    screens: [Screen; 2],
    projectors: Vec<projectors::Projector>,
    // After its displays.
    engine: Option<Engine>,
    stand_in: Option<discord::StandIn>,
    pub power: Power,
    docks: Docks,
    studio: Studio,
    locale: Locale,
    editor: Editor,
    files: Files,
    settings: Broadcast,
    mouse: Mouse,
    cursor: Cursor,
    /// Each source's sound, by its id.
    levels: HashMap<String, f32>,
    stats: Stats,
    live: bool,
    recording: bool,
    /// Asking where to stream.
    starting: bool,
    pub advice: advise::Advice,
    /// None: nobody has asked how it goes.
    delay: Option<studio_engine::DelayView>,
    /// What to tell, and whether it is bad news.
    message: (SharedString, bool),
    menus: Menus,
    copied_transform: Option<Transform>,
    copied_filters: Option<String>,
    save_at: Option<Instant>,
    /// The settings and the canvas the engine started with.
    begun: (Broadcast, Size),
    /// The screen's height.
    tall: u32,
    /// The last change waits for what is going out to end.
    pub later: bool,
    /// The shortcuts that act while held: the keys, whose sound, whether they mute it, and whether they are down.
    held: Vec<(String, String, bool, Option<bool>)>,
    keyboard: Option<Held>,
    ticks: u32,
    shown: bool,
    /// How wide it is.
    wide: Pixels,
    focus: FocusHandle,
    window: AnyWindowHandle,
}

/// OBS's names of the languages; Valencian uses the Catalan one.
fn engine_locale(l: Locale) -> &'static str {
    match l {
        Locale::En => "en-US",
        Locale::Es => "es-ES",
        Locale::PtBr => "pt-BR",
        Locale::Zh => "zh-CN",
        Locale::Fr => "fr-FR",
        Locale::It => "it-IT",
        Locale::De => "de-DE",
        Locale::Ru => "ru-RU",
        Locale::Ko => "ko-KR",
        Locale::Ja => "ja-JP",
        Locale::Hi => "hi-IN",
        Locale::Ca | Locale::CaValencia => "ca-ES",
        Locale::Uk => "uk-UA",
        Locale::Eu => "eu-ES",
        Locale::Gl => "gl-ES",
    }
}

/// Where the engine is: next to the app, or anywhere while developing. Linux has the system's.
pub fn engine_dir() -> PathBuf {
    let named = std::env::var_os("TRIGGLOW_OBS_DIR").filter(|_| cfg!(debug_assertions)).map(PathBuf::from);
    named.or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("engine"))).unwrap_or_default()
}

impl Desk {
    pub fn new(studio: Studio, locale: Locale, web: crate::web::Place, window: &mut Window, cx: &mut Context<Self>) -> Desk {
        let settings = studio.broadcast();
        let tall = window.display(cx).map_or(1080., |d| f32::from(d.bounds().size.height) * window.scale_factor());
        let tall = tall.round() as u32;
        let canvas = canvas_of(&settings, tall);
        let t = |key| tr(locale, key);
        let files = Files::new(studio.data_dir().join("studio"), t("studio.default.collection"));
        let editor = Editor::new(files.read(canvas).unwrap_or_else(|| starter(locale, canvas)), HERE);
        cx.observe_window_activation(window, |d, _, cx| d.check_menus(cx)).detach();
        // One frame first: the engine takes a moment to load.
        cx.spawn_in(window, async move |this: WeakEntity<Desk>, cx: &mut AsyncWindowContext| {
            cx.background_executor().timer(Duration::from_millis(60)).await;
            let _ = this.update(cx, |d, cx| d.power_on(canvas, cx));
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                if this.update(cx, |d, cx| d.tick(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        // Often: whoever holds a key to talk is talking already.
        cx.spawn(async move |this: WeakEntity<Desk>, cx: &mut AsyncApp| {
            while this.update(cx, |d, cx| d.check_held(cx)).is_ok() {
                cx.background_executor().timer(Duration::from_millis(25)).await;
            }
        })
        .detach();
        Desk {
            begun: (settings.clone(), canvas),
            tall,
            later: false,
            held: Vec::new(),
            keyboard: None,
            screens: Default::default(),
            projectors: Vec::new(),
            engine: None,
            stand_in: None,
            power: Power::Starting,
            seat: seat::Mine::new(studio.seat()),
            docks: Docks::new(web, studio.docks_away()),
            studio,
            locale,
            editor,
            files,
            settings,
            mouse: Mouse::default(),
            cursor: Cursor::Arrow,
            levels: HashMap::new(),
            stats: Stats::default(),
            live: false,
            recording: false,
            starting: false,
            advice: Default::default(),
            delay: None,
            message: Default::default(),
            menus: Menus::default(),
            copied_transform: None,
            copied_filters: None,
            save_at: None,
            ticks: 0,
            shown: false,
            wide: px(0.),
            focus: cx.focus_handle(),
            window: window.window_handle(),
        }
    }

    pub fn t(&self, key: &str) -> SharedString {
        tr(self.locale, key).to_owned().into()
    }
    pub fn t_with(&self, key: &str, vars: &[(&str, &str)]) -> SharedString {
        tr_with(self.locale, key, vars).into()
    }
    fn say(&mut self, text: SharedString, bad: bool) {
        self.message = (text, bad);
    }
    /// One of `studio.err.*`, or what the engine said.
    fn say_error(&mut self, error: &str) {
        let known = self.t(&format!("studio.err.{error}"));
        let text = if known.starts_with("studio.err.") { self.t_with("studio.err.generic", &[("error", error)]) } else { known };
        self.say(text, true);
    }

    pub fn collection(&self) -> &Collection {
        &self.editor.collection
    }
    /// The device of one of the channels heard in every scene, if it is on.
    pub fn channel_device(&self, channel: u8) -> Option<String> {
        let source = self.editor.collection.sources.iter().find(|s| s.channel == Some(channel))?;
        Some(source.settings.get("device_id").and_then(Value::as_str).unwrap_or("default").to_owned())
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    // ---- The engine

    fn power_on(&mut self, canvas: Size, cx: &mut Context<Self>) {
        let start = Start { dir: &engine_dir(), data: &self.studio.data_dir().join("studio"), locale: engine_locale(self.locale), canvas };
        match Engine::start(&start, &self.settings) {
            Ok(mut engine) => {
                engine.set_overlays(self.studio.overlay_base());
                self.engine = Some(engine);
                self.power = Power::On;
                // Discord only looks at the programs' names on Windows.
                if cfg!(windows) && self.settings.discord_streamer_mode {
                    let started = std::env::current_exe().and_then(|exe| discord::StandIn::start(&exe, &self.studio.data_dir().join("discord")));
                    self.stand_in = started.map_err(|e| eprintln!("[discord] {e}")).ok();
                }
                set_priority(self.settings.process_priority);
                if self.settings.disable_ducking {
                    set_ducking(false);
                }
                self.find_held(cx);
                self.changed(cx);
            }
            Err(e) => {
                eprintln!("[engine] {e}");
                self.power = Power::Off(e);
                cx.notify();
            }
        }
    }

    /// Before the window goes away.
    pub fn power_off(&mut self, cx: &mut Context<Self>) {
        self.save();
        self.docks.close_all(cx);
        self.close_projectors(cx);
        self.screens = Default::default();
        self.engine = None;
        self.stand_in = None;
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.ticks = self.ticks.wrapping_add(1);
        if self.save_at.is_some_and(|at| at <= Instant::now()) {
            self.save();
        }
        let Some(engine) = &mut self.engine else { return };
        let signals = engine.signals();
        let second = self.ticks.is_multiple_of(20);
        if self.ticks.is_multiple_of(5) && engine.read_sizes(&mut self.editor) {
            engine.show(&mut self.editor);
            self.mark();
        }
        let Some(engine) = &mut self.engine else { return };
        let mut redraw = second || !signals.is_empty();
        if self.shown || self.live || self.recording {
            let levels = engine.levels();
            // A silent mixer isn't drawn again.
            redraw |= levels.iter().any(|(id, db)| *db > -60. || self.levels.get(id).is_some_and(|was| *was > -60.));
            self.levels = levels;
        }
        if second {
            self.stats = engine.stats();
            self.live = engine.active(Out::Stream);
            self.recording = engine.active(Out::Record);
            self.check_delay(cx);
        }
        signals.into_iter().for_each(|s| self.on_signal(s));
        self.serve(second, cx);
        if redraw && self.shown {
            cx.notify();
        }
    }

    fn on_signal(&mut self, Signal(out, what): Signal) {
        self.tell_signal(out, &what);
        let file = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        match (out, what) {
            (Out::Replay, _) => {}
            (Out::Stream, What::Started) => self.live = true,
            (Out::Stream, What::Reconnecting) => self.say(self.t("studio.reconnecting"), true),
            (Out::Stream, What::Reconnected) => self.say("".into(), false),
            (Out::Record, What::Started) => self.recording = true,
            (Out::Record, What::Saved(path)) => self.say(self.t_with("studio.recSaved", &[("file", &file(&path))]), false),
            (Out::Record, What::Copied(Ok(path))) => self.say(self.t_with("studio.remuxed", &[("file", &file(&path))]), false),
            (Out::Record, What::Copied(Err(_))) => self.say(self.t("studio.remuxFailed"), true),
            (_, What::Stopped(how)) => {
                if out == Out::Stream {
                    self.live = false;
                } else {
                    self.recording = false;
                }
                if let Err(e) = how {
                    self.say_error(&e);
                }
            }
            _ => {}
        }
    }

    fn go_live(&mut self, cx: &mut Context<Self>) {
        if self.starting || self.live {
            return;
        }
        if self.trying() {
            return self.say(self.t("studio.ac.running"), true);
        }
        self.starting = true;
        self.say("".into(), false);
        let studio = self.studio.clone();
        let asked = tokio::spawn(async move { studio.stream_target().await });
        cx.spawn(async move |this: WeakEntity<Desk>, cx: &mut AsyncApp| {
            let target = asked.await.unwrap_or(Err("offline"));
            let _ = this.update(cx, |d, cx| {
                d.starting = false;
                let started = match (target, &mut d.engine) {
                    (Ok((server, key)), Some(engine)) => engine.start_stream(&server, &key),
                    (Err(e), _) => Err(e.to_owned()),
                    _ => return,
                };
                match started {
                    Ok(()) => d.live = true,
                    Err(e) => d.say_error(&e),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn record(&mut self, on: bool) {
        if on && self.trying() {
            return self.say(self.t("studio.ac.running"), true);
        }
        let Some(engine) = &mut self.engine else { return };
        if !on {
            engine.stop(Out::Record);
        } else if let Err(e) = engine.start_recording() {
            self.say_error(&e);
        } else {
            self.recording = true;
        }
    }
    fn stop_stream(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.stop(Out::Stream);
        }
    }

    // ---- The scenes

    /// Something was done to them: it shows, and it is saved in a moment.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = &mut self.engine {
            engine.show(&mut self.editor);
        }
        self.tell_changes();
        self.point();
        self.check_projectors(cx);
        self.save_at.get_or_insert_with(|| Instant::now() + Duration::from_millis(500));
        cx.notify();
    }
    fn edit<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor) -> R) -> R {
        let r = f(&mut self.editor);
        self.changed(cx);
        r
    }
    fn save(&mut self) {
        if self.save_at.take().is_some()
            && let Err(e) = self.files.save(&self.editor.collection)
        {
            eprintln!("[scenes] {e}");
        }
    }

    pub fn busy(&self) -> bool {
        self.live || self.recording || self.starting || self.trying()
    }
    /// Another collection takes the place of this one. Not while something is going out.
    fn reopen(&mut self, change: impl FnOnce(&mut Files) -> std::io::Result<()>, cx: &mut Context<Self>) {
        if self.busy() {
            return self.say(self.t("studio.imp.err.busy"), true);
        }
        self.save();
        if let Err(e) = change(&mut self.files) {
            eprintln!("[scenes] {e}");
        }
        let canvas = self.editor.collection.canvas;
        self.replace(self.files.read(canvas).unwrap_or_else(|| starter(self.locale, canvas)), cx);
    }

    /// The kinds of source the engine can make.
    pub fn kinds(&self) -> std::collections::HashSet<String> {
        self.engine.as_ref().map(|e| e.kinds().clone()).unwrap_or_default()
    }
    /// Scenes from another program take the place of these, which are kept.
    pub fn take_import(&mut self, new: Collection, cx: &mut Context<Self>) -> bool {
        if self.busy() {
            return false;
        }
        if let Err(e) = self.files.keep_backup(&self.editor.collection) {
            eprintln!("[scenes] {e}");
            return false;
        }
        self.replace(new, cx);
        self.read_settings(cx);
        true
    }
    pub fn has_backup(&self) -> bool {
        self.files.read_backup(self.editor.collection.canvas).is_some()
    }
    /// Back to the scenes from before the import.
    pub fn undo_import(&mut self, cx: &mut Context<Self>) -> bool {
        let old = self.files.read_backup(self.editor.collection.canvas).filter(|_| !self.busy());
        old.map(|c| self.replace(c, cx)).is_some()
    }
    fn replace(&mut self, new: Collection, cx: &mut Context<Self>) {
        if let Some(engine) = &mut self.engine {
            engine.end_delay();
        }
        self.editor = Editor::new(rescale_collection(new, self.editor.collection.canvas), HERE);
        self.mouse = Mouse::default();
        self.seat.forget();
        self.changed(cx);
        self.find_held(cx);
        cx.emit(output::Rebound);
    }

    // ---- The pictures

    /// Each one at what it has to show.
    fn point(&mut self) {
        let Some(engine) = &self.engine else { return };
        // While there is a delay, what goes out isn't what is being edited.
        let shows = if self.editor.program.is_some() || self.delay_on() { Shows::Only(self.editor.scene().id.clone()) } else { Shows::Program };
        if let Some(d) = &mut self.screens[PREVIEW].display {
            engine.point(d, shows);
        }
        self.mark();
    }
    fn mark(&self) {
        if let Some(d) = &self.screens[PREVIEW].display {
            d.mark(Marks::of(&self.editor, &self.mouse));
        }
    }

    /// Under the element that keeps its place; None: nowhere.
    fn place(&mut self, which: usize, at: Option<Place>, window: &Window) {
        let Some(engine) = &self.engine else { return };
        if self.screens[which].place(engine, at, &Shows::Program, window) && which == PREVIEW {
            self.point();
        }
    }
    /// What was over the editor has gone.
    pub fn uncovered(&self) {
        self.docks.redraw();
    }
    /// How wide the editor is, if it is what the window shows.
    pub fn show(&mut self, wide: Option<Pixels>, locale: Locale, window: &Window, cx: &mut Context<Self>) {
        self.locale = locale;
        let on = wide.is_some();
        self.wide = wide.unwrap_or(self.wide);
        if std::mem::replace(&mut self.shown, on) != on && !on {
            self.close_menus(cx);
            self.place(PREVIEW, None, window);
            self.place(PROGRAM, None, window);
            self.docks.hide_but(|_| false);
        }
    }
    /// Somebody else signed in, or nobody is: the engine goes on with their overlays, or none.
    pub fn signed(&mut self, cx: &mut Context<Self>) {
        self.docks.close_all(cx);
        if let Some(engine) = &mut self.engine {
            engine.set_overlays(self.studio.overlay_base());
        }
        self.changed(cx);
    }

    /// Where that is on the canvas, and canvas pixels per pixel.
    fn on_canvas(&self, p: Point<Pixels>, b: Bounds<Pixels>, k: f32) -> ((f64, f64), f64) {
        let c = self.editor.collection.canvas;
        let px = |v: Pixels| f64::from(f32::from(v) * k);
        let region = Region::new((c.width, c.height), (px(b.size.width), px(b.size.height)));
        (region.to_canvas((px(p.x - b.left()), px(p.y - b.top()))), region.per_px)
    }
    fn press(&mut self, e: &MouseDownEvent, b: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        let ((at, per_px), under) = (self.on_canvas(e.position, b, window.scale_factor()), self.mouse.hover);
        match e.button {
            MouseButton::Left if e.click_count == 2 && under.is_some() => {
                self.mouse.release();
                self.open_item(under.expect("just seen"), window, cx);
            }
            MouseButton::Left => self.mouse.press(&mut self.editor, at, per_px, keys(e.modifiers)),
            MouseButton::Right => {
                self.editor.select(under, false);
                let entries = match under {
                    Some(id) => self.item_menu(id, cx),
                    None => vec![menu::item(self.t("studio.addSource"), |d, window, cx| d.pick_source(window, cx))],
                };
                self.open_menu(entries, e.position, window, cx);
            }
            _ => return,
        }
        self.mark();
        cx.notify();
    }
    fn moved(&mut self, e: &MouseMoveEvent, b: Bounds<Pixels>, k: f32, cx: &mut Context<Self>) {
        let (at, per_px) = self.on_canvas(e.position, b, k);
        let (again, cursor) = self.mouse.moved(&mut self.editor, at, per_px, keys(e.modifiers));
        if self.mouse.dragging() && again {
            self.changed(cx);
        } else if again || cursor != self.cursor {
            self.mark();
            cx.notify();
        }
        self.cursor = cursor;
    }
    fn release(&mut self, cx: &mut Context<Self>) {
        if self.mouse.dragging() {
            self.mouse.release();
            self.changed(cx);
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        let step = if m.shift { 10. } else { 1. };
        let by = match key {
            "left" => (-step, 0.),
            "right" => (step, 0.),
            "up" => (0., -step),
            "down" => (0., step),
            "z" if m.control && !m.shift => return self.edit(cx, Editor::undo),
            "y" | "z" if m.control => return self.edit(cx, Editor::redo),
            "delete" => return self.remove_selected(window, cx),
            _ => return,
        };
        if m.control || m.alt {
            return;
        }
        let e = &self.editor;
        let free = e.scene().items.iter().filter(|i| e.selected.contains(&i.id) && !i.locked && !e.is_alerts(i));
        let to: Vec<_> = free.map(|i| (i.id, e.outline(i))).collect();
        if !to.is_empty() {
            cx.stop_propagation();
            self.edit(cx, |e| to.into_iter().for_each(|(id, r)| e.set_outline(id, studio_core::studio::editor::Rect { x: r.x + by.0, y: r.y + by.1, ..r }, "nudge")));
        }
    }
}

fn keys(m: Modifiers) -> Keys {
    Keys { control: m.control, alt: m.alt, shift: m.shift }
}

fn starter(locale: Locale, canvas: Size) -> studio_core::studio::scenes::Collection {
    let t = |key| tr(locale, key);
    let names = DefaultNames {
        scene: t("studio.default.scene"),
        display: t("studio.default.display"),
        game: t("studio.default.game"),
        desktop: t("studio.default.desktop"),
        mic: t("studio.default.mic"),
    };
    default_collection(&names, &HERE, canvas)
}
