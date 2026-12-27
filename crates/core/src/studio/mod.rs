//! The broadcast editor: what is saved and what it means, without the engine.
pub mod advice;
pub mod editor;
pub mod import;
pub mod import_files;
pub mod mouse;
pub mod props;
pub mod scenes;
pub mod settings;

use serde_json::{Map, Value};

/// A number inside its limits, or `default` when it isn't one.
pub(crate) fn num(v: &Value, default: f64, min: f64, max: f64) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).map_or(default, |n| n.clamp(min, max))
}

/// At most `max` characters, counted as the web does.
pub fn cut16(s: &str, max: usize) -> &str {
    let mut len = 0;
    let end = s.char_indices().find(|(_, c)| {
        len += c.len_utf16();
        len > max
    });
    end.map_or(s, |(i, _)| &s[..i])
}

pub(crate) fn object(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The entries of a list; none when it isn't one.
pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn is_id(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub fn is_hex(s: &str, prefix: &str, len: usize) -> bool {
    s.strip_prefix(prefix).is_some_and(|h| h.len() == len && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
