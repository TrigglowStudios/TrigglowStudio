//! Trigglow Dynamic Delay: the plugin's own controller does it (its core build, src/core-host.hpp there). It is a source
//! that takes the settings and the commands as its settings, and answers in them. While it runs, the live scene goes out
//! through a scene of the plugin's; another scene goes out without delay.
use crate::*;

pub(crate) const CORE: &str = "obs-trigglow-dynamic-delay-core";
const CONTROLLER: &str = "trigglow_delay_controller";
/// The badge of each second, one under another (scripts/draw-delay-badges.mjs).
const BADGES: &[u8] = include_bytes!("../assets/delay-badges.png");

pub(crate) struct Delay {
    handle: Owned,
    /// `<badges><seconds>.png`
    badges: String,
    /// Of the last command.
    token: i64,
    /// Something is always different, or the controller isn't asked.
    asked: i64,
    /// Filling, or on: what goes out is the plugin's.
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DelayState {
    Off,
    /// The seconds left to be behind.
    Filling(u32),
    On,
}
/// Why the badge or the bar has something to say.
#[derive(Clone, Debug, PartialEq)]
pub enum DelayNote {
    /// It turned itself off: one of the plugin's messages.
    Stopped(&'static str),
    /// Fewer seconds than asked fit in memory.
    Trimmed(u32, u32),
    /// What it keeps is lighter: how much, and the plugin's number of the cause.
    Lighter(String, u32),
}
#[derive(Clone, Debug, PartialEq)]
pub struct DelayView {
    pub state: DelayState,
    /// The seconds it really is behind.
    pub behind: u32,
    pub note: Option<DelayNote>,
    /// It has just let go: what goes out now, if it is one of the scenes.
    pub back_to: Option<String>,
}

fn write_badges(prefix: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let file = |s: u32| format!("{}{s}.png", prefix.display());
    if Path::new(&file(60)).exists() {
        return Ok(());
    }
    std::fs::create_dir_all(prefix.parent().ok_or("no folder")?)?;
    let all = image::load_from_memory(BADGES)?.into_rgba8();
    // Only the words change: the rest is just in the first one.
    let mut badge = image::imageops::crop_imm(&all, 0, 0, 500, 180).to_image();
    for s in 1..=60 {
        image::imageops::replace(&mut badge, &*image::imageops::crop_imm(&all, 145, 180 * (s - 1) + 12, 345, 128), 145, 12);
        badge.save(file(s))?;
    }
    Ok(())
}

impl Delay {
    /// None: the engine came without the plugin.
    pub fn new(engine: &Engine, data_dir: &Path) -> Option<Delay> {
        if !engine.kinds.contains(CONTROLLER) {
            return None;
        }
        let badges = data_dir.join("badges/delay-badge-v1-");
        if let Err(e) = write_badges(&badges) {
            eprintln!("[delay] the badge: {e}");
        }
        let badges = badges.to_string_lossy().replace('\\', "/");
        let settings = data(&engine.delay_settings(&badges));
        let handle = unsafe { obs_source_create_private(c(CONTROLLER).as_ptr(), c("trigglow-delay-controller").as_ptr(), settings.get()) };
        Some(Delay { handle: Owned::new(handle, obs_source_release)?, badges, token: 0, asked: 0, busy: false })
    }
}

/// What the controller says, as the bar needs it.
fn view(s: &Settings) -> DelayView {
    let n = |key: &str| s.get(key).and_then(Value::as_f64).unwrap_or_default();
    let whole = |key: &str| n(key).round() as u32;
    let said = |key: &str| s.get(key).and_then(Value::as_str).unwrap_or_default();
    let state = match said("status_state") {
        "filling" => DelayState::Filling((n("status_fill_remaining_ms") / 1000.).ceil() as u32),
        "active" => DelayState::On,
        _ => DelayState::Off,
    };
    let (asked, behind) = (whole("status_delay_seconds"), whole("status_applied_seconds"));
    let note = if state == DelayState::Off {
        match said("status_message_key") {
            "Status.CollectionChanged" => Some("studio.delayCollection"),
            "Status.ChooseLiveScene" => Some("studio.err.delay_live_scene"),
            "Status.WrapperSceneFailed" => Some("studio.err.delay_failed"),
            _ => None,
        }
        .map(DelayNote::Stopped)
    } else if s.get("health_running") == Some(&json!(true)) && n("health_level") > 0. {
        let (w, h, full_w, full_h) = (whole("health_width"), whole("health_height"), whole("health_full_width"), whole("health_full_height"));
        let (kept, out) = (n("health_capture_fps"), n("health_output_fps"));
        let size = (w > 0 && full_w > 0 && w != full_w).then(|| format!("{w}×{h} / {full_w}×{full_h}"));
        let fps = (kept > 0. && kept < out).then(|| format!("{} / {} fps", kept.round(), out.round()));
        Some(DelayNote::Lighter(size.into_iter().chain(fps).collect::<Vec<_>>().join(" · "), Some(whole("health_cause")).filter(|c| *c <= 3).unwrap_or(0)))
    } else {
        (behind > 0 && behind < asked).then_some(DelayNote::Trimmed(behind, asked))
    };
    DelayView { state, behind: if state == DelayState::Off { 0 } else { behind }, note, back_to: None }
}

impl Engine {
    fn delay_settings(&self, badges: &str) -> Value {
        let s = &self.settings;
        let scene = |id: &str| if self.scenes.contains_key(id) { id.to_owned() } else { String::new() };
        let ((num, den), (w, h)) = (fps_of(s.fps), self.output_size());
        json!({
            "live_scene": scene(&s.dyn_delay_live),
            "loading_scene": scene(&s.dyn_delay_loading),
            "delay_seconds": s.dyn_delay_seconds,
            "min_resolution_height": s.dyn_delay_quality,
            "show_overlay": s.dyn_delay_badge,
            "overlay_corner": s.dyn_delay_corner,
            "badge_prefix": badges,
            "host_fps_num": num,
            "host_fps_den": den,
            "host_base_width": self.canvas.width as u32,
            "host_base_height": self.canvas.height as u32,
            "host_output_width": w,
            "host_output_height": h,
            "host_adapter": 0,
        })
    }
    /// Tells the controller how things are, and a command. It has answered when this returns.
    fn ask_delay(&mut self, command: Option<&str>) -> Option<Settings> {
        let d = self.delay.as_ref()?;
        let mut all = self.delay_settings(&d.badges);
        all["poll"] = (d.asked + 1).into();
        if let Some(command) = command {
            all["command"] = command.into();
            all["command_token"] = (d.token + 1).into();
        }
        let d = self.delay.as_mut()?;
        d.asked += 1;
        d.token += i64::from(command.is_some());
        let p = d.handle.get();
        unsafe { obs_source_update(p, data(&all).get()) };
        Some(read_data(Owned::new(unsafe { obs_source_get_settings(p) }, obs_data_release)?.get()))
    }
    fn follow_delay(&mut self, command: Option<&str>) -> Option<DelayView> {
        let mut now = view(&self.ask_delay(command)?);
        let d = self.delay.as_mut()?;
        let was = std::mem::replace(&mut d.busy, now.state != DelayState::Off);
        if was && !d.busy {
            // The plugin has put back what was on before it.
            now.back_to = shown().map(|p| text(unsafe { obs_source_get_name(p.get()) })).filter(|id| self.scenes.contains_key(id));
            if now.back_to.is_some() {
                self.on_air.clone_from(&now.back_to);
            }
        }
        Some(now)
    }

    pub fn has_delay(&self) -> bool {
        self.delay.is_some()
    }
    /// Filling, or on.
    pub fn delaying(&self) -> bool {
        self.delay.as_ref().is_some_and(|d| d.busy)
    }
    /// How it goes. None: there is no plugin.
    pub fn delay(&mut self) -> Option<DelayView> {
        self.follow_delay(None)
    }
    /// The error is one of `studio.err.*`.
    pub fn set_delay(&mut self, on: bool) -> Result<DelayView, &'static str> {
        let now = self.follow_delay(Some(if on { "enable" } else { "disable" })).ok_or("delay_unavailable")?;
        match &now.note {
            Some(DelayNote::Stopped("studio.err.delay_live_scene")) if on => Err("delay_live_scene"),
            _ if on && now.state == DelayState::Off => Err("delay_failed"),
            _ => Ok(now),
        }
    }
    /// Its encoder makes room for the one of an output that is about to start.
    pub(crate) fn delay_makes_room(&mut self) {
        if self.delaying() {
            self.ask_delay(Some("output_starting"));
        }
    }
    /// The scenes are about to be other ones: it ends with the ones it was for.
    pub fn end_delay(&mut self) {
        if self.delaying() {
            self.ask_delay(Some("collection_changing"));
            self.delay.iter_mut().for_each(|d| d.busy = false);
            self.on_air = None;
        }
    }
    /// The plugin's scene, when that one has to go out through it.
    pub(crate) fn delayed(&mut self, scene: &str) -> Option<Owned> {
        if !self.delaying() {
            return None;
        }
        let now = self.ask_delay(None)?;
        let said = |key: &str| now.get(key).and_then(Value::as_str).unwrap_or_default();
        if said("status_state") != "active" || said("status_live_scene") != scene {
            return None;
        }
        Owned::new(unsafe { obs_get_source_by_name(c(said("status_wrapper_scene")).as_ptr()) }, obs_source_release)
    }
}

/// The plugin leaves scenes of its own, with its filters, and OBS closes the plugins before it frees the scenes: they go
/// first. The plugin does nothing the second time it is told.
pub(crate) fn let_go() {
    unsafe extern "C" fn keep(all: P, scene: P) -> bool {
        let all = unsafe { &mut *all.cast::<Vec<Owned>>() };
        all.extend(Owned::new(unsafe { obs_source_get_ref(scene) }, obs_source_release));
        true
    }
    unsafe {
        let module = obs_get_module(c(CORE).as_ptr());
        if module.is_null() {
            return;
        }
        let unload = os_dlsym(obs_get_module_lib(module), c("obs_module_unload").as_ptr());
        if !unload.is_null() {
            std::mem::transmute::<P, unsafe extern "C" fn()>(unload)();
        }
        let mut left: Vec<Owned> = Vec::new();
        obs_enum_scenes(keep, (&raw mut left).cast());
        left.iter().for_each(|scene| obs_source_remove(scene.get()));
    }
}

/// What goes out, or is on its way.
pub(crate) fn shown() -> Option<Owned> {
    unsafe {
        let transition = Owned::new(obs_get_output_source(0), obs_source_release)?;
        Owned::new(obs_transition_get_active_source(transition.get()), obs_source_release)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(v: Value) -> DelayView {
        view(v.as_object().unwrap())
    }

    #[test]
    fn says_how_the_delay_goes() {
        let filling = said(json!({ "status_state": "filling", "status_fill_remaining_ms": 4200, "status_delay_seconds": 30, "status_applied_seconds": 12 }));
        assert_eq!((filling.state, filling.behind, filling.note), (DelayState::Filling(5), 12, Some(DelayNote::Trimmed(12, 30))));
        let off = said(json!({ "status_state": "inactive", "status_message_key": "Status.CollectionChanged", "status_applied_seconds": 0 }));
        assert_eq!((off.state, off.note), (DelayState::Off, Some(DelayNote::Stopped("studio.delayCollection"))));
        let lighter = said(json!({
            "status_state": "active", "status_delay_seconds": 10, "status_applied_seconds": 10, "health_running": true, "health_level": 2, "health_cause": 2,
            "health_width": 1280, "health_height": 720, "health_full_width": 1920, "health_full_height": 1080, "health_capture_fps": 30.0, "health_output_fps": 60.0,
        }));
        assert_eq!(lighter.note, Some(DelayNote::Lighter("1280×720 / 1920×1080 · 30 / 60 fps".into(), 2)));
    }
}
