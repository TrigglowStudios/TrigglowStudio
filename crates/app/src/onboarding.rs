//! The first setup: the account, OBS and the overlays, one step at a time.
use crate::shell::Shell;
use crate::ui::*;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::*;
use std::collections::BTreeMap;
use std::time::Duration;
use studio_core::obs_detect::{LinkState, ObsHint};
use studio_services::app::SignIn;
use studio_services::obs::Installed;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Step {
    #[default]
    Welcome,
    Account,
    Engine,
    /// The scenes of OBS or Streamlabs, if there are.
    Import,
    Obs,
    Overlays,
    Done,
}
const STEPS: [Step; 7] = [Step::Welcome, Step::Account, Step::Engine, Step::Import, Step::Obs, Step::Overlays, Step::Done];

#[derive(Default)]
pub struct Onboarding {
    step: Step,
    signed_in: bool,
    how: bool,
    /// Overlays not to install, by id.
    skipped: Vec<&'static str>,
    /// How each one went: None while it is being installed.
    went: BTreeMap<&'static str, Option<Result<Installed, &'static str>>>,
    scenes: Vec<String>,
    scene: usize,
    asked_scenes: bool,
    installing: bool,
    installed: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Ok,
    Bad,
    Unknown,
    Wait,
}

impl Shell {
    /// What moves by itself as the state changes.
    pub fn onboarding_follow(&mut self, cx: &mut Context<Self>) {
        let (user, connected) = (self.state.user.is_some(), self.obs_connected());
        let o = &mut self.onboarding;
        // Signed in while on that step: on to the next one, once it has been seen.
        if user && !std::mem::replace(&mut o.signed_in, user) && o.step == Step::Account {
            cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_millis(900)).await;
                let _ = this.update(cx, |s, cx| {
                    if s.onboarding.step == Step::Account {
                        s.go(1, cx);
                    }
                });
            })
            .detach();
        }
        o.signed_in = user;
        if !connected {
            o.asked_scenes = false;
            o.scenes.clear();
        } else if o.step == Step::Overlays && !std::mem::replace(&mut o.asked_scenes, true) {
            let studio = self.studio.clone();
            self.work(async move { studio.obs_scenes().await }, cx, |s, scenes, _| {
                if let Ok((scenes, current)) = scenes {
                    s.onboarding.scene = scenes.iter().position(|n| *n == current).unwrap_or(0);
                    s.onboarding.scenes = scenes;
                }
            });
        }
    }

    /// Which engine is only asked where there are two; with ours, OBS has nothing to do here.
    fn steps(&self) -> Vec<Step> {
        let there = |s: &Step| match s {
            Step::Engine => self.state.offers_engine,
            Step::Import => self.own_engine() && self.desk.is_some() && self.settings.studio.bring.any(),
            Step::Obs | Step::Overlays => !self.own_engine(),
            _ => true,
        };
        STEPS.into_iter().filter(there).collect()
    }

    fn go(&mut self, by: isize, cx: &mut Context<Self>) {
        let steps = self.steps();
        let at = steps.iter().position(|s| *s == self.onboarding.step).unwrap_or(0) as isize + by;
        if at as usize >= steps.len() {
            self.onboarding = Onboarding::default();
            let studio = self.studio.clone();
            tokio::spawn(async move { studio.finish_onboarding().await });
        } else {
            self.onboarding.step = steps[at as usize];
            self.menu = None;
            self.onboarding_follow(cx);
        }
        cx.notify();
    }

    fn install_overlays(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.onboarding;
        let Some(scene) = o.scenes.get(o.scene).cloned() else { return };
        let mut wanted = self.studio.overlays();
        wanted.retain(|w| !o.skipped.contains(&w.id));
        o.installing = true;
        o.went = wanted.iter().map(|w| (w.id, None)).collect();
        let studio = self.studio.clone();
        // One after the other, each telling how it went.
        let (sent, mut went) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            for w in wanted {
                let done = studio.install_overlay(&scene, w.source, &w.url).await.map_err(|e| {
                    eprintln!("[overlay] {}: {e}", w.id);
                    match e.to_string().as_str() {
                        "no_browser_source" => "install.err.no_browser_source",
                        "name_taken" => "install.err.name_taken",
                        _ => "install.err.generic",
                    }
                });
                let _ = sent.send((w.id, done));
            }
        });
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while let Some((id, done)) = went.recv().await {
                let _ = this.update(cx, |s, cx| {
                    s.onboarding.went.insert(id, Some(done));
                    cx.notify();
                });
            }
            let _ = this.update(cx, |s, cx| {
                s.onboarding.installing = false;
                s.onboarding.installed = s.onboarding.went.values().filter(|w| matches!(w, Some(Ok(_)))).count();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn onboarding(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let o = &self.onboarding;
        let steps = self.steps();
        let at = steps.iter().position(|s| *s == o.step).unwrap_or(0);
        let bars = steps.iter().enumerate().map(|(n, _)| {
            let color = if n == at {
                rgb(ACCENT)
            } else if n < at {
                rgba(0xefe9e173)
            } else {
                line()
            };
            div().flex_1().h(px(4.)).rounded_full().bg(color)
        });
        let step = match o.step {
            Step::Welcome => self.step_welcome(),
            Step::Account => self.step_account(cx),
            Step::Engine => self.step_head("engine").child(self.engines(cx)),
            Step::Import => self.step_head("import").child(self.import_form(true, window, cx)).child(hint(self.t("onb.import.later")).mt(px(14.))),
            Step::Obs => self.step_obs(cx),
            Step::Overlays => self.step_overlays(cx),
            Step::Done => self.step_done(),
        };
        let needed = match o.step {
            Step::Account => self.state.user.is_some(),
            Step::Obs => self.obs_connected(),
            _ => true,
        };
        let next = self.t(match o.step {
            Step::Welcome => "onb.welcome.cta",
            Step::Done => "onb.done.cta",
            _ => "onb.next",
        });
        let ready = needed && !o.installing;
        // The steps and the buttons stay; what doesn't fit between them scrolls.
        let column = || div().w_full().max_w(px(600.)).mx_auto().px(px(24.));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                column()
                    .id("steps")
                    .flex_none()
                    .pt(px(28.))
                    .pb(px(18.))
                    .role(Role::ProgressIndicator)
                    .aria_label(self.t_with("onb.step", &[("n", &(at + 1).to_string()), ("total", &steps.len().to_string())]))
                    .flex()
                    .gap(px(6.))
                    .children(bars),
            )
            .child(div().id(("page", at)).flex_1().min_h_0().overflow_y_scroll().child(column().child(step.w_full().p(px(28.)).with_animation(
                ElementId::from(("step", at)),
                Animation::new(Duration::from_millis(250)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t),
            ))))
            .child(
                column()
                    .flex_none()
                    .pt(px(18.))
                    .pb(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(at > 0 && o.step != Step::Done, |d| d.child(button("back", true).child(self.t("onb.back")).on_click(cx.listener(|s, _, _, cx| s.go(-1, cx)))))
                    .child(div().flex_1())
                    .when(!needed, |d| d.child(link("skip").child(self.t("onb.skip")).on_click(cx.listener(|s, _, _, cx| s.go(1, cx)))))
                    .child(primary("next", ready).child(next).when(ready, |b| b.on_click(cx.listener(|s, _, _, cx| s.go(1, cx))))),
            )
    }

    fn step_head(&self, name: &str) -> Div {
        card()
            .child(div().mb(px(6.)).text_size(px(26.)).line_height(px(32.)).font_weight(FontWeight::BOLD).child(self.t(&format!("onb.{name}.title"))))
            .child(div().mb(px(18.)).text_size(px(15.)).line_height(px(22.)).child(self.t(&format!("onb.{name}.body"))))
    }

    fn step_welcome(&self) -> Div {
        let bullet = |key: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(15.))
                .py(px(6.))
                .pl(px(4.))
                .child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(ACCENT)))
                .child(div().flex_1().min_w_0().line_height(px(22.)).child(self.t(key)))
        };
        card()
            .items_center()
            .text_center()
            .child(logo(72., 16.).mb(px(14.)))
            .child(self.step_head("welcome").p_0().border_0().items_center())
            .child(div().w_full().max_w(px(420.)).text_left().child(bullet("onb.welcome.b1")).child(bullet("onb.welcome.b2")).child(bullet("onb.welcome.b3")))
    }

    fn step_account(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.state;
        let waiting = match &state.sign_in {
            SignIn::Waiting(url) => Some(url.is_some()),
            _ => None,
        };
        self.step_head("account").map(|d| match (&state.user, waiting) {
            (Some(user), _) => d.child(div().text_color(rgb(OK)).child(self.t_with("onb.account.done", &[("user", user)]))),
            (None, Some(opened)) => d.child(hint(self.t("signin.waiting"))).child(
                div()
                    .flex()
                    .gap(px(10.))
                    .mt(px(14.))
                    .when(opened, |d| d.child(button("again", true).child(self.t("signin.again")).on_click(cx.listener(|s, _, _, _| s.studio.reopen_sign_in()))))
                    .child(button("cancel", true).child(self.t("signin.cancel")).on_click(cx.listener(|s, _, _, _| s.studio.cancel_sign_in()))),
            ),
            (None, None) => d
                .when_some(self.signin_error(), |d, e| d.child(status(e, Tone::Bad).mb(px(14.))))
                .child(div().flex().child(primary("start", true).child(self.t("signin.cta")).on_click(cx.listener(|s, _, _, _| s.studio.sign_in())))),
        })
    }

    fn checks(&self, rows: impl IntoIterator<Item = (Mark, SharedString)>) -> Div {
        let mark = |n: usize, mark: Mark| {
            let round = div().flex().flex_none().items_center().justify_center().size(px(20.)).rounded_full();
            match mark {
                Mark::Ok => round.bg(rgb(OK)).child(icon("check", 12., rgb(INK))).into_any_element(),
                Mark::Bad => round.bg(rgba(0xf2645f2e)).child(icon("cross", 12., rgb(DANGER))).into_any_element(),
                Mark::Unknown => round.border_1().border_color(rgba(0xffffff33)).text_size(px(12.)).text_color(mute()).child("–").into_any_element(),
                Mark::Wait => spinner(("wait", n), 20.).into_any_element(),
            }
        };
        div().mb(px(14.)).children(rows.into_iter().enumerate().map(|(n, (m, text))| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(7.))
                .when(n > 0, |d| d.border_t_1().border_color(line()))
                .child(mark(n, m))
                .child(div().flex_1().min_w_0().line_height(px(22.)).child(text))
        }))
    }

    fn step_obs(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.state;
        let tri = |v: Option<bool>| match v {
            Some(true) => Mark::Ok,
            Some(false) => Mark::Bad,
            None => Mark::Unknown,
        };
        let d = s.detect.as_ref();
        let check = |key: &str| self.t(&format!("onb.obs.check.{key}"));
        let rows = [
            (d.map_or(Mark::Wait, |d| if d.installed { Mark::Ok } else { Mark::Unknown }), check("installed")),
            (d.map_or(Mark::Wait, |d| tri(d.running)), check("running")),
            (d.map_or(Mark::Wait, |d| tri(d.websocket.enabled)), check("server")),
            (
                match s.obs.link {
                    LinkState::Connected => Mark::Ok,
                    LinkState::Connecting => Mark::Wait,
                    _ => Mark::Bad,
                },
                check("connected"),
            ),
        ];
        let manual = self.obs.manual || s.target.manual;
        let how = |n: usize| div().py(px(2.)).child(format!("{n}. {}", self.t(&format!("onb.obs.how{n}"))));
        self.step_head("obs")
            .child(self.checks(rows))
            .child(self.obs_hint().mb(px(12.)))
            .child(self.obs_fix("onb.obs.retry", cx))
            .when(s.hint == ObsHint::ServerDisabled, |d| {
                d.child(div().flex().child(link("how").px_0().text_size(px(13.)).text_color(mute()).child(self.t("onb.obs.orManual")).on_click(cx.listener(|s, _, _, cx| {
                    s.onboarding.how = !s.onboarding.how;
                    cx.notify();
                }))))
                .when(self.onboarding.how, |d| d.child(div().text_size(px(14.)).line_height(px(20.)).child(how(1)).child(how(2)).child(how(3))))
            })
            .child(div().flex().child(link("manual").px_0().child(self.t(if manual { "onb.obs.hideManual" } else { "onb.obs.manual" })).on_click(cx.listener(
                move |s, _, _, cx| {
                    s.obs.manual = !manual;
                    cx.notify();
                },
            ))))
            .when(manual, |d| {
                d.child(self.obs_manual(cx)).child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .mt(px(14.))
                        .child(primary("save", true).child(self.t("settings.save")).on_click(cx.listener(|s, _, _, cx| s.save_manual_obs(cx))))
                        .when(s.target.manual, |d| {
                            d.child(link("auto").child(self.t("onb.obs.useAuto")).on_click(cx.listener(|s, _, _, cx| {
                                s.obs.manual = false;
                                s.studio.use_auto_obs();
                                cx.notify();
                            })))
                        }),
                )
            })
    }

    fn step_overlays(&self, cx: &mut Context<Self>) -> Div {
        let o = &self.onboarding;
        let list = self.studio.overlays();
        let need = if !self.obs_connected() {
            Some("onb.overlays.needObs")
        } else if list.is_empty() {
            Some("onb.overlays.needAccount")
        } else {
            None
        };
        let ready = need.is_none() && !o.scenes.is_empty() && !o.installing && list.iter().any(|w| !o.skipped.contains(&w.id));
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(n, w)| {
                let (id, on) = (w.id, !o.skipped.contains(&w.id));
                let name = self.t(&format!("onb.overlay.{id}"));
                let went = o.went.get(id).map(|went| match went {
                    None => ("…".into(), mute()),
                    Some(Err(_)) => (self.t("onb.status.error"), rgb(DANGER)),
                    Some(Ok(done)) => (
                        self.t(match done {
                            Installed::Created => "onb.status.created",
                            Installed::Updated => "onb.status.updated",
                            Installed::Added => "onb.status.added",
                            Installed::Unchanged => "onb.status.unchanged",
                        }),
                        rgb(OK),
                    ),
                });
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(10.))
                    .when(n > 0, |d| d.border_t_1().border_color(line()))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .role(Role::CheckBox)
                    .aria_label(name.clone())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .focus_visible(|s| s.bg(rgba(0xa18aff1f)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let skipped = &mut s.onboarding.skipped;
                        if on {
                            skipped.push(id)
                        } else {
                            skipped.retain(|s| *s != id)
                        }
                        cx.notify();
                    }))
                    .child(checkbox(on))
                    .child(div().flex_1().min_w_0().line_height(px(20.)).child(name))
                    .children(went.map(|(text, color)| div().text_size(px(13.)).text_color(color).child(text)))
            })
            .collect();
        let scenes = Select {
            id: "scene",
            label: self.t("install.scene"),
            options: o.scenes.iter().map(|s| s.clone().into()).collect(),
            now: Some(o.scene),
            on: !o.scenes.is_empty() && !o.installing,
            pill: false,
        };
        self.step_head("overlays")
            .when_some(need, |d, need| d.child(callout(self.t(need), Tone::Plain).mb(px(14.))))
            .when(!rows.is_empty(), |d| d.child(div().mb(px(14.)).rounded(px(10.)).border_1().border_color(line()).children(rows)))
            .child(div().flex().child(labelled(self.t("install.scene"), self.select(scenes, cx, |s, i, _| s.onboarding.scene = i))))
            .child(
                div()
                    .flex()
                    .mt(px(14.))
                    .child(primary("install", ready).child(self.t("onb.overlays.install")).when(ready, |b| b.on_click(cx.listener(|s, _, _, cx| s.install_overlays(cx))))),
            )
            // Why, once: the same reason stops them all.
            .children(o.went.values().find_map(|w| w.as_ref()?.as_ref().err()).filter(|_| !o.installing).map(|why| status(self.t(why), Tone::Bad).mt(px(14.))))
            .when(o.installed > 0 && !o.installing, |d| {
                let scene = o.scenes.get(o.scene).map_or("", String::as_str);
                d.child(status(self.t_with("onb.overlays.done", &[("n", &o.installed.to_string()), ("scene", scene)]), Tone::Ok).mt(px(14.)))
            })
    }

    fn step_done(&self) -> Div {
        let mark = |ok| if ok { Mark::Ok } else { Mark::Unknown };
        let (user, obs, installed) = (&self.state.user, self.obs_connected(), self.onboarding.installed);
        let mut rows = vec![
            (mark(user.is_some()), user.as_ref().map_or_else(|| self.t("onb.done.noAccount"), |u| self.t_with("onb.account.done", &[("user", u)]))),
            (mark(obs), self.t(if obs { "onb.obs.check.connected" } else { "onb.done.noObs" })),
            (mark(installed > 0), if installed > 0 { self.t_with("onb.done.overlays", &[("n", &installed.to_string())]) } else { self.t("onb.done.noOverlays") }),
        ];
        if self.own_engine() {
            rows.truncate(1);
            rows.push((mark(self.desk.is_some()), self.t("onb.done.studio")));
        }
        card().items_center().child(logo(72., 16.).mb(px(14.))).child(self.step_head("done").p_0().border_0().items_center().text_center()).child(self.checks(rows).w_full().mb_0())
    }
}
