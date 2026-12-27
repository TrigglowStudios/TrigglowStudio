//! Live highlight detector: decides "something just happened" from the stream itself. Two signals, each compared with
//! its own recent normal (so a loud game or a busy scene doesn't fire forever):
//! - audio: loudest OBS input in dB (screams, laughter, explosions);
//! - video: how much the picture changed since the last sample (fast action, flashes, cuts).
//!
//! Once a second the scores above normal are weighted and added; crossing the sensitivity's threshold fires.

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sensitivity {
    Low,
    Medium,
    High,
}

impl Sensitivity {
    /// Roughly: audio alone at +4σ (a shout over a quiet stream) or both signals at ~+2.5σ.
    fn threshold(self) -> f64 {
        match self {
            Sensitivity::Low => 6.0,
            Sensitivity::Medium => 4.5,
            Sensitivity::High => 3.5,
        }
    }
}

const TICK_MS: u64 = 1000;
/// Learn what "normal" looks like before the first possible highlight.
const WARMUP_TICKS: u32 = 90;
const COOLDOWN_MS: u64 = 60_000;
/// Baseline time constant ≈ 50 s.
const ALPHA: f64 = 0.02;
const VIDEO_WEIGHT: f64 = 0.7;
/// One signal alone is capped: video tops out at 4.2 (high sensitivity only), audio at 6.
const Z_MAX: f64 = 6.0;
/// Smallest deviation that counts (dB, fraction of pixels), so silence and still scenes don't blow the score up.
const AUDIO_FLOOR: f64 = 3.0;
const VIDEO_FLOOR: f64 = 0.02;
const SILENCE_DB: f64 = -100.0;

struct Baseline {
    mean: Option<f64>,
    variance: f64,
    floor: f64,
}

impl Baseline {
    fn new(floor: f64) -> Baseline {
        Baseline { mean: None, variance: 0.0, floor }
    }

    /// How far x is from normal; then folds x in, clipped so a long loud stretch can't drag the normal up in one go.
    fn push(&mut self, x: f64) -> f64 {
        let mean = *self.mean.get_or_insert(x);
        let sd = self.variance.sqrt().max(self.floor);
        let d = x.min(mean + 3.0 * sd) - mean;
        self.mean = Some(mean + ALPHA * d);
        self.variance = (1.0 - ALPHA) * (self.variance + ALPHA * d * d);
        (x - mean) / sd
    }
}

/// Times are milliseconds of any steady clock.
pub struct HighlightDetector {
    pub sensitivity: Sensitivity,
    audio: Baseline,
    video: Baseline,
    loudest: f64,
    motion: Vec<f64>,
    tick_at: Option<u64>,
    ticks: u32,
    fired_at: Option<u64>,
}

impl HighlightDetector {
    pub fn new(sensitivity: Sensitivity) -> HighlightDetector {
        HighlightDetector {
            sensitivity,
            audio: Baseline::new(AUDIO_FLOOR),
            video: Baseline::new(VIDEO_FLOOR),
            loudest: SILENCE_DB,
            motion: Vec::new(),
            tick_at: None,
            ticks: 0,
            fired_at: None,
        }
    }

    /// Meter level (0–1) of the loudest input, as often as OBS reports it. Some(score): a highlight.
    pub fn push_audio(&mut self, level: f64, now: u64) -> Option<f64> {
        self.loudest = self.loudest.max(20.0 * level.max(1e-5).log10());
        self.tick(now)
    }

    /// Fraction of pixels that changed since the previous sample (0–1). Some(score): a highlight.
    pub fn push_video(&mut self, motion: f64, now: u64) -> Option<f64> {
        self.motion.push(motion);
        self.tick(now)
    }

    /// Forgets what it learned (stream restarted, OBS reconnected…), but not when it last fired.
    pub fn reset(&mut self) {
        *self = HighlightDetector { fired_at: self.fired_at, ..HighlightDetector::new(self.sensitivity) };
    }

    fn tick(&mut self, now: u64) -> Option<f64> {
        if now.saturating_sub(*self.tick_at.get_or_insert(now)) < TICK_MS {
            return None;
        }
        self.tick_at = Some(now);
        let audio = self.audio.push(std::mem::replace(&mut self.loudest, SILENCE_DB));
        let samples = std::mem::take(&mut self.motion);
        let video = if samples.is_empty() { 0.0 } else { self.video.push(samples.iter().sum::<f64>() / samples.len() as f64) };
        self.ticks += 1;
        if self.ticks < WARMUP_TICKS || self.fired_at.is_some_and(|t| now.saturating_sub(t) < COOLDOWN_MS) {
            return None;
        }
        let score = audio.clamp(0.0, Z_MAX) + video.clamp(0.0, Z_MAX) * VIDEO_WEIGHT;
        (score >= self.sensitivity.threshold()).then(|| {
            self.fired_at = Some(now);
            score
        })
    }
}

/// A pixel "changed" when its three channels moved this much together (24 each, out of 255).
const MOTION_STEP: u32 = 24 * 3;

/// Fraction of pixels that changed clearly between two RGBA/BGRA frames of the same size.
pub fn frame_motion(a: &[u8], b: &[u8]) -> f64 {
    let pixels = a.len().min(b.len()) / 4;
    let changed = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(p, q)| (0..3).map(|i| u32::from(p[i].abs_diff(q[i]))).sum::<u32>() > MOTION_STEP).count();
    if pixels == 0 { 0.0 } else { changed as f64 / pixels as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A steady stream (mic with a little wobble, calm picture), 10 audio and 2 video samples a second.
    fn run(d: &mut HighlightDetector, from: u64, seconds: u64, audio: f64, motion: f64) -> (u64, usize) {
        let mut fired = 0;
        for s in 0..seconds {
            for i in 0..10 {
                fired += usize::from(d.push_audio(audio * (1.0 + 0.15 * ((s + i) as f64).sin()), from + s * 1000 + i * 100).is_some());
            }
            for i in 0..2 {
                fired += usize::from(d.push_video(motion, from + s * 1000 + i * 500).is_some());
            }
        }
        (from + seconds * 1000, fired)
    }

    #[test]
    fn stays_quiet_on_a_steady_stream_even_a_loud_one() {
        assert_eq!(run(&mut HighlightDetector::new(Sensitivity::Medium), 1000, 300, 0.5, 0.3).1, 0);
    }

    #[test]
    fn fires_on_a_shout_once_and_not_while_learning() {
        let mut d = HighlightDetector::new(Sensitivity::Medium);
        let (t, _) = run(&mut d, 1000, 10, 0.03, 0.05);
        assert_eq!(run(&mut d, t, 1, 0.9, 0.05).1, 0); // loud, but still learning
        let (t, _) = run(&mut d, t + 1000, 120, 0.03, 0.05);
        let (t, fired) = run(&mut d, t, 3, 0.9, 0.05);
        assert_eq!(fired, 1);
        assert_eq!(run(&mut d, t, 5, 0.9, 0.05).1, 0); // still shouting: cooldown
    }

    #[test]
    fn a_video_burst_alone_is_not_enough_at_low_sensitivity() {
        for (sensitivity, want) in [(Sensitivity::Low, 0), (Sensitivity::High, 1)] {
            let mut d = HighlightDetector::new(sensitivity);
            let (t, _) = run(&mut d, 1000, 130, 0.03, 0.05);
            assert_eq!(run(&mut d, t, 3, 0.03, 0.6).1, want);
        }
    }

    #[test]
    fn motion_counts_changed_pixels() {
        let a = [10u8; 16];
        let mut b = a;
        b[..8].fill(200);
        assert_eq!(frame_motion(&a, &a), 0.0);
        assert_eq!(frame_motion(&a, &b), 0.5);
    }
}
