//! Dynamic Delay in the editor's bar: the engine's plugin does it.
use super::*;
use studio_engine::{DelayNote, DelayState, DelayView};

impl Desk {
    pub fn has_delay(&self) -> bool {
        self.engine.as_ref().is_some_and(Engine::has_delay)
    }
    pub(super) fn delay_on(&self) -> bool {
        self.delay.as_ref().is_some_and(|d| d.state != DelayState::Off)
    }

    pub(super) fn toggle_delay(&mut self, cx: &mut Context<Self>) {
        let on = !self.delay_on();
        let signed_in = self.studio.overlay_base().is_some();
        let Some(engine) = &mut self.engine else { return };
        // Like the plugin in OBS, it needs an account.
        let now = if on && engine.has_delay() && !signed_in { Err("delay_signin") } else { engine.set_delay(on) };
        match now {
            Ok(now) => self.take_delay(now, cx),
            Err(e) => {
                self.say_error(e);
                cx.notify();
            }
        }
    }

    /// Every second.
    pub(super) fn check_delay(&mut self, cx: &mut Context<Self>) {
        if let Some(now) = self.engine.as_mut().and_then(Engine::delay) {
            self.take_delay(now, cx);
        }
    }
    fn take_delay(&mut self, now: DelayView, cx: &mut Context<Self>) {
        let was = (self.delay_on(), self.delay.as_ref().and_then(|d| d.note.clone()));
        let (note, back_to) = (now.note.clone(), now.back_to.clone());
        self.delay = Some(now);
        // Only when it is another one, or it would hide what else there is to say.
        if note != was.1 {
            let n = |n: u32| n.to_string();
            let text = match &note {
                None => "".into(),
                Some(DelayNote::Stopped(why)) => self.t(why),
                Some(DelayNote::Trimmed(fit, asked)) => self.t_with("studio.delayTrimmed", &[("n", &n(*fit)), ("asked", &n(*asked))]),
                Some(DelayNote::Lighter(how, why)) => self.t_with("studio.delayHealth", &[("detail", how), ("cause", &self.t(&format!("studio.delayCause{why}")))]),
            };
            self.say(text, matches!(note, Some(DelayNote::Stopped(_))));
        }
        if let Some(id) = back_to.filter(|id| self.editor.on_air().id != *id) {
            let name = self.editor.collection.scenes.iter().find(|s| s.id == id).map(|s| s.name.clone());
            self.edit(cx, |e| match &mut e.program {
                Some(on_air) => *on_air = id,
                None => name.iter().for_each(|n| _ = e.select_scene(n)),
            });
        }
        if was.0 != self.delay_on() {
            self.point();
            cx.notify();
        }
    }

    /// Its words, and whether it is on.
    pub(super) fn delay_words(&self) -> Option<(SharedString, bool)> {
        let d = self.delay.as_ref().filter(|_| self.has_delay())?;
        Some(match d.state {
            DelayState::Off => (self.t("studio.delayOff"), false),
            DelayState::Filling(left) => (self.t_with("studio.delayFilling", &[("n", &left.to_string())]), true),
            DelayState::On => (self.t_with("studio.delayOn", &[("n", &d.behind.to_string())]), true),
        })
    }
}
