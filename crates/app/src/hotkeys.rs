//! The shortcuts that work over any game: the clip's and the overlays'.
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui::Keystroke;
use std::collections::BTreeMap;
use studio_core::config::Prefs;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// The clip's name among the actions; the rest are the overlay controls'.
pub const CLIP: &str = "clip";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    InUse,
    Invalid,
}

pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    on: Vec<(HotKey, String)>,
    wanted: Vec<(String, String)>,
    pub problems: BTreeMap<String, Problem>,
}

impl Hotkeys {
    /// On the window's thread. The channel says which shortcut was pressed.
    pub fn new() -> (Hotkeys, UnboundedReceiver<u32>) {
        let (sent, pressed) = unbounded_channel();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                let _ = sent.send(e.id);
            }
        }));
        let manager = GlobalHotKeyManager::new().inspect_err(|e| eprintln!("[hotkeys] {e}")).ok();
        (Hotkeys { manager, on: Vec::new(), wanted: Vec::new(), problems: BTreeMap::new() }, pressed)
    }

    pub fn action(&self, id: u32) -> Option<&str> {
        self.on.iter().find(|(key, _)| key.id() == id).map(|(_, action)| action.as_str())
    }

    /// `editor`: its own. `paused`: while a new one is being pressed, or nobody has signed in, none is ours.
    pub fn apply(&mut self, prefs: &Prefs, editor: Vec<(String, String)>, paused: bool) {
        let mut wanted = Vec::new();
        if !paused {
            if prefs.clip_enabled {
                wanted.push((CLIP.to_owned(), prefs.clip_hotkey.clone()));
            }
            wanted.extend(prefs.control_hotkeys.iter().map(|(action, keys)| (action.to_string(), keys.clone())));
            wanted.extend(editor);
        }
        if wanted == self.wanted {
            return;
        }
        self.wanted = wanted;
        self.problems.clear();
        let Some(manager) = &self.manager else { return };
        for (key, _) in self.on.drain(..) {
            let _ = manager.unregister(key);
        }
        for (action, accelerator) in &self.wanted {
            let Ok(key) = accelerator.parse::<HotKey>() else {
                self.problems.insert(action.clone(), Problem::Invalid);
                continue;
            };
            match manager.register(key) {
                Ok(()) => self.on.push((key, action.clone())),
                Err(_) => drop(self.problems.insert(action.clone(), Problem::InUse)),
            }
        }
    }
}

/// "CommandOrControl+Alt+C", as the settings keep it. None until it is a real combination: a modifier and a key, or an
/// F key with Shift.
pub fn accelerator(k: &Keystroke) -> Option<String> {
    let keys = held(k)?;
    let (m, function) = (k.modifiers, k.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok()));
    (m.control || m.platform || m.alt || (m.shift && function)).then_some(keys)
}
/// One to hold: it isn't taken from the rest, so a key on its own will do.
pub fn held(k: &Keystroke) -> Option<String> {
    let named = [
        ("up", "Up"),
        ("down", "Down"),
        ("left", "Left"),
        ("right", "Right"),
        ("space", "Space"),
        ("enter", "Enter"),
        ("tab", "Tab"),
        ("home", "Home"),
        ("end", "End"),
        ("pageup", "PageUp"),
        ("pagedown", "PageDown"),
        ("insert", "Insert"),
        ("delete", "Delete"),
        ("-", "Minus"),
        ("=", "Equal"),
    ];
    let function = k.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
    let key = match named.iter().find(|(name, _)| *name == k.key) {
        Some((_, name)) => (*name).to_owned(),
        None if function || matches!(k.key.as_bytes(), [c] if c.is_ascii_alphanumeric()) => k.key.to_uppercase(),
        None => return None,
    };
    let m = k.modifiers;
    let mods = [(m.control || m.platform, "CommandOrControl"), (m.alt, "Alt"), (m.shift, "Shift")];
    Some(mods.iter().filter(|(on, _)| *on).map(|(_, name)| *name).chain([key.as_str()]).collect::<Vec<_>>().join("+"))
}

pub fn pretty(accelerator: &str) -> String {
    accelerator.replace("CommandOrControl", if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" }).replace('+', " + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pressed_combination_is_one_the_system_takes() {
        let press = |k: &'static str| accelerator(&Keystroke::parse(k).unwrap());
        for (pressed, kept) in [
            ("ctrl-alt-c", "CommandOrControl+Alt+C"),
            ("alt-1", "Alt+1"),
            ("shift-f9", "Shift+F9"),
            ("ctrl-pagedown", "CommandOrControl+PageDown"),
            ("ctrl-shift-space", "CommandOrControl+Shift+Space"),
        ] {
            assert_eq!(press(pressed).as_deref(), Some(kept));
            assert!(kept.parse::<HotKey>().is_ok(), "{kept}");
        }
        // Alone they would take a key away from every other program.
        assert_eq!([press("c"), press("shift-c"), press("f9"), press("ctrl-ñ")], [const { None }; 4]);
        assert_eq!(held(&Keystroke::parse("f9").unwrap()).as_deref(), Some("F9"));
        assert!("CommandOrControl+Minus".parse::<HotKey>().is_ok() && "CommandOrControl+Equal".parse::<HotKey>().is_ok());
        assert_eq!(pretty("CommandOrControl+Alt+C"), "Ctrl + Alt + C");
    }
}
