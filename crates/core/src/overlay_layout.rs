//! Where each overlay goes when the app adds it to OBS: a size that fits its content and a position on a 1920×1080
//! canvas, chosen so overlays do not cover each other. Only the emote rain is full screen. The web's "Add to OBS" guide
//! suggests the same table. It is only applied when a source is created; the streamer can move anything afterwards.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
}

const fn at(width: i32, height: i32, x: i32, y: i32) -> Placement {
    Placement { width, height, x, y }
}

/// By the part of the URL after `/overlay/<id>` ("" for the alerts themselves).
fn layout(key: &str) -> Option<Placement> {
    Some(match key {
        "" => at(700, 440, 610, 320), // centred: alerts are always centred
        "/chat" => at(480, 420, 24, 636),
        "/quests" => at(480, 300, 24, 24),
        "/giveaway" => at(520, 460, 700, 24),
        "/loyalty" => at(420, 480, 1470, 24),
        "/music-requests" => at(440, 170, 1450, 880),
        "/activity" => at(500, 320, 1396, 520),
        "/goals" => at(640, 90, 640, 960),
        "/credits" => at(640, 720, 640, 180),
        "/emotes" => at(1920, 1080, 0, 0),
        _ => return None,
    })
}

/// Default sizes earlier versions gave an overlay before its layout changed.
fn previous_size(key: &str) -> Option<Placement> {
    match key {
        "/emotes" => Some(at(480, 960, 0, 0)),   // the emote rain used to be a strip on the right edge
        "/activity" => Some(at(420, 320, 0, 0)), // the activity overlay is 500 px wide now
        _ => None,
    }
}

fn layout_key(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/overlay/")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (id, key) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    (!id.is_empty() && !key[key.len().min(1)..].contains('/') && key != "/").then_some(key)
}

/// The placement for an overlay URL path (`/overlay/<id>/chat`), or None for an unknown overlay.
pub fn overlay_placement(path: &str) -> Option<Placement> {
    layout(layout_key(path)?)
}

/// Scales a 1920×1080 placement to the OBS canvas (other sizes or shapes keep the same relative layout).
pub fn scale_placement(p: Placement, (width, height): (u32, u32)) -> Placement {
    let x = |v: i32| (f64::from(v) * f64::from(width) / 1920.0).round() as i32;
    let y = |v: i32| (f64::from(v) * f64::from(height) / 1080.0).round() as i32;
    at(x(p.width).max(16), y(p.height).max(16), x(p.x), y(p.y))
}

/// Was this browser source created by an older version of the app: full canvas, or the old default size of its overlay?
/// Those get the recommended size the next time they are imported; one the streamer sized is left alone.
pub fn is_legacy_source(size: Option<(i32, i32)>, path: &str, canvas: (u32, u32)) -> bool {
    let (Some(size), Some(key)) = (size, layout_key(path)) else { return false };
    let Some(current) = layout(key) else { return false };
    let is = |p: Placement| size == (p.width, p.height);
    !is(scale_placement(current, canvas)) && (size == (1920, 1080) || previous_size(key).is_some_and(|p| is(scale_placement(p, canvas))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_overlay_has_a_place_and_only_the_emote_rain_is_full_screen() {
        for p in ["", "/chat", "/quests", "/giveaway", "/loyalty", "/music-requests", "/activity", "/goals", "/credits"] {
            let l = overlay_placement(&format!("/overlay/abc{p}")).expect(p);
            assert!(l.width < 1920 && l.height < 1080, "{p}");
            assert!(l.x >= 0 && l.y >= 0 && l.x + l.width <= 1920 && l.y + l.height <= 1080, "{p}");
        }
        assert_eq!(overlay_placement("/overlay/abc/emotes"), Some(at(1920, 1080, 0, 0)));
        // Alerts are always centred.
        let alerts = overlay_placement("/overlay/abc").unwrap();
        assert_eq!((alerts.x * 2 + alerts.width, alerts.y * 2 + alerts.height), (1920, 1080));
    }

    #[test]
    fn unknown_paths_have_no_place() {
        for p in ["/overlay/abc/nope", "/app/chat", "/overlay/", "/overlay/abc/chat/x"] {
            assert_eq!(overlay_placement(p), None, "{p}");
        }
        assert!(overlay_placement("/overlay/abc/chat/").is_some());
    }

    #[test]
    fn scales_to_another_canvas() {
        assert_eq!(scale_placement(at(480, 300, 24, 24), (3840, 2160)), at(960, 600, 48, 48));
    }

    #[test]
    fn only_an_old_default_size_counts_as_legacy() {
        let hd = (1920, 1080);
        for (size, overlay, canvas, want) in [
            (Some((1920, 1080)), "giveaway", hd, true),
            (Some((520, 460)), "giveaway", hd, false),
            (Some((600, 300)), "giveaway", hd, false),
            (None, "giveaway", hd, false),
            (Some((1920, 1080)), "nope", hd, false),
            // The emote rain is full canvas now: its old strip is upgraded, a full-canvas source is already right.
            (Some((480, 960)), "emotes", hd, true),
            (Some((640, 1280)), "emotes", (2560, 1440), true),
            (Some((1920, 1080)), "emotes", hd, false),
            (Some((480, 960)), "chat", hd, false),
            // The activity overlay grew to 500 px.
            (Some((420, 320)), "activity", hd, true),
            (Some((500, 320)), "activity", hd, false),
        ] {
            assert_eq!(is_legacy_source(size, &format!("/overlay/abc/{overlay}"), canvas), want, "{size:?} {overlay}");
        }
    }
}
