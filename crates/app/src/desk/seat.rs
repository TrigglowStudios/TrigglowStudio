//! The editor as the engine of everything else: what the clips, the automations, the texts and the highlights ask of it,
//! and what they hear from it.
use super::*;
use std::collections::BTreeMap;
use studio_core::desktop_action::DesktopAction;
use studio_core::obs_detect::LinkState;
use studio_services::obs::{Installed, Status};
use studio_services::own::{Answer, Done, Job, Seat};

pub struct Mine {
    seat: Seat,
    /// How many seconds to keep for the clips; None: they are off.
    replay: Option<u32>,
    /// What the replay that runs was started with.
    replaying: Option<u32>,
    /// It couldn't, with these settings: it isn't tried again and again.
    pub replay_failed: bool,
    /// Who waits for the file of a replay.
    saving: Vec<Answer>,
    /// The scene on air and what was muted, as last told.
    told: Option<(String, BTreeMap<String, bool>)>,
}

impl Mine {
    pub fn new(seat: Seat) -> Mine {
        Mine { seat, replay: None, replaying: None, replay_failed: false, saving: Vec::new(), told: None }
    }
    /// Other scenes took the place of those: nothing happened to them.
    pub fn forget(&mut self) {
        self.told = None;
    }
}

impl Desk {
    /// The last seconds that the clips need, if they are on.
    pub fn keep_replay(&mut self, seconds: Option<u32>) {
        let seconds = seconds.map(|s| s.clamp(5, 600));
        if self.seat.replay != seconds {
            (self.seat.replay, self.seat.replay_failed) = (seconds, false);
        }
    }

    /// Answers what was asked. Every second, also: what runs is what should.
    pub(super) fn serve(&mut self, second: bool, cx: &mut Context<Self>) {
        while let Some((job, answer)) = self.seat.seat.asked() {
            if job == Job::SaveReplay {
                if self.engine.as_ref().is_some_and(Engine::save_replay) {
                    self.seat.saving.push(answer);
                } else {
                    let _ = answer.send(Err("replay_inactive"));
                }
                continue;
            }
            let done = self.job(job, cx);
            let _ = answer.send(done);
        }
        if self.live || self.recording {
            self.seat.seat.loud(self.levels.values().copied().fold(f32::NEG_INFINITY, f32::max));
        }
        if second {
            self.keep_up();
        }
        let Some(engine) = &self.engine else { return };
        self.seat.seat.report(Status {
            link: LinkState::Connected,
            error: None,
            streaming: self.live,
            recording: self.recording,
            scene: Some(self.editor.on_air().name.clone()),
            replay_active: Some(engine.active(Out::Replay)),
            replay_seconds: self.seat.replay,
        });
    }

    /// The replay runs with the length and the settings of now, as soon as nothing that is going out would notice.
    fn keep_up(&mut self) {
        if self.trying() {
            return;
        }
        let busy = self.busy();
        let Some(engine) = &mut self.engine else { return };
        let s = &mut self.seat;
        if engine.active(Out::Replay) {
            if s.replay != s.replaying || (self.later && !busy) {
                engine.stop(Out::Replay);
            }
            return;
        }
        if self.later {
            self.later = !engine.catch_up();
        }
        if let Some(seconds) = s.replay.filter(|_| !s.replay_failed) {
            let started = engine.start_replay(seconds);
            s.replay_failed = started.is_err();
            s.replaying = s.replay;
            if let Err(e) = started {
                eprintln!("[replay] {e}");
            }
        }
    }

    fn job(&mut self, job: Job, cx: &mut Context<Self>) -> Result<Done, &'static str> {
        let found = |yes: bool| if yes { Ok(Done::Ok) } else { Err("missing") };
        match job {
            Job::Do(action) => self.act(action, cx),
            Job::Scenes => {
                let e = &self.editor;
                Ok(Done::Scenes(e.collection.scenes.iter().map(|s| s.name.clone()).collect(), e.on_air().name.clone()))
            }
            Job::NewText { name, text } => {
                let scene = self.editor.on_air().name.clone();
                found(self.edit(cx, |e| e.add_text(Some(&scene), &name, &text)))
            }
            Job::Overlay(scene, which) => match self.edit(cx, |e| e.add_overlay_to(&scene, which)) {
                None => Err("no_scene"),
                Some((true, _)) => Ok(Done::Overlay(Installed::Created)),
                Some((_, true)) => Ok(Done::Overlay(Installed::Added)),
                Some(_) => Ok(Done::Overlay(Installed::Unchanged)),
            },
            Job::StartReplay => {
                self.seat.replay_failed = false;
                self.seat.replay.get_or_insert(30);
                self.keep_up();
                if self.seat.replay_failed { Err("start_failed") } else { Ok(Done::Ok) }
            }
            Job::Picture => self.engine.as_ref().and_then(|e| e.picture(64)).map(|p| Done::Picture(p.bgra)).ok_or("no_picture"),
            Job::SaveReplay => Err("later"),
        }
    }

    fn act(&mut self, action: DesktopAction, cx: &mut Context<Self>) -> Result<Done, &'static str> {
        use DesktopAction::*;
        let found = match action {
            SwitchScene(scene) => {
                let id = self.editor.scene_named(&scene).map(|s| s.id.clone());
                if let Some(id) = id.clone() {
                    self.edit(cx, |e| match &mut e.program {
                        Some(on_air) => *on_air = id, // what is being edited stays
                        None => _ = e.select_scene(&scene),
                    });
                }
                id.is_some()
            }
            SetSourceVisible { scene, source, visible } => self.edit(cx, |e| e.set_visible_in(&scene, &source, visible)),
            Recording(on) => {
                self.record(on);
                true
            }
            Streaming(true) => {
                self.go_live(cx);
                true
            }
            Streaming(false) => {
                self.stop_stream();
                true
            }
            SetInputMuted { input, muted } => self.edit(cx, |e| e.set_muted(&input, muted)),
            SetFilterEnabled { source, filter, enabled } => {
                let there = self.editor.source(&source).is_some_and(|s| s.filters.iter().any(|f| f.name == filter));
                if there {
                    self.edit(cx, |e| e.enable_filter(&source, &filter, enabled));
                }
                there
            }
            SetText { source, text } => self.edit(cx, |e| e.set_text(&source, &text)),
            SetVolume { input, db } => {
                let there = self.editor.mixer().any(|s| s.name == input);
                if there {
                    self.edit(cx, |e| e.set_db(&input, db));
                }
                there
            }
            SaveReplay | ClipReplay => self.engine.as_ref().is_some_and(Engine::save_replay),
            TriggerHotkey(_) => return Err("unsupported"), // OBS's names mean nothing here
        };
        if found { Ok(Done::Ok) } else { Err("missing") }
    }

    /// For the automations.
    pub(super) fn tell_signal(&mut self, out: Out, what: &What) {
        let metric = match (out, what) {
            (Out::Stream, What::Started) => "obs_stream_started",
            (Out::Stream, What::Stopped(_)) => "obs_stream_stopped",
            (Out::Stream, What::Reconnecting) => "obs_stream_reconnecting",
            (Out::Record, What::Started) => "obs_recording_started",
            (Out::Record, What::Stopped(_)) => "obs_recording_stopped",
            (Out::Replay, What::Saved(path)) => {
                let path = Some(path.clone()).filter(|p| !p.is_empty()).or_else(|| self.engine.as_ref()?.last_replay());
                for answer in self.seat.saving.drain(..) {
                    let _ = answer.send(path.clone().map(|p| Done::File(p.into())).ok_or("no_file"));
                }
                "obs_replay_saved"
            }
            (Out::Replay, What::Stopped(how)) => {
                self.seat.saving.clear();
                self.seat.replay_failed |= how.is_err();
                return;
            }
            _ => return,
        };
        self.seat.seat.happened(metric, None, None);
    }
    /// Another scene on air, something muted or heard again.
    pub(super) fn tell_changes(&mut self) {
        let now = (self.editor.on_air().name.clone(), self.editor.mixer().map(|s| (s.name.clone(), s.muted)).collect::<BTreeMap<_, _>>());
        if let Some((scene, muted)) = &self.seat.told {
            let seat = &self.seat.seat;
            if *scene != now.0 {
                seat.happened("obs_scene_changed", Some(now.0.clone()), None);
            }
            for (name, on) in &now.1 {
                if muted.get(name).is_some_and(|was| was != on) {
                    seat.happened(if *on { "obs_input_muted" } else { "obs_input_unmuted" }, None, Some(name.clone()));
                }
            }
        }
        self.seat.told = Some(now);
    }
}
