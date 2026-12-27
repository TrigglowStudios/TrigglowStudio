//! "Clip that": a replay saved by the engine becomes a clip in the streamer's Trigglow library. It goes through a queue
//! on disk (`clip-queue/<id>.json` and its video), so a clip survives a lost connection or a closed app.
use crate::api::Api;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use studio_core::clip_encode::{ENCODERS, VideoInfo, encode_args, video_bitrate};
use studio_core::config::Visibility;
use tokio::fs;
use tokio::process::Command;
use tokio::sync::watch;

/// Why there is no clip; `code` names its message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    ObsNotConnected,
    /// The replay buffer was off: it runs now, try again in a few seconds.
    ReplayStarted,
    ReplayUnavailable,
    SaveFailed,
    TooLarge,
    Unsupported,
    TooLong,
    ClipsUnavailable,
    ClipsDisabled,
    RateLimited,
    NotSignedIn,
    UploadFailed,
    Busy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Saving,
    Compressing,
    Uploading,
    /// Kept on this PC until the stream ends.
    Deferred,
    Done,
    /// `queued`: it goes up by itself later.
    Failed {
        why: Failure,
        detail: String,
        queued: bool,
    },
    /// Waited too long, or failed too many times.
    Dropped,
}

/// What the app shows; `seq` tells a new clip from the same one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub title: String,
    pub seq: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The largest file the plan takes.
    pub max_bytes: u64,
    /// None: OBS's own size.
    pub max_height: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Wanted {
    /// {game} is filled by the server.
    pub title: String,
    pub visibility: Visibility,
    /// Say it in chat, with this text (empty: the server's own).
    pub announce: Option<String>,
    /// Upload once the stream is over.
    pub defer: bool,
    /// The account it is made on: it never goes up to another one.
    pub account: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Queued {
    id: String,
    ext: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seconds: Option<f64>,
    #[serde(default)]
    announce: bool,
    /// Missing in older queues: private, or what the server decides when it is announced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    visibility: Option<Visibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    announce_text: Option<String>,
    #[serde(default)]
    deferred: bool,
    /// When the replay ended (ms), so the stream's highlights can place the clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    captured_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    /// Still OBS's own file: encoding waits until the stream is over.
    #[serde(default)]
    raw: bool,
    attempts: u32,
    at: u64,
}

const HOUR: u64 = 3_600_000;
const MAX_AGE: u64 = 24 * HOUR;
/// A deferred one waits for the end of a stream that can be long, plus days without opening OBS.
const DEFERRED_MAX_AGE: u64 = 7 * 24 * HOUR;
const MAX_ATTEMPTS: u32 = 20;

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mkv" => "video/x-matroska",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "flv" => "video/x-flv",
        "ts" => "video/mp2t",
        "webm" => "video/webm",
        _ => return None,
    })
}

struct Inner {
    api: Api,
    ffmpeg: PathBuf,
    queue: PathBuf,
    progress: watch::Sender<Progress>,
    /// One new clip at a time; the queue has its own turn, so a shortcut still works while old clips go up.
    making: tokio::sync::Mutex<()>,
    retrying: tokio::sync::Mutex<()>,
    /// Going up right now: nobody else sends them.
    uploading: Mutex<Vec<String>>,
    /// The encoder that worked on this PC.
    encoder: Mutex<Option<&'static str>>,
}

#[derive(Clone)]
pub struct Clips(Arc<Inner>);

enum Sent {
    Done(String),
    /// Whether trying again later may help.
    Failed(Failure, String, bool),
}

impl Clips {
    /// `data_dir`: the app's own folder. `ffmpeg`: the program that comes with the app.
    pub fn new(api: Api, data_dir: &Path, ffmpeg: PathBuf) -> Clips {
        Clips(Arc::new(Inner {
            api,
            ffmpeg,
            queue: data_dir.join("clip-queue"),
            progress: watch::Sender::default(),
            making: Default::default(),
            retrying: Default::default(),
            uploading: Default::default(),
            encoder: Default::default(),
        }))
    }

    pub fn progress(&self) -> watch::Receiver<Progress> {
        self.0.progress.subscribe()
    }

    /// Back to nothing, unless something else is going on by now.
    pub fn settle(&self, seq: u64) {
        self.0.progress.send_if_modified(|p| p.seq == seq && (*p = Progress { seq: seq + 1, ..Progress::default() }, true).1);
    }

    fn show(&self, phase: Phase, title: &str) {
        self.0.progress.send_modify(|p| *p = Progress { phase, title: title.to_owned(), seq: p.seq + 1 });
    }

    fn fail(&self, title: &str, why: Failure, detail: String, queued: bool) {
        self.show(Phase::Failed { why, detail, queued }, title);
    }

    /// Makes a clip of the replay that `save` leaves on disk. That file is never touched.
    pub async fn make(&self, save: impl Future<Output = Result<PathBuf, Failure>>, wanted: Wanted, limits: Limits) {
        let Ok(_turn) = self.0.making.try_lock() else { return self.fail("", Failure::Busy, String::new(), false) };
        self.show(Phase::Saving, "");
        let file = match save.await {
            Ok(file) => file,
            Err(why) => return self.fail("", why, String::new(), false),
        };
        let captured_at = unix_ms();
        let title: String = wanted.title.chars().take(100).collect();
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if mime(&ext).is_none() {
            return self.fail(&title, Failure::Unsupported, String::new(), false);
        }
        if fs::metadata(&file).await.map_or(0, |m| m.len()) == 0 {
            return self.fail(&title, Failure::SaveFailed, String::new(), false);
        }
        let announce = wanted.announce.is_some();
        let mut q = Queued {
            id: captured_at.to_string(),
            ext,
            title: title.clone(),
            seconds: None,
            announce,
            // A link in chat has to open.
            visibility: Some(if announce && wanted.visibility == Visibility::Private { Visibility::Unlisted } else { wanted.visibility }),
            announce_text: wanted.announce.filter(|t| !t.is_empty()),
            deferred: wanted.defer && !announce,
            captured_at: Some(captured_at),
            account: wanted.account,
            raw: true,
            attempts: 0,
            at: captured_at,
        };
        // On disk before anything else: whatever happens next, it goes up later.
        let parked = async {
            fs::create_dir_all(&self.0.queue).await?;
            fs::copy(&file, self.video(&q)).await?;
            self.save(&q).await
        };
        self.0.uploading.lock().unwrap().push(q.id.clone());
        let parked = parked.await;
        if let Err(e) = parked {
            self.fail(&title, Failure::SaveFailed, e.to_string(), false);
        } else if q.deferred {
            self.show(Phase::Deferred, &title);
        } else {
            self.send(&mut q, limits).await;
        }
        self.0.uploading.lock().unwrap().retain(|id| *id != q.id);
    }

    /// Tries the waiting clips again, oldest first, and stops at the first one that has to keep waiting. `stream_over`:
    /// the ones kept for after the stream go too.
    pub async fn retry(&self, stream_over: bool, limits: Limits, account: Option<&str>) {
        let Ok(_turn) = self.0.retrying.try_lock() else { return };
        for mut q in self.waiting().await {
            let too_old = unix_ms().saturating_sub(q.at) > if q.deferred { DEFERRED_MAX_AGE } else { MAX_AGE };
            if too_old || q.attempts >= MAX_ATTEMPTS {
                self.forget(&q).await;
                self.show(Phase::Dropped, &q.title);
                continue;
            }
            if (q.deferred && !stream_over) || q.account.as_deref().is_some_and(|a| Some(a) != account) {
                continue;
            }
            {
                let mut uploading = self.0.uploading.lock().unwrap();
                if uploading.contains(&q.id) {
                    continue;
                }
                uploading.push(q.id.clone());
            }
            let go_on = self.send(&mut q, limits).await;
            self.0.uploading.lock().unwrap().retain(|id| *id != q.id);
            if !go_on {
                return;
            }
        }
    }

    /// How many clips wait for the end of the stream.
    pub async fn deferred(&self) -> usize {
        self.waiting().await.iter().filter(|q| q.deferred).count()
    }

    /// Prepares and uploads one from the queue. False: it stays there for later.
    async fn send(&self, q: &mut Queued, limits: Limits) -> bool {
        if q.raw {
            self.show(Phase::Compressing, &q.title);
            let encoded = self.encode(q, limits).await;
            let bytes = fs::metadata(self.video(q)).await.map_or(0, |m| m.len());
            if bytes > limits.max_bytes {
                self.forget(q).await;
                let mb = |b: u64| b.div_ceil(1 << 20);
                let note = encoded.err().map(|e| format!(" · {e}")).unwrap_or_default();
                self.fail(&q.title, Failure::TooLarge, format!("{} MB > {} MB{note}", mb(bytes), mb(limits.max_bytes)), false);
                return true;
            }
        }
        self.show(Phase::Uploading, &q.title);
        match self.upload(q).await {
            Sent::Done(title) => {
                self.forget(q).await;
                self.show(Phase::Done, &title);
                true
            }
            Sent::Failed(why, detail, false) => {
                self.forget(q).await;
                self.fail(&q.title, why, detail, false);
                true
            }
            Sent::Failed(why, detail, true) => {
                // Being signed out isn't the clip's fault: it waits for a session.
                q.attempts += u32::from(why != Failure::NotSignedIn);
                let _ = self.save(q).await;
                self.fail(&q.title, why, detail, true);
                false
            }
        }
    }

    /// Leaves the queued video ready for the web. If encoding fails the original goes up while it fits: the server can
    /// convert it too.
    async fn encode(&self, q: &mut Queued, limits: Limits) -> Result<(), String> {
        let input = self.video(q);
        let bytes = fs::metadata(&input).await.map_err(|e| e.to_string())?.len();
        let (_, probe) = self.ffmpeg(&["-hide_banner".into(), "-i".into(), input.display().to_string()], Duration::from_secs(30)).await?;
        let info = VideoInfo::parse(&probe).ok_or("not a video")?;
        q.seconds = Some(info.seconds);
        if !info.is_ready(bytes, limits.max_bytes, limits.max_height) {
            let output = self.0.queue.join(format!("{}.tmp.mp4", q.id));
            let bitrate = video_bitrate(info.seconds, limits.max_bytes, limits.max_height);
            if let Err(e) = self.run_encoders(&input, &output, bitrate, limits.max_height).await {
                let _ = fs::remove_file(&output).await;
                eprintln!("[clip] not encoded: {e}");
                return Err("compression failed".into());
            }
            q.ext = "mp4".into();
            fs::rename(&output, self.video(q)).await.map_err(|e| e.to_string())?;
            if input != self.video(q) {
                let _ = fs::remove_file(&input).await;
            }
        }
        q.raw = false;
        self.save(q).await.map_err(|e| e.to_string())
    }

    async fn run_encoders(&self, input: &Path, output: &Path, bitrate: u64, max_height: Option<u32>) -> Result<(), String> {
        // x264 would take every core from the game and OBS.
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(2));
        let known = *self.0.encoder.lock().unwrap();
        let mut last = String::new();
        for encoder in known.into_iter().chain(ENCODERS.into_iter().filter(|e| Some(*e) != known)) {
            let args = encode_args(encoder, &input.display().to_string(), &output.display().to_string(), bitrate, max_height, threads);
            // Without that graphics card it fails right away, and the next one gets its turn.
            let (ok, said) = self.ffmpeg(&args, Duration::from_secs(600)).await?;
            if ok {
                *self.0.encoder.lock().unwrap() = Some(encoder);
                return Ok(());
            }
            last = format!("{encoder}: {}", said.lines().rev().take(3).collect::<Vec<_>>().join(" "));
        }
        Err(last)
    }

    /// Whether it went well, and what it said.
    async fn ffmpeg(&self, args: &[String], limit: Duration) -> Result<(bool, String), String> {
        let mut cmd = Command::new(&self.0.ffmpeg);
        cmd.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
        // It usually runs mid-stream: the game and OBS come first.
        #[cfg(windows)]
        cmd.creation_flags((windows::Win32::System::Threading::CREATE_NO_WINDOW | windows::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS).0);
        let out = tokio::time::timeout(limit, cmd.output()).await.map_err(|_| "ffmpeg: timeout")?.map_err(|e| format!("ffmpeg: {e}"))?;
        Ok((out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned()))
    }

    async fn upload(&self, q: &Queued) -> Sent {
        let failed = |why, detail: String, again| Sent::Failed(why, detail, again);
        if !self.0.api.signed_in() {
            return failed(Failure::NotSignedIn, String::new(), true);
        }
        let mut form = reqwest::multipart::Form::new().text("title", q.title.clone());
        let mut add = |name: &'static str, value: Option<String>| {
            if let Some(value) = value {
                form = std::mem::take(&mut form).text(name, value);
            }
        };
        add("durationSeconds", q.seconds.map(|s| s.round().to_string()));
        add("capturedAt", q.captured_at.map(iso_date));
        add("announce", q.announce.then(|| "1".to_owned()));
        add("announceText", q.announce_text.clone().filter(|_| q.announce));
        let visibility = q.visibility.or((!q.announce).then_some(Visibility::Private));
        add("visibility", visibility.map(|v| serde_json::json!(v).as_str().unwrap_or_default().to_owned()));
        let part = match reqwest::multipart::Part::file(self.video(q)).await {
            Ok(part) => part.file_name(format!("clip.{}", q.ext)).mime_str(mime(&q.ext).unwrap_or("application/octet-stream")),
            Err(e) => return failed(Failure::SaveFailed, e.to_string(), false),
        };
        let Ok(part) = part else { return failed(Failure::Unsupported, String::new(), false) };
        let send = self.0.api.request(reqwest::Method::POST, "/api/kick/clips/upload").multipart(form.part("file", part));
        let res = match send.timeout(Duration::from_secs(3600)).send().await {
            Ok(res) => res,
            Err(e) => return failed(Failure::UploadFailed, e.without_url().to_string(), true),
        };
        let status = res.status();
        let answer: serde_json::Value = res.json().await.unwrap_or_default();
        if status.is_success() {
            return Sent::Done(answer["clip"]["title"].as_str().unwrap_or(&q.title).to_owned());
        }
        let code = answer["error"].as_str().unwrap_or("");
        let detail = format!("HTTP {}{}{code}", status.as_u16(), if code.is_empty() { "" } else { " · " });
        match (status.as_u16(), code) {
            (401, _) => failed(Failure::NotSignedIn, String::new(), true),
            (_, "clips_disabled_by_streamer") => failed(Failure::ClipsDisabled, String::new(), false),
            (_, "clip_too_long_for_plan") => failed(Failure::TooLong, String::new(), false),
            (429, _) => failed(Failure::RateLimited, String::new(), true),
            (415, _) => failed(Failure::Unsupported, detail, false),
            (413, _) => failed(Failure::TooLarge, detail, false),
            // That server has clips turned off, or not set up.
            (404 | 503, _) => failed(Failure::ClipsUnavailable, detail, false),
            (status, _) => failed(Failure::UploadFailed, detail, status >= 500),
        }
    }

    // The queue on disk

    fn video(&self, q: &Queued) -> PathBuf {
        self.0.queue.join(format!("{}.{}", q.id, q.ext))
    }

    /// Written beside it and renamed over: never half a file.
    async fn save(&self, q: &Queued) -> std::io::Result<()> {
        let file = self.0.queue.join(format!("{}.json", q.id));
        let tmp = file.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec(q)?).await?;
        fs::rename(tmp, file).await
    }

    async fn forget(&self, q: &Queued) {
        let _ = fs::remove_file(self.video(q)).await;
        let _ = fs::remove_file(self.0.queue.join(format!("{}.json", q.id))).await;
    }

    async fn waiting(&self) -> Vec<Queued> {
        let mut out: Vec<Queued> = Vec::new();
        let Ok(mut dir) = fs::read_dir(&self.0.queue).await else { return out };
        while let Ok(Some(entry)) = dir.next_entry().await {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            // The id names files: it has to be the name of its own.
            let read = fs::read(&path).await.ok().and_then(|raw| serde_json::from_slice::<Queued>(&raw).ok());
            out.extend(read.filter(|q| path.file_stem().is_some_and(|s| s == q.id.as_str()) && mime(&q.ext).is_some()));
        }
        out.sort_by_key(|q| q.at);
        out
    }
}

/// Milliseconds since 1970 → "2026-12-26T21:57:30.123Z".
fn iso_date(ms: u64) -> String {
    let (days, rest) = (ms / 86_400_000, ms % 86_400_000);
    // http://howardhinnant.github.io/date_algorithms.html#civil_from_days
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60, rest % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, body::Bytes, extract::DefaultBodyLimit, http::StatusCode, routing::post};
    use serde_json::json;
    use std::sync::atomic::{AtomicU16, Ordering};

    #[test]
    fn writes_dates_like_the_web() {
        assert_eq!(iso_date(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_date(1_709_164_800_000), "2024-02-29T00:00:00.000Z");
        assert_eq!(iso_date(1_798_322_250_123), "2026-12-26T21:57:30.123Z");
    }

    struct Bench {
        clips: Clips,
        answer: Arc<AtomicU16>,
        bodies: tokio::sync::mpsc::UnboundedReceiver<Bytes>,
        dir: PathBuf,
        _token: watch::Sender<Option<String>>,
    }
    const LIMITS: Limits = Limits { max_bytes: 5_000_000, max_height: None };

    async fn bench(name: &str) -> Bench {
        let answer = Arc::new(AtomicU16::new(200));
        let (sent, bodies) = tokio::sync::mpsc::unbounded_channel();
        let status = answer.clone();
        let upload = async move |body: Bytes| {
            sent.send(body).unwrap();
            (StatusCode::from_u16(status.load(Ordering::Relaxed)).unwrap(), Json(json!({ "clip": { "id": "c", "title": "Named by the server" } })))
        };
        let app = Router::new().route("/api/kick/clips/upload", post(upload)).layer(DefaultBodyLimit::disable());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let (token, watch) = watch::channel(Some("s".to_owned()));
        let dir = std::env::temp_dir().join(format!("trigglow-clips-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Bench { clips: Clips::new(Api::new(&origin, watch), &dir, "ffmpeg".into()), answer, bodies, dir, _token: token }
    }
    fn wanted(defer: bool, announce: Option<&str>) -> Wanted {
        Wanted { title: "{game}".into(), visibility: Visibility::Private, announce: announce.map(Into::into), defer, account: Some("me".into()) }
    }
    impl Bench {
        fn phase(&self) -> Phase {
            self.clips.0.progress.borrow().phase.clone()
        }
        fn queue(&self) -> usize {
            std::fs::read_dir(self.dir.join("clip-queue")).unwrap().count()
        }
        /// A real two-second replay, if this computer has ffmpeg.
        async fn replay(&self, codec: &str) -> Option<PathBuf> {
            let file = self.dir.join("replay.mkv");
            let args = ["-y", "-f", "lavfi", "-i", "testsrc=size=640x360:rate=30:duration=2", "-pix_fmt", "yuv420p", "-c:v", codec];
            let made = Command::new("ffmpeg").args(args).arg(&file).output().await;
            made.is_ok_and(|o| o.status.success()).then_some(file)
        }
    }

    #[tokio::test]
    async fn a_clip_waits_for_the_connection_and_for_the_end_of_the_stream() {
        let mut b = bench("queue").await;
        let file = b.dir.join("replay.mkv");
        std::fs::write(&file, "not really a video").unwrap(); // can't be encoded: goes up as it is
        b.answer.store(502, Ordering::Relaxed);
        b.clips.make(async { Ok(file.clone()) }, wanted(false, Some("")), LIMITS).await;
        assert!(matches!(b.phase(), Phase::Failed { why: Failure::UploadFailed, queued: true, .. }), "{:?}", b.phase());
        let body = String::from_utf8_lossy(&b.bodies.recv().await.unwrap()).into_owned();
        for part in ["name=\"announce\"", "unlisted", "name=\"capturedAt\"", "filename=\"clip.mkv\"", "video/x-matroska", "not really a video"] {
            assert!(body.contains(part), "{part} in {body}");
        }
        assert_eq!(b.queue(), 2);

        b.answer.store(200, Ordering::Relaxed);
        b.clips.retry(false, LIMITS, Some("somebody else")).await;
        assert_eq!(b.queue(), 2); // not theirs
        b.clips.retry(false, LIMITS, Some("me")).await;
        assert_eq!((b.phase(), b.queue()), (Phase::Done, 0));

        b.clips.make(async { Ok(file.clone()) }, wanted(true, None), LIMITS).await;
        assert_eq!((b.phase(), b.clips.deferred().await), (Phase::Deferred, 1));
        b.clips.retry(false, LIMITS, Some("me")).await;
        assert_eq!(b.queue(), 2);
        b.clips.retry(true, LIMITS, Some("me")).await;
        assert_eq!((b.phase(), b.queue()), (Phase::Done, 0));
        assert!(file.exists()); // OBS's own file stays

        b.answer.store(413, Ordering::Relaxed);
        b.clips.make(async { Ok(file.clone()) }, wanted(false, None), LIMITS).await;
        assert!(matches!(b.phase(), Phase::Failed { why: Failure::TooLarge, queued: false, .. }));
        b.clips.make(async { Err(Failure::ReplayStarted) }, wanted(false, None), LIMITS).await;
        assert!(matches!(b.phase(), Phase::Failed { why: Failure::ReplayStarted, .. }));
        assert_eq!(b.queue(), 0);
        std::fs::remove_dir_all(&b.dir).unwrap();
    }

    #[tokio::test]
    async fn encodes_only_what_the_web_cannot_play() {
        let mut b = bench("encode").await;
        let Some(file) = b.replay("mpeg4").await else { return eprintln!("skipped: no ffmpeg here") };
        b.clips.make(async { Ok(file) }, wanted(false, None), Limits { max_height: Some(180), ..LIMITS }).await;
        assert_eq!(b.phase(), Phase::Done, "{:?}", b.clips.0.progress.borrow());
        let body = b.bodies.recv().await.unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("clip.mp4") && text.contains("avc1") && text.contains("name=\"durationSeconds\"\r\n\r\n2\r\n"));

        let file = b.replay("libx264").await.unwrap();
        let bytes = std::fs::read(&file).unwrap();
        b.clips.make(async { Ok(file) }, wanted(false, None), LIMITS).await;
        let body = b.bodies.recv().await.unwrap();
        assert!(body.windows(bytes.len()).any(|w| w == bytes)); // untouched
        std::fs::remove_dir_all(&b.dir).unwrap();
    }
}
