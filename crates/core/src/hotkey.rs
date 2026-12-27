//! Shortcuts written the way the app has always saved them ("Ctrl+Alt+C").
use serde_json::Value;

const MODIFIERS: [&str; 9] = ["CommandOrControl", "Command", "Control", "Ctrl", "Alt", "Option", "Shift", "Super", "Meta"];
const NAMED_KEYS: [&str; 16] = ["Up", "Down", "Left", "Right", "Space", "Tab", "Enter", "Home", "End", "PageUp", "PageDown", "Insert", "Delete", "Plus", "Minus", "Equal"];
const HOLD_ONLY: [&str; 4] = ["Mouse4", "Mouse5", "CapsLock", "Backquote"];

/// 1–24 for "F1"–"F24".
fn function_key(key: &str) -> Option<u8> {
    let n = key.strip_prefix('F')?;
    (!n.starts_with(['0', '+'])).then(|| n.parse().ok()).flatten().filter(|n| (1..=24).contains(n))
}

fn is_key(key: &str) -> bool {
    matches!(key.as_bytes(), [b'A'..=b'Z' | b'0'..=b'9']) || function_key(key).is_some() || NAMED_KEYS.contains(&key)
}

/// The modifiers and the key; None if a modifier is unknown or repeated.
fn split(acc: &str) -> Option<(Vec<&str>, &str)> {
    if crate::len16(acc) > 50 {
        return None;
    }
    let mut mods: Vec<&str> = acc.split('+').collect();
    let key = mods.pop()?;
    let ok = mods.iter().enumerate().all(|(i, m)| MODIFIERS.contains(m) && !mods[..i].contains(m));
    ok.then_some((mods, key))
}

/// A shortcut chosen in the UI: modifiers and exactly one real key, with at least one "strong" modifier (Shift alone
/// would swallow normal typing system-wide, except with a function key).
pub fn is_valid_accelerator(acc: &str) -> bool {
    split(acc).is_some_and(|(mods, key)| is_key(key) && !mods.is_empty() && (mods.iter().any(|m| *m != "Shift") || function_key(key).is_some()))
}

/// A key held down (push to talk / push to mute): it never blocks the key for other apps, so it may be a single key
/// (F13, CapsLock…) or a mouse side button, with or without modifiers.
pub fn is_valid_hold_key(acc: &str) -> bool {
    split(acc).is_some_and(|(_, key)| is_key(key) || HOLD_ONLY.contains(&key))
}

/// Overlay controls a global shortcut can trigger (the same actions as the dashboard bar and the Stream Deck).
/// The `music-` ones are the song requests, on the same endpoint.
pub const CONTROL_ACTIONS: [&str; 11] =
    ["skip", "toggle-mute", "toggle-pause", "clear", "repeat", "music-skip", "music-toggle-pause", "music-volume-up", "music-volume-down", "music-clear", "music-toggle-requests"];

/// Saved shortcuts, checked: known actions only, valid shortcuts only, and no two actions sharing one.
pub fn normalize_control_hotkeys(raw: &Value) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    for action in CONTROL_ACTIONS {
        let Some(acc) = raw.get(action).and_then(Value::as_str).filter(|a| is_valid_accelerator(a)) else { continue };
        if !out.iter().any(|(_, a)| a.eq_ignore_ascii_case(acc)) {
            out.push((action, acc.to_owned()));
        }
    }
    out
}

/// Windows virtual-key codes of a shortcut ("Ctrl+Shift+A", "F13", "Mouse4"); None if a part is unknown.
pub fn vk_codes(accelerator: &str) -> Option<Vec<u16>> {
    accelerator
        .split('+')
        .map(|part| {
            Some(match part {
                "CommandOrControl" | "Control" | "Ctrl" | "Command" => 0x11,
                "Shift" => 0x10,
                "Alt" | "Option" => 0x12,
                "Super" | "Meta" => 0x5b,
                "Up" => 0x26,
                "Down" => 0x28,
                "Left" => 0x25,
                "Right" => 0x27,
                "Space" => 0x20,
                "Tab" => 0x09,
                "Enter" => 0x0d,
                "Home" => 0x24,
                "End" => 0x23,
                "PageUp" => 0x21,
                "PageDown" => 0x22,
                "Insert" => 0x2d,
                "Delete" => 0x2e,
                "Plus" | "Equal" => 0xbb,
                "Minus" => 0xbd,
                "Mouse4" => 0x05,
                "Mouse5" => 0x06,
                "CapsLock" => 0x14,
                "Backquote" => 0xc0,
                _ => match (part.as_bytes(), function_key(part)) {
                    ([b @ (b'A'..=b'Z' | b'0'..=b'9')], _) => u16::from(*b),
                    (_, Some(n)) => 0x6f + u16::from(n),
                    _ => return None,
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_sensible_shortcuts() {
        for a in ["CommandOrControl+Alt+C", "Control+Shift+F9", "Alt+1", "CommandOrControl+Shift+Up", "Shift+F5"] {
            assert!(is_valid_accelerator(a), "{a}");
        }
    }

    #[test]
    fn rejects_bare_keys_shift_only_junk_and_duplicates() {
        let long = "A".repeat(60);
        for a in ["C", "Shift+C", "", "Ctrl+", "Ctrl+Alt", "Ctrl+Ctrl+C", "Ctrl+Foo+C", "Ctrl+CC", "Ctrl+F25", "Ctrl+F01", &long] {
            assert!(!is_valid_accelerator(a), "{a}");
        }
    }

    #[test]
    fn hold_keys_may_be_single_keys_or_mouse_buttons() {
        for a in ["F13", "CapsLock", "Mouse4", "Ctrl+Mouse5", "A"] {
            assert!(is_valid_hold_key(a), "{a}");
        }
        for a in ["", "Mouse1", "Foo+A", "Ctrl+Ctrl+A"] {
            assert!(!is_valid_hold_key(a), "{a}");
        }
        assert_eq!(vk_codes("Ctrl+Shift+A"), Some(vec![0x11, 0x10, 0x41]));
        assert_eq!(vk_codes("F13"), Some(vec![0x7c]));
        assert_eq!(vk_codes("Mouse4"), Some(vec![0x05]));
        assert_eq!(vk_codes("Ctrl+Nope"), None);
    }

    #[test]
    fn control_hotkeys_drop_junk_unknown_actions_and_duplicates() {
        let out =
            normalize_control_hotkeys(&json!({ "skip": "Ctrl+Alt+S", "toggle-mute": "Ctrl+Alt+S", "clear": "C", "nope": "Ctrl+Alt+X", "repeat": "Ctrl+Alt+R", "toggle-pause": 5 }));
        assert_eq!(out, [("skip", "Ctrl+Alt+S".into()), ("repeat", "Ctrl+Alt+R".into())]);
        assert!(normalize_control_hotkeys(&Value::Null).is_empty());
    }

    #[test]
    fn song_request_actions_are_kept_and_never_share_a_combination() {
        let out = normalize_control_hotkeys(&json!({ "skip": "Ctrl+Alt+N", "music-skip": "Ctrl+Alt+N", "music-toggle-pause": "Ctrl+Alt+P", "music-volume-up": "Ctrl+Alt+Up" }));
        assert_eq!(out, [("skip", "Ctrl+Alt+N".into()), ("music-toggle-pause", "Ctrl+Alt+P".into()), ("music-volume-up", "Ctrl+Alt+Up".into())]);
    }
}
