//! What Trigglow Studio does, without any window: rules and parsers, ported from the Electron app with their tests.
#![cfg_attr(test, recursion_limit = "256")]
pub mod clip_encode;
pub mod config;
pub mod cs2;
pub mod desktop_action;
pub mod game_highlights;
pub mod highlight;
pub mod hotkey;
pub mod ini;
pub mod locale;
pub mod lol;
pub mod money;
pub mod nav;
pub mod notify;
pub mod now_playing;
pub mod obs_detect;
pub mod obs_docks;
pub mod obs_events;
pub mod obs_fix;
pub mod obs_stream;
pub mod overlay_layout;
pub mod pack_open;
pub mod private_voice;
pub mod studio;
pub mod text_sources;
pub mod texts;
pub mod trust;
pub mod update;

/// Length as the server and the web count it (UTF-16 units).
pub(crate) fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `prefix` followed by exactly `len` characters of A-Z a-z 0-9 _ -.
pub(crate) fn is_token(s: &str, prefix: &str, len: usize) -> bool {
    s.strip_prefix(prefix).is_some_and(|t| t.len() == len && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

/// `bytes` random bytes from the system, in hexadecimal.
pub fn random_hex(bytes: usize) -> String {
    let mut raw = vec![0; bytes];
    getrandom::fill(&mut raw).expect("the system's random numbers");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}
