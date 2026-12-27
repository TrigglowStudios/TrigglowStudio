//! The broadcast's settings, as the app's settings change them, and its shortcuts.
use super::*;
use crate::system::{set_ducking, set_priority};
use serde_json::json;
use studio_core::studio::editor::HotkeyTarget;

/// The shortcuts are other ones, or for other things.
pub struct Rebound;
impl EventEmitter<Rebound> for Desk {}

/// Among the shortcuts' actions, those of the broadcast's settings: this and the setting's name.
pub const OUTPUT: &str = "output:";
pub const OUTPUT_KEYS: [(&str, &str); 3] = [("output:hotkeyStream", "studio.hkStream"), ("output:hotkeyRecord", "studio.hkRecord"), ("output:hotkeyDelay", "studio.hkDelay")];

/// What can be chosen on this computer. Asking takes a moment: not for every redraw.
#[derive(Default)]
pub struct Choices {
    pub encoders: Vec<&'static str>,
    pub monitoring: Vec<(String, String)>,
    pub networks: Vec<(String, String)>,
    pub outputs: Vec<(String, String)>,
    pub inputs: Vec<(String, String)>,
}

impl Desk {
    pub fn settings(&self) -> &Broadcast {
        &self.settings
    }
    pub fn choices(&self) -> Choices {
        let Some(engine) = &self.engine else { return Choices::default() };
        Choices {
            encoders: engine.encoders(),
            monitoring: studio_engine::monitoring_devices(),
            networks: studio_engine::networks(),
            outputs: studio_engine::devices(HERE.desktop),
            inputs: studio_engine::devices(HERE.mic),
        }
    }
    /// What the engine started with isn't what is asked for now: the canvas, and the sound.
    pub fn to_restart(&self) -> (bool, bool) {
        let (b, s) = (&self.begun.0, &self.settings);
        (canvas_of(s, self.tall) != self.begun.1, (b.sample_rate, b.channels) != (s.sample_rate, s.channels))
    }
    /// The canvas that follows this screen.
    pub fn screen_canvas(&self) -> Size {
        canvas_for(self.tall)
    }
    pub fn canvas(&self) -> Size {
        canvas_of(&self.settings, self.tall)
    }

    /// Some of the settings, by the name they are saved with.
    pub fn set(&mut self, changes: &Value, cx: &mut Context<Self>) {
        let mut to = self.settings.clone();
        to.update(changes);
        self.studio.save_broadcast(&to);
        self.take_settings(to, cx);
    }
    /// Those saved: another profile's, or where to stream changed with the keys.
    pub fn read_settings(&mut self, cx: &mut Context<Self>) {
        self.take_settings(self.studio.broadcast(), cx);
    }
    fn take_settings(&mut self, to: Broadcast, cx: &mut Context<Self>) {
        let from = std::mem::replace(&mut self.settings, to);
        let to = &self.settings;
        if from.process_priority != to.process_priority {
            set_priority(to.process_priority);
        }
        if from.disable_ducking != to.disable_ducking {
            set_ducking(!to.disable_ducking);
        }
        self.seat.replay_failed = false;
        self.later = self.engine.as_mut().is_some_and(|e| !e.set_settings(to));
        let keys = |b: &Broadcast| (b.hotkey_stream.clone(), b.hotkey_record.clone(), b.hotkey_delay.clone());
        if keys(&from) != keys(to) {
            cx.emit(Rebound);
        }
        cx.notify();
    }

    /// One of the six channels heard in every scene: a device, or none.
    pub fn set_global_audio(&mut self, channel: u8, device: Option<&str>, cx: &mut Context<Self>) {
        let name = self.t(if channel <= 2 { "studio.default.desktop" } else { "studio.default.mic" });
        let name = match channel {
            1 | 3 => name.to_string(),
            2 => format!("{name} 2"),
            n => format!("{name} {}", n - 2),
        };
        self.edit(cx, |e| e.set_global_audio(channel, device, &name));
    }

    // ---- Shortcuts

    /// Those pressed once: what each one is for, and its keys.
    pub fn hotkeys(&self) -> Vec<(String, String)> {
        let output = [&self.settings.hotkey_stream, &self.settings.hotkey_record, &self.settings.hotkey_delay];
        let output = OUTPUT_KEYS.iter().zip(output).filter(|(_, keys)| !keys.is_empty()).map(|((action, _), keys)| (action.to_string(), keys.clone()));
        let pressed = |(key, _): &(&String, &String)| self.editor.hotkey_target(key).is_some_and(|t| !matches!(t, HotkeyTarget::Hold(..)));
        output.chain(self.editor.collection.hotkeys.iter().filter(pressed).map(|(k, v)| (k.clone(), v.clone()))).collect()
    }
    pub fn hotkey(&self, action: &str) -> Option<String> {
        let keys = match action {
            "output:hotkeyStream" => &self.settings.hotkey_stream,
            "output:hotkeyRecord" => &self.settings.hotkey_record,
            "output:hotkeyDelay" => &self.settings.hotkey_delay,
            _ => self.editor.collection.hotkeys.get(action)?,
        };
        Some(keys.clone()).filter(|k| !k.is_empty())
    }
    /// "" clears it.
    pub fn set_hotkey(&mut self, action: &str, keys: &str, cx: &mut Context<Self>) {
        match action.strip_prefix(OUTPUT) {
            Some(setting) => self.set(&json!({ setting: keys }), cx),
            None => {
                self.edit(cx, |e| e.set_hotkey(action, keys));
                self.find_held(cx);
                cx.emit(Rebound);
            }
        }
    }
    pub fn run_hotkey(&mut self, action: &str, cx: &mut Context<Self>) {
        match action {
            "output:hotkeyStream" if self.live => self.stop_stream(),
            "output:hotkeyStream" => self.go_live(cx),
            "output:hotkeyRecord" => self.record(!self.recording),
            "output:hotkeyDelay" => self.toggle_delay(cx),
            _ => match self.editor.hotkey_target(action) {
                Some(HotkeyTarget::Scene(name)) => {
                    self.edit(cx, |e| e.select_scene(&name));
                }
                Some(HotkeyTarget::Show(scene, source, on)) => {
                    self.edit(cx, |e| e.set_visible_in(&scene, &source, on));
                }
                Some(HotkeyTarget::Mute(name, on)) => {
                    self.edit(cx, |e| e.set_muted(&name, on));
                }
                _ => {}
            },
        }
        cx.notify();
    }

    /// Those that act while they are held. Push to talk starts silent.
    pub fn find_held(&mut self, cx: &mut Context<Self>) {
        let held = |(key, keys): (&String, &String)| match self.editor.hotkey_target(key)? {
            HotkeyTarget::Hold(name, mutes) => Some((keys.clone(), name, mutes, None)),
            _ => None,
        };
        self.held = self.editor.collection.hotkeys.iter().filter_map(held).collect();
        if !self.held.is_empty() && self.keyboard.is_none() {
            self.keyboard = Held::new();
        }
        self.check_held(cx);
    }
    pub fn check_held(&mut self, cx: &mut Context<Self>) {
        let (Some(keyboard), true) = (&self.keyboard, self.engine.is_some()) else { return };
        let mut mute = Vec::new();
        for (keys, name, mutes, was) in &mut self.held {
            let now = keyboard.down(keys);
            if now != *was {
                *was = now;
                mute.extend(now.map(|down| (name.clone(), down == *mutes)));
            }
        }
        if !mute.is_empty() {
            self.edit(cx, |e| {
                mute.iter().for_each(|(name, on)| {
                    e.set_muted(name, *on);
                })
            });
        }
    }
}

pub fn canvas_of(s: &Broadcast, tall: u32) -> Size {
    size_of(s.canvas).map_or_else(|| canvas_for(tall), |(w, h)| Size::new(w.into(), h.into()))
}
