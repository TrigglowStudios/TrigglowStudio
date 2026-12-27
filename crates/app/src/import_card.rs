//! Bringing the scenes of OBS or Streamlabs: a card of the settings, and a step of the first setup.
use crate::desk::form::{choice, tick};
use crate::shell::Shell;
use crate::ui::*;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::*;
use studio_core::studio::import::Note;
use studio_services::imports::{Offer, Program, Report, With, offer};

#[derive(Default)]
pub struct Bring {
    offer: Offer,
    backup: bool,
    at: usize,
    with: With,
    /// In the first setup it comes unless told otherwise.
    no_profile: bool,
    asking: bool,
    busy: bool,
    /// How it went, or that the old scenes are back.
    went: Option<Went>,
}
enum Went {
    Came(Report),
    Back,
    Failed(&'static str),
}
impl Bring {
    pub fn any(&self) -> bool {
        !self.offer.collections.is_empty()
    }
}

impl Shell {
    pub fn look_for_scenes(&mut self, cx: &mut Context<Self>) {
        self.settings.studio.bring.backup = self.desk.as_ref().is_some_and(|d| d.read(cx).has_backup());
        self.work(async { tokio::task::spawn_blocking(offer).await.unwrap_or_default() }, cx, |s, offer, _| {
            let b = &mut s.settings.studio.bring;
            // The same one stays picked, wherever it is now.
            let picked = b.offer.collections.get(b.at).and_then(|was| offer.collections.iter().position(|c| c == was));
            (b.at, b.offer) = (picked.unwrap_or(0), offer);
        });
    }

    fn import_scenes(&mut self, first: bool, cx: &mut Context<Self>) {
        let (Some(desk), b) = (self.desk.clone(), &mut self.settings.studio.bring) else { return };
        let Some(found) = b.offer.collections.get(b.at).cloned() else { return };
        b.asking = false;
        if desk.read(cx).busy() {
            b.went = Some(Went::Failed("studio.imp.err.busy"));
            return cx.notify();
        }
        b.busy = true;
        let of_obs = found.program == Program::Obs;
        // The first setup doesn't offer so much.
        let with = if first { With { profile: !b.no_profile, ..With::default() } } else { b.with };
        let with = With { profile: with.profile && of_obs && b.offer.profile, key: with.key && of_obs && b.offer.key, ..with };
        let (studio, kinds, canvas) = (self.studio.clone(), desk.read(cx).kinds(), desk.read(cx).canvas());
        let work = async move { tokio::task::spawn_blocking(move || studio.import(&found, with, &kinds, canvas)).await.unwrap_or(Err("read")) };
        self.work(work, cx, move |s, done, cx| {
            let went = match done {
                Err(_) => Went::Failed("studio.imp.err.read"),
                Ok((scenes, report)) => {
                    if desk.update(cx, |d, cx| d.take_import(scenes, cx)) {
                        Went::Came(report)
                    } else {
                        Went::Failed("studio.imp.err.busy")
                    }
                }
            };
            let b = &mut s.settings.studio.bring;
            (b.busy, b.went) = (false, Some(went));
            s.look_at_studio(cx);
        });
        cx.notify();
    }

    pub fn import_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        card().child(heading(self.t("studio.imp.title"))).child(hint(self.t("studio.imp.hint"))).child(self.import_form(false, window, cx))
    }

    /// `first`: in the first setup there is nothing to lose yet, so it doesn't ask.
    pub fn import_form(&self, first: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let b = &self.settings.studio.bring;
        let shell = cx.entity();
        let list = &b.offer.collections;
        let of_obs = list.get(b.at).is_some_and(|f| f.program == Program::Obs);
        let option = |id: &'static str, words: &str, on: bool, set: fn(&mut Bring, bool)| {
            let shell = shell.clone();
            tick(id, self.t(words), on, !b.busy, move |on, _, cx| {
                shell.update(cx, |s, cx| {
                    set(&mut s.settings.studio.bring, on);
                    cx.notify();
                })
            })
        };
        let names = list.iter().map(|f| {
            let program = self.t(if f.program == Program::Obs { "studio.imp.app.obs" } else { "studio.imp.app.slobs" });
            SharedString::from(format!("{program} · {}", f.name))
        });
        let label = self.t("studio.imp.collection");
        let pick = {
            let shell = shell.clone();
            choice("bring", label.clone(), names.collect(), Some(b.at), !b.busy, window, cx, move |i, _, cx| {
                shell.update(cx, |s, cx| {
                    s.settings.studio.bring.at = i;
                    cx.notify();
                })
            })
        };
        let done = first && matches!(b.went, Some(Went::Came(_)));
        let ready = !b.busy && !b.asking && !done;
        let buttons = div()
            .mt(px(14.))
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .when(b.any(), |d| {
                d.child(primary("bring-go", ready).child(self.t("studio.imp.go")).when(ready, |p| {
                    p.on_click(cx.listener(move |s, _, _, cx| {
                        if first {
                            s.import_scenes(true, cx);
                        } else {
                            s.settings.studio.bring.asking = true;
                            cx.notify();
                        }
                    }))
                }))
            })
            .when(b.backup && !first, |d| {
                d.child(button("bring-undo", !b.busy).child(self.t("studio.imp.undo")).on_click(cx.listener(|s, _, _, cx| {
                    let Some(desk) = s.desk.clone() else { return };
                    let back = desk.update(cx, |d, cx| d.undo_import(cx));
                    s.settings.studio.bring.asking = false;
                    s.settings.studio.bring.went = Some(if back { Went::Back } else { Went::Failed("studio.imp.err.busy") });
                    cx.notify();
                })))
            });
        let ask = || {
            callout(self.t("studio.imp.confirm"), Tone::Warn).mt(px(14.)).child(
                div()
                    .flex()
                    .gap(px(10.))
                    .mt(px(12.))
                    .child(primary("bring-yes", true).child(self.t("studio.imp.confirmGo")).on_click(cx.listener(|s, _, _, cx| s.import_scenes(false, cx))))
                    .child(button("bring-no", true).child(self.t("studio.cancel")).on_click(cx.listener(|s, _, _, cx| {
                        s.settings.studio.bring.asking = false;
                        cx.notify();
                    }))),
            )
        };
        div()
            .when(!b.any(), |d| d.child(hint(self.t("studio.imp.none")).mt(px(12.))))
            .when(b.any(), |d| {
                let d = d.child(labelled(label, pick).mt(px(12.)));
                if first {
                    let profile = option("bring-profile", "studio.imp.profile", !b.no_profile, |b, on| b.no_profile = !on);
                    d.when(of_obs && b.offer.profile, |d| d.child(profile.mt(px(8.))))
                } else {
                    d.child(
                        div()
                            .mt(px(8.))
                            .when(of_obs && b.offer.profile, |d| d.child(option("bring-profile", "studio.imp.profile", b.with.profile, |b, on| b.with.profile = on)))
                            .when(of_obs && b.offer.key, |d| d.child(option("bring-key", "studio.imp.key", b.with.key, |b, on| b.with.key = on)))
                            .child(option("bring-files", "studio.imp.copy", b.with.files, |b, on| b.with.files = on)),
                    )
                }
            })
            .when(b.asking, |d| d.child(ask()))
            .child(buttons)
            .children(b.went.as_ref().map(|went| match went {
                Went::Failed(why) => status(self.t(why), Tone::Bad).mt(px(12.)).into_any_element(),
                Went::Back => status(self.t("studio.imp.undone"), Tone::Ok).mt(px(12.)).into_any_element(),
                Went::Came(r) => self.report(r).into_any_element(),
            }))
    }

    /// What came as it was, what was converted and what couldn't come, each with why.
    fn report(&self, r: &Report) -> Div {
        let count = |key: &str, n: usize| (n > 0).then(|| hint(self.t_with(key, &[("n", &n.to_string())])));
        let told = |n: &Note| {
            let text = self.t_with(&format!("studio.imp.n.{}", n.code), &[("detail", &n.detail)]);
            let text = if n.name.is_empty() { text } else { format!("{}: {text}", n.name).into() };
            div().flex().gap(px(8.)).text_size(px(13.)).line_height(px(19.)).child("•").child(div().flex_1().min_w_0().child(text))
        };
        let section = |lost: bool, title: &str| {
            let lines: Vec<_> = r.notes.iter().filter(|n| n.lost == lost).map(told).collect();
            (!lines.is_empty()).then(|| div().mt(px(12.)).child(label(self.t(title))).child(div().flex().flex_col().gap(px(4.)).children(lines)))
        };
        div()
            .mt(px(14.))
            .pt(px(14.))
            .border_t_1()
            .border_color(line())
            .child(status(self.t_with("studio.imp.done", &[("scenes", &r.scenes.to_string()), ("sources", &r.sources.to_string())]), Tone::Ok))
            .when(r.key, |d| d.child(hint(self.t("studio.imp.keyDone"))))
            .children(count("studio.imp.copied", r.copied))
            .children(count("studio.imp.docks", r.docks))
            .children(section(false, "studio.imp.converted"))
            .children(section(true, "studio.imp.lost"))
    }
}
