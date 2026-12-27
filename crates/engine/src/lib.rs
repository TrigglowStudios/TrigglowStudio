//! The broadcast engine: OBS's libobs inside the app. It is told what there should be ([`Engine::show`]) and changes
//! only what is different. All of it is called from one thread; what the engine says from its own arrives as [`Signal`]s.
mod delay;
mod ffi;
mod output;
mod preview;
mod properties;
mod trial;

pub use delay::{DelayNote, DelayState, DelayView};
use ffi::*;
pub use ffi::{Target, is_there};
pub use output::{Out, Signal, What};
pub use preview::{Display, Marks, Picture, Shows};
pub use properties::devices;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use studio_core::studio::editor::{Editor, has_sound};
use studio_core::studio::props::Property;
use studio_core::studio::scenes::{Filter, Item, Settings, Size, Source, own_brand};
use studio_core::studio::settings::{Broadcast, fps_of};
pub use trial::Trial;

/// What it needs to know when it starts.
pub struct Start<'a> {
    /// Where OBS's files are, on Windows.
    pub dir: &'a Path,
    /// Where its plugins keep theirs.
    pub data: &'a Path,
    /// As OBS calls it: "es-ES".
    pub locale: &'a str,
    pub canvas: Size,
}

#[cfg(windows)]
const MODULES: &[&str] = &[
    "image-source",
    "obs-browser",
    "win-capture",
    "win-dshow",
    "win-wasapi",
    "obs-text",
    "obs-ffmpeg",
    "obs-x264",
    "obs-nvenc",
    "obs-qsv11",
    "coreaudio-encoder",
    "nv-filters",
    "obs-filters",
    "obs-transitions",
    "obs-outputs",
    "rtmp-services",
    "obs-trigglow-dynamic-delay-core",
];
#[cfg(not(windows))]
const MODULES: &[&str] = &[
    "image-source",
    "obs-browser",
    "linux-capture",
    "linux-pipewire",
    "linux-pulseaudio",
    "linux-v4l2",
    "text-freetype2",
    "obs-ffmpeg",
    "obs-x264",
    "obs-nvenc",
    "obs-qsv11",
    "obs-filters",
    "obs-transitions",
    "obs-outputs",
    "rtmp-services",
    "obs-trigglow-dynamic-delay-core",
];

/// The loudest it was since last asked, in dB (-∞: silence).
struct Meter {
    peak: Arc<AtomicU32>,
    handle: P,
}
extern "C" fn on_level(peak: P, _: *const f32, peaks: *const f32, _: *const f32) {
    let loudest = unsafe { std::slice::from_raw_parts(peaks, 8) }.iter().copied().filter(|p| p.is_finite()).fold(f32::NEG_INFINITY, f32::max);
    let peak = unsafe { &*(peak as *const AtomicU32) };
    if loudest > f32::from_bits(peak.load(Ordering::Relaxed)) {
        peak.store(loudest.to_bits(), Ordering::Relaxed);
    }
}
impl Meter {
    fn new(source: P) -> Meter {
        let peak = Arc::new(AtomicU32::new(f32::NEG_INFINITY.to_bits()));
        let handle = unsafe { obs_volmeter_create(1) };
        unsafe {
            obs_volmeter_add_callback(handle, on_level, Arc::as_ptr(&peak) as P);
            obs_volmeter_attach_source(handle, source);
        }
        Meter { peak, handle }
    }
}
impl Drop for Meter {
    fn drop(&mut self) {
        unsafe {
            obs_volmeter_remove_callback(self.handle, on_level, Arc::as_ptr(&self.peak) as P);
            obs_volmeter_destroy(self.handle);
        }
    }
}

struct LiveFilter {
    handle: Owned,
    is: Filter,
}
struct LiveSource {
    filters: Vec<LiveFilter>,
    meter: Option<Meter>,
    is: Source,
    /// Its settings with the address of the overlay in them.
    settings: Settings,
    handle: Owned,
}
impl Drop for LiveSource {
    fn drop(&mut self) {
        if let Some(channel) = self.is.channel {
            unsafe { obs_set_output_source(channel.into(), null_mut()) }
        }
        self.meter = None;
        unsafe { obs_source_remove(self.handle.get()) }
    }
}
struct LiveItem {
    id: u32,
    /// The id of what it shows.
    shows: String,
    handle: P,
    is: Item,
}
struct LiveScene {
    items: Vec<LiveItem>,
    handle: Owned,
}
impl LiveScene {
    fn source(&self) -> P {
        unsafe { obs_scene_get_source(self.handle.get()) }
    }
}
impl Drop for LiveScene {
    fn drop(&mut self) {
        unsafe { obs_source_remove(self.source()) }
    }
}

/// One of the numbers in the bar and the Stats window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub fps: f64,
    pub render_ms: f64,
    /// Percent of the whole computer.
    pub cpu: f64,
    pub memory: u64,
    pub disk_free: u64,
    /// Frames missed by drawing, out of all.
    pub lagged: (u32, u32),
    /// By encoding.
    pub skipped: (u32, u32),
    /// By the network.
    pub dropped: (u32, u32),
    pub stream_bytes: u64,
    pub stream_kbps: u32,
    pub record_bytes: u64,
    pub record_kbps: u32,
}

pub struct Engine {
    settings: Broadcast,
    canvas: Size,
    /// The streamer's overlays, up to their id. None: they show nothing.
    overlays: Option<String>,
    on_air: Option<String>,
    transition: Option<(&'static str, Owned)>,
    outputs: output::Outputs,
    delay: Option<delay::Delay>,
    /// The outputs and the picture are still made with settings from before.
    behind: bool,
    signals: Receiver<Signal>,
    signal: Sender<Signal>,
    scenes: HashMap<String, LiveScene>,
    sources: HashMap<String, LiveSource>,
    /// The kinds of source it can make.
    kinds: HashSet<String>,
    cpu: Owned,
    /// When the bytes were last counted, to know how fast they go.
    counted: (Instant, [u64; 2], [u32; 2]),
}

extern "C" fn on_log(level: i32, format: S, args: P, _: P) {
    let mut line = DStr { array: null_mut(), len: 0, capacity: 0 };
    unsafe { dstr_vprintf(&mut line, format, args) };
    let said = text(line.array);
    unsafe { bfree(line.array.cast()) };
    if level <= 300 {
        eprintln!("[engine] {said}");
    }
}

impl Engine {
    /// Only once at a time.
    pub fn start(how: &Start, settings: &Broadcast) -> Result<Engine, String> {
        load(how.dir)?;
        let _ = std::fs::create_dir_all(how.data);
        let path = |p: PathBuf| c(&p.to_string_lossy().replace('\\', "/"));
        unsafe {
            base_set_log_handler(on_log, null_mut());
            #[cfg(target_os = "linux")]
            {
                obs_set_nix_platform(1);
                obs_set_nix_platform_display(x_display()?);
            }
            if cfg!(windows) {
                obs_add_data_path(c(&format!("{}/data/libobs/", how.dir.to_string_lossy().replace('\\', "/"))).as_ptr());
            }
            if !obs_startup(c(how.locale).as_ptr(), path(how.data.into()).as_ptr(), null_mut()) {
                return Err("obs_startup".into());
            }
        }
        let (signal, signals) = channel();
        let cpu = Owned::new(unsafe { os_cpu_usage_info_start() }, os_cpu_usage_info_destroy).ok_or("cpu")?;
        let mut engine = Engine {
            settings: settings.clone(),
            canvas: how.canvas,
            overlays: None,
            on_air: None,
            transition: None,
            outputs: Default::default(),
            delay: None,
            behind: false,
            signals,
            signal,
            scenes: HashMap::new(),
            sources: HashMap::new(),
            kinds: HashSet::new(),
            cpu,
            counted: (Instant::now(), [0; 2], [0; 2]),
        };
        engine.reset_video()?;
        if !unsafe { obs_reset_audio(&AudioInfo { rate: settings.sample_rate, speakers: speakers(settings.channels) }) } {
            return Err("obs_reset_audio".into());
        }
        engine.set_monitoring();
        engine.load_modules(how.dir);
        engine.kinds = list(obs_enum_input_types).collect();
        engine.delay = delay::Delay::new(&engine, how.data);
        Ok(engine)
    }

    fn load_modules(&self, dir: &Path) {
        for name in MODULES {
            let (bin, data) = if cfg!(windows) {
                (dir.join(format!("obs-plugins/64bit/{name}.dll")), dir.join(format!("data/obs-plugins/{name}")))
            } else {
                let ours = dir.join("obs-plugins/64bit");
                let libs = ["/usr/lib/x86_64-linux-gnu/obs-plugins", "/usr/lib/obs-plugins", "/usr/lib64/obs-plugins"].map(Path::new);
                let bin = [&*ours].into_iter().chain(libs).map(|d| d.join(format!("{name}.so"))).find(|p| p.exists());
                (bin.unwrap_or_default(), format!("/usr/share/obs/obs-plugins/{name}").into())
            };
            if !bin.exists() {
                continue;
            }
            let path = |p: &Path| c(&p.to_string_lossy().replace('\\', "/"));
            let mut module = null_mut();
            unsafe {
                if obs_open_module(&mut module, path(&bin).as_ptr(), path(&data).as_ptr()) != 0 || !obs_init_module(module) {
                    eprintln!("[engine] {name} is not available");
                }
            }
        }
        unsafe { obs_post_load_modules() };
    }

    /// Never above the canvas: that would only stretch it.
    fn output_size(&self) -> (u32, u32) {
        let (w, h) = self.settings.output_size();
        if h as f64 <= self.canvas.height { (w, h) } else { (self.canvas.width as u32, self.canvas.height as u32) }
    }

    fn reset_video(&mut self) -> Result<(), String> {
        let s = &self.settings;
        let one_of = |from: &[(&str, i32)], v: &str| from.iter().find(|x| x.0 == v).map_or(from[0].1, |x| x.1);
        let ((fps_num, fps_den), (out_w, out_h)) = (fps_of(s.fps), self.output_size());
        let module = c(if cfg!(windows) { "libobs-d3d11" } else { "libobs-opengl" });
        let mut v = VideoInfo {
            module: module.as_ptr(),
            fps_num,
            fps_den,
            base_w: self.canvas.width as u32,
            base_h: self.canvas.height as u32,
            out_w,
            out_h,
            format: one_of(&[("NV12", 2), ("I420", 1), ("I444", 10)], s.color_format),
            adapter: 0,
            gpu: true,
            space: one_of(&[("709", 2), ("601", 1), ("sRGB", 3)], s.color_space),
            range: one_of(&[("partial", 1), ("full", 2)], s.color_range),
            scale: one_of(&[("bicubic", 2), ("bilinear", 3), ("lanczos", 4), ("area", 5)], s.scale_filter),
        };
        match unsafe { obs_reset_video(&mut v) } {
            0 => Ok(()),
            code => Err(format!("obs_reset_video {code}")),
        }
    }

    fn set_monitoring(&self) {
        let known = monitoring_devices().into_iter().find(|d| d.0 == self.settings.monitoring_device);
        let (id, name) = known.unwrap_or(("default".into(), "Default".into()));
        unsafe { obs_set_audio_monitoring_device(c(&name).as_ptr(), c(&id).as_ptr()) };
    }

    /// False: what couldn't change because something is going out will, next time.
    pub fn set_settings(&mut self, to: &Broadcast) -> bool {
        let from = std::mem::replace(&mut self.settings, to.clone());
        if from.monitoring_device != to.monitoring_device {
            self.set_monitoring();
        }
        let transition = |s: &Broadcast| (s.transition, s.stinger_file.clone(), s.stinger_point_ms);
        if transition(&from) != transition(to) {
            self.transition = None;
        }
        // What the picture and the encoders are made with.
        let made_of = |s: &Broadcast| Broadcast {
            transition: "",
            transition_ms: 0,
            stinger_file: String::new(),
            stinger_point_ms: 0,
            hotkey_stream: String::new(),
            hotkey_record: String::new(),
            hotkey_delay: String::new(),
            dyn_delay_seconds: 0,
            dyn_delay_quality: 0,
            dyn_delay_live: String::new(),
            dyn_delay_loading: String::new(),
            dyn_delay_badge: false,
            dyn_delay_corner: 0,
            target: String::new(),
            custom_docks: Vec::new(),
            monitoring_device: String::new(),
            discord_streamer_mode: false,
            remux: false,
            ..s.clone()
        };
        self.behind |= made_of(&from) != made_of(to);
        self.catch_up()
    }
    /// What had to wait for everything to end, once it has. False: not yet.
    pub fn catch_up(&mut self) -> bool {
        if !self.behind {
            return true;
        }
        if self.outputs.any_active() {
            return false;
        }
        self.behind = false;
        self.outputs.clear();
        if let Err(e) = self.reset_video() {
            eprintln!("[engine] {e}");
        }
        true
    }

    /// The kinds of source it can make.
    pub fn kinds(&self) -> &HashSet<String> {
        &self.kinds
    }

    /// `<web>/overlay/<id>`; None when signed out.
    pub fn set_overlays(&mut self, base: Option<String>) {
        self.overlays = base;
    }

    // ---- what is shown

    fn settings_of(&self, s: &Source) -> Settings {
        let mut settings = s.settings.clone();
        if let Some(overlay) = s.trigglow {
            let url = self.overlays.as_ref().map_or("about:blank".into(), |base| format!("{base}{}", overlay.suffix()));
            settings.insert("url".into(), url.into());
        }
        settings
    }

    /// Makes the engine have exactly what the editor says, and learns the sizes of its sources.
    pub fn show(&mut self, e: &mut Editor) {
        let c = &e.collection;
        for s in &c.sources {
            self.show_source(s);
        }
        for scene in &c.scenes {
            self.scenes.entry(scene.id.clone()).or_insert_with(|| {
                let handle = Owned::new(unsafe { obs_scene_create(ffi::c(&scene.id).as_ptr()) }, obs_scene_release).expect("a scene");
                LiveScene { items: Vec::new(), handle }
            });
        }
        let ids: HashMap<&str, &str> = c.sources.iter().map(|s| (s.name.as_str(), s.id.as_str())).chain(c.scenes.iter().map(|s| (s.name.as_str(), s.id.as_str()))).collect();
        for scene in &c.scenes {
            self.show_items(&scene.id, &scene.items, &ids);
        }
        self.put_on_air(e);
        // What is gone, only when nothing shows it any more.
        let kept: HashSet<&str> = ids.into_values().collect();
        self.scenes.retain(|id, _| kept.contains(id.as_str()));
        self.sources.retain(|id, _| kept.contains(id.as_str()));
        self.read_sizes(e);
    }

    /// Whether any changed: some only know theirs after a while (a camera, a video).
    pub fn read_sizes(&self, e: &mut Editor) -> bool {
        let size = |s: &LiveSource| unsafe { Size::new(obs_source_get_width(s.handle.get()).into(), obs_source_get_height(s.handle.get()).into()) };
        let now: HashMap<String, Size> = self.sources.iter().map(|(id, s)| (id.clone(), size(s))).collect();
        let changed = e.sizes != now;
        e.sizes = now;
        changed
    }

    /// As this version of OBS has it: an older one, on Linux, may only know the first one of its kind. None: it hasn't.
    fn kind_here(&self, kind: &str) -> Option<String> {
        let first = kind.rsplit_once("_v").filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())).map(|(name, _)| name);
        [Some(kind), first].into_iter().flatten().find(|k| self.kinds.contains(*k)).map(str::to_owned)
    }

    fn show_source(&mut self, s: &Source) {
        let settings = self.settings_of(s);
        if self.sources.get(&s.id).is_some_and(|live| live.is.kind != s.kind) {
            self.sources.remove(&s.id);
        }
        let new = !self.sources.contains_key(&s.id);
        if new {
            let Some(kind) = self.kind_here(&s.kind) else { return };
            let handle = unsafe { obs_source_create(c(&kind).as_ptr(), c(&s.id).as_ptr(), data(&Value::Object(settings.clone())).get(), null_mut()) };
            let Some(handle) = Owned::new(handle, obs_source_release) else { return };
            let meter = has_sound(s).then(|| Meter::new(handle.get()));
            self.sources.insert(s.id.clone(), LiveSource { filters: Vec::new(), meter, is: s.clone(), settings: settings.clone(), handle });
        }
        let live = self.sources.get_mut(&s.id).expect("just made");
        let p = live.handle.get();
        let was = std::mem::replace(&mut live.is, s.clone());
        unsafe {
            if live.settings != settings {
                obs_source_reset_settings(p, data(&Value::Object(settings.clone())).get());
                live.settings = settings;
            }
            if new || was.volume != s.volume {
                obs_source_set_volume(p, s.volume as f32);
            }
            if new || was.muted != s.muted {
                obs_source_set_muted(p, s.muted);
            }
            if new || (was.mono, was.monitoring, was.sync_ms, was.tracks) != (s.mono, s.monitoring, s.sync_ms, s.tracks) {
                obs_source_set_flags(p, if s.mono { 2 } else { 0 });
                obs_source_set_monitoring_type(p, s.monitoring.unwrap_or(0).into());
                obs_source_set_sync_offset(p, i64::from(s.sync_ms.unwrap_or(0)) * 1_000_000);
                obs_source_set_audio_mixers(p, s.tracks.unwrap_or(63).into());
            }
            if new && let Some(channel) = s.channel {
                obs_set_output_source(channel.into(), p);
            }
        }
        live.show_filters(&s.filters);
    }

    fn show_items(&mut self, scene: &str, items: &[Item], ids: &HashMap<&str, &str>) {
        let wanted: Vec<(&Item, &str, P)> = items
            .iter()
            .filter_map(|i| {
                let id = *ids.get(i.source.as_str())?;
                let shown = self.sources.get(id).map(|s| s.handle.get()).or_else(|| self.scenes.get(id).map(|s| s.source()))?;
                Some((i, id, shown))
            })
            .collect();
        let live = self.scenes.get_mut(scene).expect("it was made");
        live.items.retain(|l| {
            let kept = wanted.iter().any(|(i, id, _)| i.id == l.id && *id == l.shows);
            if !kept {
                unsafe { obs_sceneitem_remove(l.handle) };
            }
            kept
        });
        for (at, (item, id, shown)) in wanted.into_iter().enumerate() {
            let found = live.items.iter().position(|l| l.id == item.id);
            let new = found.is_none();
            let now = found.unwrap_or_else(|| {
                let handle = unsafe { obs_scene_add(live.handle.get(), shown) };
                live.items.push(LiveItem { id: item.id, shows: id.into(), handle, is: item.clone() });
                live.items.len() - 1
            });
            if live.items[now].handle.is_null() {
                continue;
            }
            if new || live.items[now].is != *item {
                place(live.items[now].handle, item);
                live.items[now].is = item.clone();
            }
            if now != at && at < live.items.len() {
                unsafe { obs_sceneitem_set_order_position(live.items[now].handle, at as i32) };
                let moved = live.items.remove(now);
                live.items.insert(at, moved);
            }
        }
    }

    /// With the scene's own transition, or the one in the settings.
    fn put_on_air(&mut self, e: &Editor) {
        let scene = e.on_air();
        let to = self.scenes[&scene.id].source();
        let changes = self.on_air.as_ref() != Some(&scene.id);
        let late = changes.then(|| self.delayed(&scene.id)).flatten();
        let (kind, ms) = scene.transition.map_or((self.settings.transition, self.settings.transition_ms), |t| (t.kind, t.ms));
        if self.transition.as_ref().is_none_or(|t| changes && t.0 != kind) {
            self.set_transition(kind, to);
        }
        let transition = self.transition.as_ref().expect("just made").1.get();
        if changes {
            unsafe {
                if let Some(late) = late {
                    obs_transition_set(transition, late.get());
                } else if kind == "cut" || self.on_air.is_none() {
                    obs_transition_set(transition, to);
                } else {
                    obs_transition_start(transition, 0, ms, to);
                }
            }
            self.on_air = Some(scene.id.clone());
        }
    }
    fn set_transition(&mut self, kind: &'static str, to: P) {
        let s = &self.settings;
        let (id, settings) = match kind {
            "stinger" if s.stinger_file.is_empty() => ("fade_transition".into(), json!({})),
            "stinger" => ("obs_stinger_transition".into(), json!({ "path": s.stinger_file, "transition_point_type": 0, "transition_point": s.stinger_point_ms })),
            kind => (format!("{kind}_transition"), json!({})),
        };
        let make = |id: &str| unsafe { obs_source_create_private(c(id).as_ptr(), c("transition").as_ptr(), data(&settings).get()) };
        let new = Owned::new(make(&id), obs_source_release).or_else(|| Owned::new(make("cut_transition"), obs_source_release)).expect("a transition");
        unsafe {
            // It starts from what was on.
            obs_transition_set(new.get(), delay::shown().map_or(to, |p| p.get()));
            obs_set_output_source(0, new.get());
        }
        self.transition = Some((kind, new));
    }

    // ---- what the app asks

    pub fn signals(&self) -> Vec<Signal> {
        self.signals.try_iter().collect()
    }

    /// By source id, the loudest since the last time, in dB.
    pub fn levels(&self) -> HashMap<String, f32> {
        let level = |m: &Meter| f32::from_bits(m.peak.swap(f32::NEG_INFINITY.to_bits(), Ordering::Relaxed));
        self.sources.iter().filter_map(|(id, s)| Some((id.clone(), level(s.meter.as_ref()?)))).collect()
    }

    /// Whether it can make that kind of source.
    pub fn has(&self, kind: &str) -> bool {
        self.kind_here(kind).is_some()
    }
    /// What it calls a kind of source or filter, in its language.
    pub fn label(&self, kind: &str) -> String {
        let name = own_brand(&text(unsafe { obs_source_get_display_name(c(kind).as_ptr()) }));
        if name.is_empty() { kind.into() } else { name }
    }
    /// The encoders for the stream this computer has, the best first.
    pub fn encoders(&self) -> Vec<&'static str> {
        let have: HashSet<String> = list(obs_enum_encoder_types).collect();
        output::ENCODERS.into_iter().chain(output::MODERN_ENCODERS).filter(|e| have.contains(*e)).collect()
    }

    /// Of a source (by id), or of one of its filters.
    pub fn properties(&self, source: &str, filter: Option<&str>) -> Vec<Property> {
        let Some(p) = self.handle(source, filter) else { return Vec::new() };
        let (props, settings) = unsafe { (Owned::new(obs_source_properties(p), obs_properties_destroy), Owned::new(obs_source_get_settings(p), obs_data_release)) };
        let (Some(props), Some(settings)) = (props, settings) else { return Vec::new() };
        let mut all = properties::read(&props, &settings);
        if filter.is_none() && self.sources[source].is.trigglow.is_some() {
            all.retain(|p| p.name != "url"); // the account's, never changed by hand
        }
        for (value, name) in all.iter_mut().flat_map(|p| &mut p.items) {
            // Lists of sources have their ids.
            if let Some(s) = value.as_str().and_then(|v| self.sources.get(v)) {
                name.clone_from(&s.is.name);
            }
        }
        all
    }
    /// Changes one, if it is there and can hold that. What all of its settings are then, for the editor.
    pub fn set_property(&mut self, source: &str, filter: Option<&str>, name: &str, value: &Value) -> Option<Settings> {
        let property = self.properties(source, filter).into_iter().find(|p| p.name == name)?;
        let value = property.field.clean(value)?;
        unsafe { obs_source_update(self.handle(source, filter)?, data(&json!({ name: value })).get()) };
        self.settle_properties(source, filter)
    }
    /// The same, after pressing one of its buttons.
    pub fn press(&mut self, source: &str, filter: Option<&str>, name: &str) -> Option<Settings> {
        let p = self.handle(source, filter)?;
        unsafe {
            let props = Owned::new(obs_source_properties(p), obs_properties_destroy)?;
            let button = obs_properties_get(props.get(), c(name).as_ptr());
            if !button.is_null() && obs_property_get_type(button) == 8 {
                obs_property_button_clicked(button, p);
            }
        }
        self.settle_properties(source, filter)
    }
    /// Some change others when they are read.
    fn settle_properties(&mut self, source: &str, filter: Option<&str>) -> Option<Settings> {
        self.properties(source, filter);
        let p = self.handle(source, filter)?;
        let settings = read_data(Owned::new(unsafe { obs_source_get_settings(p) }, obs_data_release)?.get());
        // Already so: showing the editor's won't do it again.
        let live = self.sources.get_mut(source)?;
        match filter {
            Some(f) => live.filters.iter_mut().filter(|x| x.is.name == f).for_each(|x| x.is.settings = settings.clone()),
            None => live.settings = settings.clone(),
        }
        Some(settings)
    }
    fn handle(&self, source: &str, filter: Option<&str>) -> Option<P> {
        let s = self.sources.get(source)?;
        match filter {
            Some(name) => s.filters.iter().find(|f| f.is.name == name).map(|f| f.handle.get()),
            None => Some(s.handle.get()),
        }
    }

    pub fn stats(&mut self) -> Stats {
        let (stream, record) = (self.outputs.stream(), self.outputs.record());
        let bytes = |o: Option<P>| o.map_or(0, |o| unsafe { obs_output_get_total_bytes(o) });
        let now = [bytes(stream), bytes(record)];
        let counted = &mut self.counted;
        let passed = counted.0.elapsed().as_secs_f64();
        if passed > 0.5 {
            let kbps = |i: usize| (now[i].saturating_sub(counted.1[i]) as f64 * 8. / 1000. / passed).round() as u32;
            *counted = (Instant::now(), now, [kbps(0), kbps(1)]);
        }
        unsafe {
            let video = obs_get_video();
            let folder = c(&self.settings.record_folder);
            Stats {
                fps: obs_get_active_fps(),
                render_ms: obs_get_average_frame_time_ns() as f64 / 1e6,
                cpu: os_cpu_usage_info_query(self.cpu.get()),
                memory: os_get_proc_resident_size(),
                disk_free: os_get_free_disk_space(folder.as_ptr()),
                lagged: (obs_get_lagged_frames(), obs_get_total_frames()),
                skipped: (video_output_get_skipped_frames(video), video_output_get_total_frames(video)),
                dropped: stream.map_or((0, 0), |o| (obs_output_get_frames_dropped(o) as u32, obs_output_get_total_frames(o) as u32)),
                stream_bytes: now[0],
                stream_kbps: counted.2[0],
                record_bytes: now[1],
                record_kbps: counted.2[1],
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.outputs.stop_all();
        self.delay = None;
        unsafe { (0..7).for_each(|channel| obs_set_output_source(channel, null_mut())) };
        self.transition = None;
        self.outputs.clear();
        self.scenes.clear();
        self.sources.clear();
        unsafe { obs_shutdown() };
    }
}

impl LiveSource {
    fn show_filters(&mut self, wanted: &[Filter]) {
        let p = self.handle.get();
        let same = |a: &Filter, b: &Filter| a.name == b.name && a.kind == b.kind;
        self.filters.retain(|f| {
            let kept = wanted.iter().any(|w| same(w, &f.is));
            if !kept {
                unsafe { obs_source_filter_remove(p, f.handle.get()) };
            }
            kept
        });
        for (at, w) in wanted.iter().enumerate() {
            let found = self.filters.iter().position(|f| same(w, &f.is));
            let settings = || data(&Value::Object(w.settings.clone()));
            let now = found.unwrap_or_else(|| {
                let handle = unsafe { obs_source_create_private(c(&w.kind).as_ptr(), c(&w.name).as_ptr(), settings().get()) };
                if let Some(handle) = Owned::new(handle, obs_source_release) {
                    unsafe { obs_source_filter_add(p, handle.get()) };
                    self.filters.push(LiveFilter { handle, is: Filter { enabled: true, ..w.clone() } });
                }
                self.filters.len().wrapping_sub(1)
            });
            let Some(live) = self.filters.get_mut(now).filter(|f| same(w, &f.is)) else { continue };
            unsafe {
                if live.is.settings != w.settings {
                    obs_source_reset_settings(live.handle.get(), settings().get());
                }
                if live.is.enabled != w.enabled {
                    obs_source_set_enabled(live.handle.get(), w.enabled);
                }
            }
            live.is = w.clone();
            if now != at && at < self.filters.len() {
                let moved = self.filters.remove(now);
                // The engine counts from the last one to run.
                unsafe { obs_source_filter_set_index(p, moved.handle.get(), self.filters.len() - at) };
                self.filters.insert(at, moved);
            }
        }
    }
}

fn place(handle: P, i: &Item) {
    let v = |x: f64, y: f64| Vec2 { x: x as f32, y: y as f32 };
    let crop = i.crop.unwrap_or_default();
    let bounds = i.bounds.filter(|b| b.kind != 0);
    unsafe {
        obs_sceneitem_defer_update_begin(handle);
        obs_sceneitem_set_visible(handle, i.visible);
        obs_sceneitem_set_pos(handle, &v(i.x, i.y));
        obs_sceneitem_set_rot(handle, i.rotation.unwrap_or(0.) as f32);
        obs_sceneitem_set_scale(handle, &v(i.scale_x, i.scale_y));
        obs_sceneitem_set_crop(handle, &ItemCrop { left: crop.left as i32, top: crop.top as i32, right: crop.right as i32, bottom: crop.bottom as i32 });
        obs_sceneitem_set_bounds_type(handle, bounds.map_or(0, |b| b.kind.into()));
        if let Some(b) = bounds {
            obs_sceneitem_set_bounds(handle, &v(b.width, b.height));
        }
        obs_sceneitem_defer_update_end(handle);
    }
}

fn list(next: unsafe fn(usize, *mut S) -> bool) -> impl Iterator<Item = String> {
    (0..).map_while(move |i| {
        let mut id = std::ptr::null();
        unsafe { next(i, &mut id) }.then(|| text(id))
    })
}

fn speakers(channels: &str) -> i32 {
    [("mono", 1), ("2.1", 3), ("4.0", 4), ("4.1", 5), ("5.1", 6), ("7.1", 8)].into_iter().find(|c| c.0 == channels).map_or(2, |c| c.1)
}

/// Where monitored sound can play: id and name.
/// The addresses of this computer a stream can leave from: each with its name.
pub fn networks() -> Vec<(String, String)> {
    properties::choices(unsafe { obs_get_output_properties(c"rtmp_output".as_ptr()) }, "bind_ip")
}
pub fn monitoring_devices() -> Vec<(String, String)> {
    extern "C" fn one(to: P, name: S, id: S) -> bool {
        unsafe { &mut *(to as *mut Vec<(String, String)>) }.push((text(id), text(name)));
        true
    }
    let mut out: Vec<(String, String)> = Vec::new();
    unsafe { obs_enum_audio_monitoring_devices(one, (&raw mut out).cast()) };
    out
}
