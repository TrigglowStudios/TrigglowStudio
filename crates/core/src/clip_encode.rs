//! Getting an OBS replay ready to upload: untouched when every browser plays it and it fits the plan, else re-encoded.
//! Only decisions and ffmpeg arguments; running ffmpeg is the app's job.

/// Largest clip until the server says its real cap (per plan): the Free plan's, 60 s + 8 s grace at 60 Mbps.
pub const CLIP_MAX_BYTES_FALLBACK: u64 = 68 * 60_000_000 / 8;

#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    pub seconds: f64,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    /// The short side.
    pub height: Option<u32>,
}

/// The codec name after "Video: " or "Audio: " in one of ffmpeg's stream lines.
fn codec<'a>(line: &'a str, kind: &str) -> Option<&'a str> {
    let rest = &line[line.find(kind)? + kind.len()..];
    Some(&rest[..rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len())])
}

/// "2560x1440 [SAR…]" → 1440.
fn short_side(line: &str) -> Option<u32> {
    line.split(", ").find_map(|part| {
        let (w, h) = part.split(' ').next()?.split_once('x')?;
        let side = |s: &str| s.parse::<u32>().ok().filter(|n| (10..100_000).contains(n));
        Some(side(w)?.min(side(h)?))
    })
}

impl VideoInfo {
    /// Reads what ffmpeg prints about a file with `-i`. None when it isn't a video it can read.
    pub fn parse(stderr: &str) -> Option<VideoInfo> {
        let time = stderr.split_once("Duration:")?.1.split(',').next()?.trim();
        let mut seconds = 0.0;
        for part in time.split(':') {
            seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
        }
        let mut streams = stderr.lines().filter(|l| l.contains("Stream #"));
        let video = streams.clone().find(|l| l.contains("Video: "));
        Some(VideoInfo {
            seconds,
            video_codec: video.and_then(|l| codec(l, "Video: ")).map(str::to_owned),
            audio_codec: streams.find_map(|l| codec(l, "Audio: ")).map(str::to_owned),
            height: video.and_then(short_side),
        })
    }

    /// The file can go up as it is: every browser plays it (H.264 with AAC or silent), it fits the plan's byte cap and
    /// no smaller size was asked for.
    pub fn is_ready(&self, bytes: u64, max_bytes: u64, max_height: Option<u32>) -> bool {
        self.video_codec.as_deref() == Some("h264")
            && self.audio_codec.as_deref().is_none_or(|a| a == "aac")
            && bytes <= max_bytes
            && max_height.is_none_or(|max| self.height.is_some_and(|h| h <= max))
    }
}

/// H.264 encoders, best first: the graphics card's own leaves the processor to the game and OBS.
pub const ENCODERS: [&str; 4] = ["h264_nvenc", "h264_amf", "h264_qsv", "libx264"];

const AUDIO_BITRATE: u64 = 128_000;

/// Video bitrate from the clip's length, so the file always fits: a longer clip gets less, never a refusal.
/// Aims 8 % under the cap for audio, container and drift. 12 Mbps is clean 1080p60; 24 leaves room for 1440p60.
pub fn video_bitrate(seconds: f64, max_bytes: u64, max_height: Option<u32>) -> u64 {
    let ceiling = if max_height.is_some_and(|h| h <= 1080) { 12_000_000 } else { 24_000_000 };
    let fits = (max_bytes as f64 * 0.92 * 8.0 / seconds.max(1.0)) as u64;
    fits.saturating_sub(AUDIO_BITRATE).clamp(500_000, ceiling)
}

/// The whole ffmpeg command for one encoder. `threads`: only for libx264, so it doesn't take every core. The frame rate
/// is never touched, and `max_height` None keeps the size OBS recorded.
pub fn encode_args(encoder: &str, input: &str, output: &str, bitrate: u64, max_height: Option<u32>, threads: usize) -> Vec<String> {
    let mut args: Vec<String> = ["-y", "-hide_banner", "-i", input].map(String::from).into();
    let mut add = |more: &[&str]| args.extend(more.iter().map(|s| (*s).to_owned()));
    if let Some(h) = max_height {
        // By the short side, so vertical canvases shrink too; never enlarges.
        add(&["-vf", &format!("scale=w='if(gte(iw,ih),-2,min(iw,{h}))':h='if(gte(iw,ih),min(ih,{h}),-2)'")]);
    }
    let average = (bitrate * 4 / 5).to_string();
    if encoder == "libx264" {
        add(&["-threads", &threads.to_string()]);
    }
    add(&["-c:v", encoder]);
    match encoder {
        "h264_nvenc" => add(&["-preset", "p5", "-rc", "vbr", "-cq", "23", "-b:v", "0"]),
        "h264_amf" => add(&["-quality", "balanced", "-rc", "vbr_peak", "-b:v", &average]),
        "h264_qsv" => add(&["-preset", "medium", "-b:v", &average]),
        _ => add(&["-preset", "veryfast", "-crf", "23"]),
    }
    add(&["-maxrate", &bitrate.to_string(), "-bufsize", &(bitrate * 2).to_string()]);
    add(&["-pix_fmt", if encoder == "h264_qsv" { "nv12" } else { "yuv420p" }]);
    add(&["-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", output]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn banner(video: &str, audio: &str) -> String {
        format!("Input #0, matroska,webm, from 'replay.mkv':\n  Duration: 00:01:02.50, start: 0.000000, bitrate: 40000 kb/s\n  Stream #0:0: Video: {video}\n{audio}\n")
    }
    const AAC: &str = "  Stream #0:1: Audio: aac (LC), 48000 Hz, stereo, fltp (default)";

    #[test]
    fn reads_length_codecs_and_the_short_side() {
        let i = VideoInfo::parse(&banner("h264 (High), yuv420p(tv, bt709, progressive), 2560x1440 [SAR 1:1 DAR 16:9], 60 fps", AAC)).unwrap();
        assert_eq!(i, VideoInfo { seconds: 62.5, video_codec: Some("h264".into()), audio_codec: Some("aac".into()), height: Some(1440) });
        // Files from some recorders carry a codec tag in hexadecimal: it is not the size.
        let i = VideoInfo::parse(&banner("hevc (Main) (hev1 / 0x31766568), yuv420p, 1080x1920, 60 fps", "")).unwrap();
        assert_eq!((i.height, i.audio_codec), (Some(1080), None));
        assert_eq!(VideoInfo::parse("garbage"), None);
    }

    #[test]
    fn goes_up_untouched_only_when_web_ready_small_enough_and_not_downscaled() {
        let clip = |video: &str, audio: Option<&str>| VideoInfo { seconds: 60.0, video_codec: Some(video.into()), audio_codec: audio.map(Into::into), height: Some(1440) };
        assert!(clip("h264", Some("aac")).is_ready(100, 200, None));
        assert!(clip("h264", None).is_ready(100, 200, None));
        assert!(!clip("h264", Some("aac")).is_ready(300, 200, None));
        assert!(!clip("h264", Some("aac")).is_ready(100, 200, Some(1080)));
        assert!(!clip("hevc", Some("aac")).is_ready(100, 200, None));
        assert!(!clip("h264", Some("opus")).is_ready(100, 200, None));
    }

    #[test]
    fn the_bitrate_always_fits_the_cap() {
        assert_eq!(video_bitrate(30.0, CLIP_MAX_BYTES_FALLBACK, Some(1080)), 12_000_000);
        assert_eq!(video_bitrate(30.0, CLIP_MAX_BYTES_FALLBACK, None), 24_000_000);
        let long = video_bitrate(900.0, 500_000_000, None);
        assert!((long + AUDIO_BITRATE) as f64 * 900.0 / 8.0 <= 500_000_000.0 * 0.92);
        assert_eq!(video_bitrate(9000.0, 1_000_000, None), 500_000);
        let args = encode_args("libx264", "in.mkv", "out.mp4", 1000, Some(720), 2).join(" ");
        assert_eq!(
            args,
            "-y -hide_banner -i in.mkv -vf scale=w='if(gte(iw,ih),-2,min(iw,720))':h='if(gte(iw,ih),min(ih,720),-2)' -threads 2 -c:v libx264 -preset veryfast -crf 23 -maxrate 1000 -bufsize 2000 -pix_fmt yuv420p -c:a aac -b:a 128k -movflags +faststart out.mp4"
        );
    }
}
