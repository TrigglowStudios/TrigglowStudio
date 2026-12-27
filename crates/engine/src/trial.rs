//! Short tries that nobody sees: how much the connection holds, and whether the processor keeps up.
use crate::Engine;
use crate::ffi::*;
use crate::output::{Out, Output, audio_encoder, service, video_encoder};
use serde_json::json;

/// How a try goes so far.
#[derive(Clone, Copy, Debug, Default)]
pub struct Trial {
    /// It began: for a server, it answered.
    pub up: bool,
    pub bytes: u64,
    pub dropped: bool,
    /// Pictures the processor couldn't get to, since the engine started.
    pub skipped: u32,
}

impl Engine {
    /// Sends that many kbps of a tiny picture: what it costs is the connection's alone.
    pub fn try_line(&mut self, server: &str, key: &str, kbps: u32) -> Result<(), String> {
        self.begin_trial("rtmp_output", kbps, Some((server, key)))
    }
    /// Encodes with the processor, as the settings say, for nobody.
    pub fn try_processor(&mut self, kbps: u32) -> Result<(), String> {
        self.begin_trial("null_output", kbps, None)
    }

    fn begin_trial(&mut self, kind: &str, kbps: u32, to: Option<(&str, &str)>) -> Result<(), String> {
        self.outputs.trial = None;
        let video = video_encoder("obs_x264", &json!({ "rate_control": "CBR", "keyint_sec": 2, "preset": "veryfast", "bitrate": kbps }))?;
        let audio = vec![audio_encoder(0, 64).ok_or("no ffmpeg_aac")?];
        let mut listener = self.listener(Out::Stream);
        listener.to = std::sync::mpsc::channel().0; // nothing of this is the stream's
        let mut out = Output::new(kind, &json!({}), listener, Vec::new())?;
        out.set_audio(&audio);
        out.uses = audio;
        unsafe { obs_output_set_video_encoder(out.handle.get(), video.get()) };
        if let Some((server, key)) = to {
            let service = service(server, key)?;
            unsafe {
                obs_encoder_set_scaled_size(video.get(), 128, 128);
                obs_output_set_service(out.handle.get(), service.get());
                obs_output_set_reconnect_settings(out.handle.get(), 0, 0);
            }
            out.uses.push(service);
        }
        out.uses.push(video);
        out.start()?;
        self.outputs.trial = Some(out);
        Ok(())
    }

    /// None: it is over, or it couldn't be.
    pub fn trial(&self) -> Option<Trial> {
        let out = self.outputs.trial.as_ref().filter(|o| !o.over())?;
        let o = out.handle.get();
        unsafe {
            Some(Trial {
                up: obs_output_active(o),
                bytes: obs_output_get_total_bytes(o),
                dropped: obs_output_get_frames_dropped(o) > 0,
                skipped: video_output_get_skipped_frames(obs_get_video()),
            })
        }
    }
    /// True once it has ended: it takes a moment.
    pub fn end_trial(&mut self) -> bool {
        let Some(out) = &self.outputs.trial else { return true };
        unsafe {
            if obs_output_active(out.handle.get()) {
                obs_output_force_stop(out.handle.get());
                return false;
            }
        }
        self.outputs.trial = None;
        true
    }
}
