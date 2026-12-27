//! Streaming, recording and the replay buffer. One video encoder does for the three, unless the recording asks for
//! another quality.
use crate::Engine;
use crate::ffi::*;
use crate::properties;
use serde_json::{Value, json};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use studio_core::studio::props::Property;
use studio_core::studio::settings::Broadcast;

/// In order of preference: NVIDIA, AMD, Intel, and the processor.
pub const ENCODERS: [&str; 7] = ["obs_nvenc_h264_tex", "jim_nvenc", "h264_texture_amf", "amd_amf_h264", "obs_qsv11_v2", "obs_qsv11", "obs_x264"];
/// HEVC and AV1: offered, never chosen on their own. Not every platform takes them.
pub const MODERN_ENCODERS: [&str; 11] = [
    "obs_nvenc_hevc_tex",
    "jim_hevc_nvenc",
    "h265_texture_amf",
    "obs_qsv11_hevc",
    "obs_nvenc_av1_tex",
    "jim_av1_nvenc",
    "av1_texture_amf",
    "obs_qsv11_av1",
    "obs_x265",
    "ffmpeg_svt_av1",
    "ffmpeg_aom_av1",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    Stream,
    Record,
    Replay,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Started,
    /// With what went wrong, if anything.
    Stopped(Result<(), String>),
    Reconnecting,
    Reconnected,
    /// The file a recording or a replay is in.
    Saved(String),
    /// An mp4 copy of a recording, or why there isn't one.
    Copied(Result<String, String>),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal(pub Out, pub What);

/// What the engine's callbacks are given.
pub(crate) struct Listener {
    out: Out,
    pub to: Sender<Signal>,
    /// Of the recording: the file, and whether an mp4 copy is wanted.
    file: String,
    copy: bool,
    /// It said it stopped, a moment before the engine agrees.
    over: AtomicBool,
}

pub(crate) struct Output {
    /// Before what it uses: it goes first.
    pub handle: Owned,
    listener: Box<Listener>,
    /// Kept while it lives.
    pub uses: Vec<Owned>,
}

const SIGNALS: [(&str, OnSignal); 5] = [("start", on_start), ("stop", on_stop), ("reconnect", on_reconnect), ("reconnect_success", on_reconnected), ("saved", on_saved)];

/// Only a replay is saved.
fn signals_of(out: Out) -> impl Iterator<Item = (&'static str, OnSignal)> {
    SIGNALS.into_iter().filter(move |s| s.0 != "saved" || out == Out::Replay)
}

fn listener<'a>(p: P) -> &'a Listener {
    unsafe { &*(p as *const Listener) }
}
extern "C" fn on_start(p: P, _: *const CallData) {
    listener(p).say(What::Started);
}
extern "C" fn on_reconnect(p: P, _: *const CallData) {
    listener(p).say(What::Reconnecting);
}
extern "C" fn on_reconnected(p: P, _: *const CallData) {
    listener(p).say(What::Reconnected);
}
extern "C" fn on_stop(p: P, d: *const CallData) {
    let l = listener(p);
    let (mut code, mut error, mut output) = (0i64, null(), null_mut::<std::ffi::c_void>());
    unsafe {
        calldata_get_data(d, c"code".as_ptr(), (&raw mut code).cast(), 8);
        calldata_get_string(d, c"last_error".as_ptr(), &mut error);
        calldata_get_data(d, c"output".as_ptr(), (&raw mut output).cast(), size_of::<P>());
    }
    let mut why = text(error);
    if code != 0 && why.is_empty() && !output.is_null() {
        why = text(unsafe { obs_output_get_last_error(output) });
    }
    if code != 0 && why.is_empty() {
        let known = [(-1, "bad_path"), (-2, "connect_failed"), (-3, "invalid_stream"), (-5, "disconnected"), (-6, "unsupported"), (-7, "no_space"), (-8, "encode_error")];
        why = known.iter().find(|k| k.0 == code).map_or("error", |k| k.1).into();
    }
    l.over.store(true, Ordering::Relaxed);
    l.say(What::Stopped(if code == 0 { Ok(()) } else { Err(why) }));
    if l.out == Out::Record && code == 0 {
        l.say(What::Saved(l.file.clone()));
        if l.copy {
            copy_as_mp4(l.file.clone(), l.to.clone());
        }
    }
}
extern "C" fn on_saved(p: P, _: *const CallData) {
    listener(p).say(What::Saved(String::new()));
}

impl Listener {
    fn say(&self, what: What) {
        let _ = self.to.send(Signal(self.out, what));
    }
}

/// Nothing is encoded again: it takes seconds. The original stays.
fn copy_as_mp4(from: String, to: Sender<Signal>) {
    let Some(stem) = [".mkv", ".flv", ".ts"].iter().find_map(|e| from.strip_suffix(e)) else { return };
    let mp4 = format!("{stem}.mp4");
    if Path::new(&mp4).exists() {
        return;
    }
    std::thread::spawn(move || {
        let mut job = null_mut();
        let done = unsafe {
            let made = media_remux_job_create(&mut job, c(&from).as_ptr(), c(&mp4).as_ptr());
            let done = made && media_remux_job_process(job, None, null_mut());
            if made {
                media_remux_job_destroy(job);
            }
            done
        };
        if !done {
            let _ = std::fs::remove_file(&mp4);
        }
        let _ = to.send(Signal(Out::Record, What::Copied(if done { Ok(mp4) } else { Err(from) })));
    });
}

impl Output {
    pub fn new(id: &str, settings: &Value, listener: Listener, uses: Vec<Owned>) -> Result<Output, String> {
        let handle = unsafe { obs_output_create(c(id).as_ptr(), c(id).as_ptr(), data(settings).get(), null_mut()) };
        let handle = Owned::new(handle, obs_output_release).ok_or_else(|| format!("no {id}"))?;
        let listener = Box::new(listener);
        let signals = unsafe { obs_output_get_signal_handler(handle.get()) };
        for (name, f) in signals_of(listener.out) {
            unsafe { signal_handler_connect(signals, c(name).as_ptr(), f, (&raw const *listener).cast_mut().cast()) };
        }
        Ok(Output { handle, listener, uses })
    }
    /// It ended, or couldn't begin.
    pub fn over(&self) -> bool {
        self.listener.over.load(Ordering::Relaxed)
    }
    fn active(&self) -> bool {
        !self.over() && unsafe { obs_output_active(self.handle.get()) }
    }
    pub fn start(&self) -> Result<(), String> {
        if unsafe { obs_output_start(self.handle.get()) } {
            return Ok(());
        }
        let why = text(unsafe { obs_output_get_last_error(self.handle.get()) });
        Err(if why.is_empty() { "start_failed".into() } else { why })
    }
    pub fn set_audio(&self, encoders: &[Owned]) {
        encoders.iter().enumerate().for_each(|(i, e)| unsafe { obs_output_set_audio_encoder(self.handle.get(), e.get(), i) });
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            if self.active() {
                obs_output_force_stop(self.handle.get());
            }
            let signals = obs_output_get_signal_handler(self.handle.get());
            for (name, f) in signals_of(self.listener.out) {
                signal_handler_disconnect(signals, c(name).as_ptr(), f, (&raw const *self.listener).cast_mut().cast());
            }
        }
    }
}

#[derive(Default)]
pub struct Outputs {
    stream: Option<Output>,
    record: Option<Output>,
    replay: Option<Output>,
    /// See `trial.rs`.
    pub(crate) trial: Option<Output>,
    /// The one of the stream.
    video: Option<Owned>,
}

impl Outputs {
    fn active(&self, out: Out) -> bool {
        let o = match out {
            Out::Stream => &self.stream,
            Out::Record => &self.record,
            Out::Replay => &self.replay,
        };
        o.as_ref().is_some_and(Output::active)
    }
    pub fn any_active(&self) -> bool {
        [Out::Stream, Out::Record, Out::Replay].into_iter().any(|o| self.active(o)) || self.trial.is_some()
    }
    pub fn stream(&self) -> Option<P> {
        self.stream.as_ref().filter(|o| o.active()).map(|o| o.handle.get())
    }
    pub fn record(&self) -> Option<P> {
        self.record.as_ref().filter(|o| o.active()).map(|o| o.handle.get())
    }
    pub fn clear(&mut self) {
        *self = Outputs::default();
    }
    pub fn stop_all(&mut self) {
        // The file of a recording is only whole if it ends well.
        if let Some(o) = self.record.as_ref().filter(|o| o.active()) {
            unsafe { obs_output_stop(o.handle.get()) };
            for _ in 0..100 {
                if !o.active() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        self.clear();
    }
}

/// Constant bitrate and a keyframe every 2 s: what platforms ask for. Then what was changed in the encoder's window.
fn encoder_settings(id: &str, s: &Broadcast) -> Value {
    let mut out = json!({ "rate_control": "CBR", "keyint_sec": 2 });
    match id {
        "obs_x264" => out["preset"] = "veryfast".into(),
        id if id.starts_with("jim_") => out["preset2"] = "p5".into(),
        id if id.contains("nvenc") => out["preset"] = "p5".into(),
        _ => {}
    }
    for (k, v) in s.encoder_settings.get(id).into_iter().flatten() {
        out[k] = v.clone();
    }
    out["bitrate"] = s.bitrate.into();
    out
}

/// Constant quality, by OBS's own measure: a smaller picture needs a bit more to look the same.
fn quality_settings(id: &str, (w, h): (u32, u32), quality: &str) -> Value {
    let across = f64::from(w).hypot(f64::from(h)).min(2000.) / 2000.;
    let q = if quality == "high" { 23 } else { 16 } - ((1. - across) * 10.) as i32;
    match id {
        "obs_x264" => json!({ "rate_control": "CRF", "crf": q, "preset": "veryfast", "profile": "high" }),
        id if id.contains("qsv") => json!({ "rate_control": "ICQ", "icq_quality": q, "qpi": q, "qpp": q, "qpb": q }),
        id if id.contains("amf") => json!({ "rate_control": "CQP", "preset": "quality", "cqp": q }),
        _ => json!({ "rate_control": "CQP", "cqp": q }),
    }
}

pub(crate) fn audio_encoder(track: usize, kbps: u32) -> Option<Owned> {
    let e = unsafe { obs_audio_encoder_create(c"ffmpeg_aac".as_ptr(), c(&format!("audio {}", track + 1)).as_ptr(), data(&json!({ "bitrate": kbps })).get(), track, null_mut()) };
    let e = Owned::new(e, obs_encoder_release)?;
    unsafe { obs_encoder_set_audio(e.get(), obs_get_audio()) };
    Some(e)
}
pub(crate) fn video_encoder(id: &str, settings: &Value) -> Result<Owned, String> {
    let e = unsafe { obs_video_encoder_create(c(id).as_ptr(), c("video").as_ptr(), data(settings).get(), null_mut()) };
    let e = Owned::new(e, obs_encoder_release).ok_or_else(|| format!("no {id}"))?;
    unsafe { obs_encoder_set_video(e.get(), obs_get_video()) };
    Ok(e)
}
pub(crate) fn service(server: &str, key: &str) -> Result<Owned, String> {
    let s = unsafe { obs_service_create(c"rtmp_custom".as_ptr(), c"service".as_ptr(), data(&json!({ "server": server, "key": key })).get(), null_mut()) };
    Owned::new(s, obs_service_release).ok_or_else(|| "no rtmp_custom".into())
}

impl Engine {
    pub fn active(&self, out: Out) -> bool {
        self.outputs.active(out)
    }

    /// The chosen one if this computer has it, or the best.
    pub fn encoder(&self) -> &'static str {
        let have = self.encoders();
        have.iter().find(|e| **e == self.settings.encoder).or(have.first()).copied().unwrap_or("obs_x264")
    }
    fn stream_encoder(&mut self) -> Result<P, String> {
        if self.outputs.video.is_none() {
            let id = self.encoder();
            self.outputs.video = Some(video_encoder(id, &encoder_settings(id, &self.settings))?);
        }
        Ok(self.outputs.video.as_ref().expect("just made").get())
    }
    pub(crate) fn listener(&self, out: Out) -> Listener {
        Listener { out, to: self.signal.clone(), file: String::new(), copy: false, over: AtomicBool::new(false) }
    }

    /// Whether it goes well is said by its signals; the error is of what can't even begin.
    pub fn start_stream(&mut self, server: &str, key: &str) -> Result<(), String> {
        if self.active(Out::Stream) {
            return Err("already_live".into());
        }
        self.delay_makes_room();
        self.outputs.stream = None;
        let video = self.stream_encoder()?;
        let s = &self.settings;
        let options = json!({
            "bind_ip": s.bind_ip,
            "dyn_bitrate": s.dynamic_bitrate,
            "new_socket_loop_enabled": s.network_optimizations,
            "low_latency_mode_enabled": s.low_latency,
        });
        let service = service(server, key)?;
        let audio = vec![audio_encoder(0, s.audio_bitrate).ok_or("no ffmpeg_aac")?];
        let kind = if server.starts_with("srt://") { "ffmpeg_mpegts_muxer" } else { "rtmp_output" };
        let mut out = Output::new(kind, &options, self.listener(Out::Stream), Vec::new())?;
        out.set_audio(&audio);
        unsafe {
            let o = out.handle.get();
            obs_output_set_service(o, service.get());
            obs_output_set_video_encoder(o, video);
            obs_output_set_delay(o, if s.delay { s.delay_sec } else { 0 }, s.delay_preserve.into());
            obs_output_set_reconnect_settings(o, if s.reconnect { s.reconnect_retries as i32 } else { 0 }, s.reconnect_delay as i32);
        }
        out.uses = audio;
        out.uses.push(service);
        out.start()?;
        self.outputs.stream = Some(out);
        Ok(())
    }

    /// Its tracks, and its video encoder: the one of the stream unless it asks for another quality.
    fn recorded(&mut self, kind: &str, options: &Value, listener: Listener) -> Result<Output, String> {
        let s = &self.settings;
        let mut uses: Vec<Owned> = (0..6).filter(|t| s.record_tracks & (1 << t) != 0).filter_map(|t| audio_encoder(t, 192)).collect();
        let quality = s.record_quality;
        let own = if quality == "stream" || quality == "lossless" {
            None
        } else {
            let id = self.encoder();
            Some(video_encoder(id, &quality_settings(id, self.output_size(), quality))?)
        };
        let video = match &own {
            Some(e) => e.get(),
            None => self.stream_encoder()?,
        };
        let mut out = Output::new(kind, options, listener, Vec::new())?;
        out.set_audio(&uses);
        unsafe { obs_output_set_video_encoder(out.handle.get(), video) };
        uses.extend(own);
        out.uses = uses;
        Ok(out)
    }

    pub fn start_recording(&mut self) -> Result<(), String> {
        if self.active(Out::Record) {
            return Ok(());
        }
        self.delay_makes_room();
        self.outputs.record = None;
        let s = self.settings.clone();
        std::fs::create_dir_all(&s.record_folder).map_err(|e| e.to_string())?;
        let lossless = s.record_quality == "lossless";
        let ending = if lossless { "avi" } else { s.record_format };
        const NAME: &str = "%CCYY-%MM-%DD %hh-%mm-%ss";
        let name = unsafe { os_generate_formatted_filename(c(ending).as_ptr(), true, c(NAME).as_ptr()) };
        let file = Path::new(&s.record_folder).join(text(name)).to_string_lossy().replace('\\', "/");
        unsafe { bfree(name.cast()) };
        let split = s.split_mode != "off" && !lossless;
        let listener = Listener { file: file.clone(), copy: s.remux && !split, ..self.listener(Out::Record) };
        let out = if lossless {
            let options = json!({ "url": file, "format_name": "avi", "video_encoder": "utvideo", "audio_encoder": "pcm_s16le" });
            let out = Output::new("ffmpeg_output", &options, listener, Vec::new())?;
            unsafe {
                obs_output_set_mixers(out.handle.get(), s.record_tracks as usize);
                obs_output_set_media(out.handle.get(), obs_get_video(), obs_get_audio());
            }
            out
        } else {
            let mut options = json!({ "path": file });
            if split {
                options = json!({
                    "path": file, "directory": s.record_folder, "format": NAME, "extension": ending, "allow_spaces": true, "allow_overwrite": false, "split_file": true,
                    "max_time_sec": if s.split_mode == "time" { s.split_minutes * 60 } else { 0 },
                    "max_size_mb": if s.split_mode == "size" { s.split_mb } else { 0 },
                });
            }
            self.recorded("ffmpeg_muxer", &options, listener)?
        };
        out.start()?;
        self.outputs.record = Some(out);
        Ok(())
    }

    /// Keeps the last `seconds` in memory, to be saved when something happens.
    pub fn start_replay(&mut self, seconds: u32) -> Result<(), String> {
        if self.active(Out::Replay) {
            return Ok(());
        }
        self.delay_makes_room();
        self.outputs.replay = None;
        let s = self.settings.clone();
        std::fs::create_dir_all(&s.record_folder).map_err(|e| e.to_string())?;
        let ending = s.record_format;
        let options = json!({
            "directory": s.record_folder, "format": "Replay %CCYY-%MM-%DD %hh-%mm-%ss", "extension": ending, "allow_spaces": true, "max_time_sec": seconds, "max_size_mb": 0,
        });
        let out = self.recorded("replay_buffer", &options, self.listener(Out::Replay))?;
        out.start()?;
        self.outputs.replay = Some(out);
        Ok(())
    }
    /// Then comes [`What::Saved`], and [`Engine::last_replay`] says where.
    pub fn save_replay(&self) -> bool {
        self.replay_call(c"save", |_| ()).is_some()
    }
    pub fn last_replay(&self) -> Option<String> {
        let path = |d: *const CallData| {
            let mut path = null();
            unsafe { calldata_get_string(d, c"path".as_ptr(), &mut path) };
            text(path)
        };
        self.replay_call(c"get_last_replay", path).filter(|p| !p.is_empty())
    }
    fn replay_call<T>(&self, name: &std::ffi::CStr, read: impl Fn(*const CallData) -> T) -> Option<T> {
        let o = self.outputs.replay.as_ref().filter(|o| o.active())?;
        let mut d = CallData { stack: null_mut(), size: 0, capacity: 0, fixed: false };
        unsafe {
            proc_handler_call(obs_output_get_proc_handler(o.handle.get()), name.as_ptr(), &mut d);
            let out = read(&d);
            bfree(d.stack.cast());
            Some(out)
        }
    }

    /// It ends when its signal says so: what was on its way still goes out.
    pub fn stop(&mut self, out: Out) {
        let o = match out {
            Out::Stream => &self.outputs.stream,
            Out::Record => &self.outputs.record,
            Out::Replay => &self.outputs.replay,
        };
        if let Some(o) = o {
            unsafe { obs_output_stop(o.handle.get()) };
        }
    }

    /// The encoder's own window, with what was changed in it. The bitrate isn't there: it is in the settings.
    pub fn encoder_properties(&self, id: &str, changed: &serde_json::Map<String, Value>) -> Vec<Property> {
        let id_c = c(id);
        let (props, settings) =
            unsafe { (Owned::new(obs_get_encoder_properties(id_c.as_ptr()), obs_properties_destroy), Owned::new(obs_encoder_defaults(id_c.as_ptr()), obs_data_release)) };
        let (Some(props), Some(settings)) = (props, settings) else { return Vec::new() };
        let mut own = encoder_settings(id, &self.settings);
        changed.iter().for_each(|(k, v)| own[k] = v.clone());
        unsafe {
            obs_data_apply(settings.get(), data(&own).get());
            obs_properties_apply_settings(props.get(), settings.get());
        }
        properties::read(&props, &settings).into_iter().filter(|p| p.name != "bitrate").collect()
    }
}
