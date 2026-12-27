//! Reaching OBS: what is wrong, "fix it for me" and the manual address. The first setup and the settings share it.
use crate::field::{Field, FieldEvent};
use crate::shell::Shell;
use crate::ui::*;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::*;
use studio_core::obs_detect::{LinkState, ObsHint};
use studio_services::app::{State, View};

/// "Do it for me": it may have to ask before restarting OBS.
#[derive(Default)]
pub struct Fix {
    pub busy: bool,
    pub asking: bool,
    pub said: Option<&'static str>,
}
impl Fix {
    /// What it answered; whether it has to be asked first.
    pub fn done(&mut self, answer: &'static str) {
        self.busy = false;
        self.asking = answer == "needs_restart";
        self.said = (!self.asking).then_some(answer);
    }
    pub fn tone(&self) -> Tone {
        if matches!(self.said, Some("close_failed" | "no_obs_found" | "error" | "no_profile")) { Tone::Bad } else { Tone::Ok }
    }
}

pub struct ObsCard {
    pub fix: Fix,
    /// The manual address shows though it isn't in use yet.
    pub manual: bool,
    pub host: Entity<Field>,
    pub port: Entity<Field>,
    pub password: Entity<Field>,
}

impl ObsCard {
    pub fn new(state: &State, window: &mut Window, cx: &mut Context<Shell>) -> ObsCard {
        let to = &state.target;
        let host = cx.new(|cx| Field::new(&to.host, 255, window, cx));
        let port = cx.new(|cx| Field::new(&to.port.to_string(), 5, window, cx).digits());
        let password = cx.new(|cx| {
            let mut f = Field::new("", 255, window, cx).secret();
            f.placeholder = if to.has_password { "••••••••" } else { "" }.into();
            f
        });
        for field in [&host, &port, &password] {
            cx.subscribe(field, |s, _, e, cx| {
                // In the settings it saves itself; the first setup has its button.
                if *e == FieldEvent::Done && s.state.view == View::Panel {
                    s.save_manual_obs(cx);
                }
            })
            .detach();
        }
        ObsCard { fix: Fix::default(), manual: false, host, port, password }
    }
}

impl Shell {
    pub fn obs_connected(&self) -> bool {
        self.state.obs.link == LinkState::Connected
    }
    pub fn obs_hint(&self) -> Stateful<Div> {
        let (key, tone) = match self.state.hint {
            ObsHint::Connected => ("connected", Tone::Ok),
            ObsHint::Checking => ("checking", Tone::Plain),
            ObsHint::NotRunning => ("not_running", Tone::Warn),
            ObsHint::ServerDisabled => ("server_disabled", Tone::Warn),
            ObsHint::AuthFailed => ("auth_failed", Tone::Warn),
            ObsHint::Unreachable => ("unreachable", Tone::Warn),
        };
        callout(self.t(&format!("obs.hint.{key}")), tone)
    }

    pub fn save_manual_obs(&mut self, cx: &mut Context<Self>) {
        let o = &self.obs;
        let Some(port) = o.port.read(cx).text().parse::<u16>().ok().filter(|p| *p > 0) else { return };
        self.studio.use_manual_obs(o.host.read(cx).text(), port, o.password.read(cx).text());
        self.state = self.studio.state();
        let has = self.state.target.has_password;
        self.obs.password.update(cx, |f, cx| {
            f.placeholder = if has { "••••••••" } else { "" }.into();
            f.put("", cx);
        });
        cx.notify();
    }

    fn fix_obs(&mut self, restart: bool, cx: &mut Context<Self>) {
        self.obs.fix.busy = true;
        let studio = self.studio.clone();
        self.work(async move { studio.fix_obs(restart).await }, cx, |s, answer, _| s.obs.fix.done(answer));
        cx.notify();
    }

    /// The button that matches what is wrong, the question before touching an open OBS, and how it went.
    pub fn obs_fix(&self, retry: &str, cx: &mut Context<Self>) -> Div {
        let (state, fix) = (&self.state, &self.obs.fix);
        let kind = match state.hint {
            _ if state.target.manual || self.obs_connected() => None, // a manual setup is the streamer's own
            ObsHint::NotRunning if state.detect.as_ref().is_some_and(|d| d.websocket.enabled == Some(false)) => Some("fix.enableOpen"),
            ObsHint::NotRunning => Some("fix.open"),
            ObsHint::ServerDisabled => Some("fix.enable"),
            _ => None,
        };
        let asking = fix.asking && state.hint == ObsHint::ServerDisabled;
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(asking, |d| d.child(self.ask_restart("obs", fix.busy, cx, |s, cx| s.fix_obs(true, cx), |s| s.obs.fix.asking = false)))
            .when(!self.obs_connected(), |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .when_some(kind.filter(|_| !asking), |d, key| {
                            d.child(primary("fix", !fix.busy).child(self.t(key)).when(!fix.busy, |b| b.on_click(cx.listener(|s, _, _, cx| s.fix_obs(false, cx)))))
                        })
                        .child(button("retry", true).child(self.t(retry)).on_click(cx.listener(|s, _, _, _| s.studio.retry_obs()))),
                )
            })
            .when_some(fix.said.filter(|_| !self.obs_connected()), |d, said| d.child(status(self.t(&format!("fix.result.{said}")), fix.tone())))
    }

    /// OBS has to restart for it: never without asking.
    pub fn ask_restart(&self, id: &'static str, busy: bool, cx: &mut Context<Self>, yes: fn(&mut Shell, &mut Context<Shell>), no: fn(&mut Shell)) -> Stateful<Div> {
        div().id(id).child(
            callout(self.t("fix.confirm"), Tone::Warn).child(
                div()
                    .flex()
                    .gap(px(10.))
                    .mt(px(12.))
                    .child(primary("yes", !busy).child(self.t("fix.yes")).when(!busy, |b| b.on_click(cx.listener(move |s, _, _, cx| yes(s, cx)))))
                    .child(button("no", true).child(self.t("fix.no")).on_click(cx.listener(move |s, _, _, cx| {
                        no(s);
                        cx.notify();
                    }))),
            ),
        )
    }

    pub fn obs_manual(&self, cx: &mut Context<Self>) -> Div {
        let o = &self.obs;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .pt(px(14.))
            .border_t_1()
            .border_color(line())
            .child(div().flex().gap(px(12.)).child(named(self.t("settings.host"), &o.host, cx)).child(named(self.t("settings.port"), &o.port, cx)))
            .child(named(self.t("settings.password"), &o.password, cx))
    }
}
