//! What to stream with on this computer and connection, by the same measures as OBS's own wizard.
use super::scenes::Size;
use super::settings::{OUTPUTS, size_of};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub output: &'static str,
    pub fps: f64,
}

/// The kbps to hope for: what each platform takes well.
pub fn aim(platform: &str) -> u32 {
    if platform == "youtube" { 9000 } else { 6000 }
}

/// What a connection that was asked for `aim` can hold. It has to have room left.
pub fn holds(aim: u32, measured: u32, dropped: bool) -> u32 {
    if dropped || measured < aim * 75 / 100 { measured * 70 / 100 } else { aim }
}

/// Twitch takes that stream without showing it to anyone (dev.twitch.tv/docs/video-broadcast).
pub fn unseen(key: &str) -> String {
    format!("{key}{}bandwidthtest=true", if key.contains('?') { '&' } else { '?' })
}

fn weight(area: f64, fps: f64) -> f64 {
    area.powf(0.85) * fps.powf(1.1).sqrt()
}
/// Below this it looks bad.
fn least(area: f64, fps: f64) -> f64 {
    5800. * weight(area, fps) / weight(1920. * 1080., 60.)
}
/// Above this it looks the same.
fn most(area: f64, fps: f64) -> f64 {
    3000. * weight(area, fps) / weight(1280. * 720., 30.)
}
fn area(output: &str) -> f64 {
    size_of(output).map_or(0., |(w, h)| f64::from(w) * f64::from(h))
}

/// Those worth it with that bitrate, the best first. There is always one. `cores`: the processor's, when it is the one
/// that encodes.
pub fn pictures(canvas: Size, kbps: u32, cores: Option<usize>) -> Vec<Picture> {
    // Above this many pixels a second there is no point in trying.
    let limit = match cores {
        None | Some(9..) => 1920. * 1200. * 60.,
        Some(5..) => 1920. * 1080. * 60.,
        Some(4) => 1920. * 1080. * 30.,
        _ => 960. * 540. * 30.,
    };
    let fits = |o: &&str| size_of(o).is_some_and(|(w, h)| f64::from(w) <= canvas.width && f64::from(h) <= canvas.height);
    let all = OUTPUTS.into_iter().filter(fits).flat_map(|output| [60., 30.].map(|fps| Picture { output, fps }));
    let mut good: Vec<_> = all.filter(|p| least(area(p.output), p.fps) <= f64::from(kbps) && area(p.output) * p.fps <= limit).collect();
    // Smooth is better than big, unless it gets too small.
    good.sort_by_key(|p| p.fps < 60. || area(p.output) <= 960. * 540.);
    let last = Picture { output: OUTPUTS[OUTPUTS.len() - 1], fps: 30. };
    if !good.contains(&last) {
        good.push(last);
    }
    good
}

/// No more than that picture needs.
pub fn bitrate(p: Picture, kbps: u32) -> u32 {
    kbps.min((most(area(p.output), p.fps) / 50.) as u32 * 50)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_the_connection_and_the_computer() {
        let canvas = Size::new(2560., 1440.);
        let best = |kbps, cores| {
            let p = pictures(canvas, kbps, cores)[0];
            (p.output, p.fps, bitrate(p, kbps))
        };
        assert_eq!(best(6000, None), ("1920x1080", 60., 6000));
        assert_eq!(best(6000, Some(4)), ("1280x720", 60., 4350));
        assert_eq!(best(4500, None), ("1600x900", 60., 4500));
        assert_eq!(best(500, None), ("960x540", 30., 500));
        assert_eq!(pictures(Size::new(640., 360.), 6000, None).len(), 1);
        assert_eq!((holds(6000, 5900, false), holds(6000, 5900, true), holds(6000, 2000, false)), (6000, 4130, 1400));
    }
}
