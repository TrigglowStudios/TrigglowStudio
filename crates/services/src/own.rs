//! The engine inside the app, in OBS's place: whatever works with OBS (clips, highlights, automations, texts) works the
//! same with it. The editor takes the [`Seat`], and from then on it is asked instead of OBS.
use crate::obs::{Installed, Notice, ObsError, ObsLink, Status};
use std::path::PathBuf;
use studio_core::desktop_action::DesktopAction;
use studio_core::obs_events::ObsEvent;
use studio_core::studio::scenes::Overlay;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::oneshot;

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Do(DesktopAction),
    /// The scenes, and the one on air.
    Scenes,
    /// A text source in the scene on air, for something to write into.
    NewText {
        name: String,
        text: String,
    },
    /// One of ours in that scene.
    Overlay(String, Overlay),
    StartReplay,
    /// Answered once the file is there.
    SaveReplay,
    /// A tiny frame of what goes out.
    Picture,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Ok,
    Scenes(Vec<String>, String),
    Overlay(Installed),
    File(PathBuf),
    /// RGBA or BGRA: it is only compared with the one before.
    Picture(Vec<u8>),
}
/// Dropping it says that the engine is gone.
pub type Answer = oneshot::Sender<Result<Done, &'static str>>;

/// Whoever has it answers for the engine; OBS is left alone while it lives.
pub struct Seat {
    pub(crate) link: ObsLink,
    pub(crate) jobs: UnboundedReceiver<(Job, Answer)>,
}

impl Seat {
    /// Something asked and not answered yet.
    pub fn asked(&mut self) -> Option<(Job, Answer)> {
        self.jobs.try_recv().ok()
    }
    /// How the engine is; saying the same again costs nothing.
    pub fn report(&self, now: Status) {
        self.link.set_status(now);
    }
    pub fn happened(&self, metric: &'static str, scene: Option<String>, input: Option<String>) {
        self.link.notice(Notice::Event(ObsEvent { metric, scene, input }));
    }
    /// The loudest source right now, in dB, for the highlights.
    pub fn loud(&self, db: f32) {
        if self.link.wants_meters() {
            self.link.notice(Notice::Audio(10f64.powf(f64::from(db.max(-100.)) / 20.)));
        }
    }
}
impl Drop for Seat {
    fn drop(&mut self) {
        self.link.leave_seat();
    }
}

impl ObsLink {
    /// None: OBS is the one to ask.
    pub(crate) async fn ask(&self, job: Job) -> Option<Result<Done, ObsError>> {
        let to = self.seated()?;
        let (answer, answered) = oneshot::channel();
        if to.send((job, answer)).is_err() {
            return Some(Err(ObsError::NotConnected));
        }
        Some(match tokio::time::timeout(std::time::Duration::from_secs(15), answered).await {
            Ok(Ok(done)) => done.map_err(ObsError::Failed),
            Ok(Err(_)) => Err(ObsError::NotConnected),
            Err(_) => Err(ObsError::Timeout),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obs::Target;
    use studio_core::obs_detect::LinkState;

    #[tokio::test]
    async fn whoever_has_the_seat_answers_for_the_engine() {
        let (obs, mut notices) = ObsLink::start(|| Target { host: "127.0.0.1".into(), port: 9, password: None }, true);
        assert_eq!(obs.save_replay().await, Err(ObsError::NotConnected));
        let mut seat = obs.seat();
        seat.report(Status { link: LinkState::Connected, recording: true, replay_active: Some(true), ..Status::default() });
        assert!(obs.status().borrow().live());

        let asked = tokio::spawn({
            let obs = obs.clone();
            async move { obs.replay_for_clip().await }
        });
        let (job, answer) = loop {
            if let Some(asked) = seat.asked() {
                break asked;
            }
            tokio::task::yield_now().await;
        };
        assert_eq!(job, Job::SaveReplay);
        answer.send(Ok(Done::File("replay.mkv".into()))).unwrap();
        assert_eq!(asked.await.unwrap(), Ok("replay.mkv".into()));

        seat.loud(-20.); // nobody listens
        obs.want_meters(true);
        seat.loud(-20.);
        assert_eq!(notices.recv().await, Some(Notice::Audio(0.1)));
        seat.happened("obs_scene_changed", Some("Game".into()), None);
        assert!(matches!(notices.recv().await, Some(Notice::Event(e)) if e.scene.as_deref() == Some("Game")));

        drop(seat);
        assert_eq!(obs.status().borrow().link, LinkState::Disconnected);
        assert_eq!(obs.save_replay().await, Err(ObsError::NotConnected));
    }
}
