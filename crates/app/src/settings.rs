//! The app's own settings, over the panel.
use crate::field::{Field, FieldEvent};
use crate::hotkeys::{self, CLIP, Problem};
use crate::obs_card::Fix;
use crate::settings_studio;
use crate::shell::Shell;
use crate::ui::*;
use crate::web::Screen;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use studio_core::config::{ClipQuality, Engine, UploadMode, Visibility};
use studio_core::game_highlights::default_highlights_dir;
use studio_core::highlight::Sensitivity;
use studio_core::hotkey::CONTROL_ACTIONS;
use studio_core::obs_detect::LinkState;
use studio_services::app::{self, CLIP_MIN_SECONDS, LengthStatus, State};
use studio_services::autostart::{autostarts, set_autostart};
use studio_services::clips::Phase;
use studio_services::updater::Update;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tab {
    #[default]
    Obs,
    Studio,
    Clips,
    Hotkeys,
    General,
}
const TABS: [(Tab, &str); 5] = [
    (Tab::Obs, "settings.tab.obs"),
    (Tab::Studio, "settings.tab.studio"),
    (Tab::Clips, "settings.tab.clips"),
    (Tab::Hotkeys, "settings.tab.hotkeys"),
    (Tab::General, "settings.tab.general"),
];

const ALERTS: [&str; 5] = ["skip", "toggle-mute", "toggle-pause", "clear", "repeat"];
const MUSIC: [&str; 6] = ["music-skip", "music-toggle-pause", "music-volume-up", "music-volume-down", "music-clear", "music-toggle-requests"];

pub struct Settings {
    tab: Tab,
    replay: Fix,
    clip_asked: bool,
    notified: bool,
    /// Opens with the system.
    autostart: bool,
    /// The shortcut being pressed anew: an action, or the clip.
    pub capturing: Option<String>,
    /// Of the shortcut being pressed; otherwise of the whole screen, so that Escape still closes it afterwards.
    keys: FocusHandle,
    /// The length while its handle is being dragged.
    dragged: Option<u32>,
    track: Rc<Cell<Bounds<Pixels>>>,
    title: Entity<Field>,
    announce: Entity<Field>,
    games: Entity<Field>,
    pub studio: settings_studio::Tab,
}

impl Settings {
    pub fn new(state: &State, window: &mut Window, cx: &mut Context<Shell>) -> Settings {
        let p = &state.prefs;
        let mut field = |text: &str, max, save: fn(&mut Shell, String)| {
            let field = cx.new(|cx| Field::new(text, max, window, cx));
            cx.subscribe(&field, move |s, field, e, cx| {
                if *e == FieldEvent::Done {
                    save(s, field.read(cx).text().trim().to_owned());
                }
            })
            .detach();
            field
        };
        Settings {
            title: field(&p.clip_title, 100, |s, text| s.studio.set_prefs(|p| p.clip_title = text)),
            announce: field(&p.clip_announce_text, 200, |s, text| s.studio.set_prefs(|p| p.clip_announce_text = text)),
            games: field(&p.game_highlights_dir, 500, |s, text| s.studio.set_prefs(|p| p.game_highlights_dir = text)),
            studio: settings_studio::Tab::new(window, cx),
            tab: Tab::default(),
            replay: Fix::default(),
            clip_asked: false,
            notified: false,
            autostart: autostarts(),
            capturing: None,
            keys: cx.focus_handle(),
            dragged: None,
            track: Rc::default(),
        }
    }
}

fn length(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

impl Shell {
    pub fn settings(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let connected = self.obs_connected();
        let chip = |color: Hsla, text: SharedString| {
            div().flex().items_center().gap(px(6.)).px(px(11.)).py(px(4.)).rounded(px(6.)).border_1().border_color(line()).text_size(px(13.)).child(dot(color)).child(text)
        };
        let obs = match self.state.obs.link {
            LinkState::Connected => (rgb(OK).into(), "settings.obs.connected"),
            LinkState::Connecting => (mute().into(), "settings.obs.connecting"),
            LinkState::Error => (rgb(DANGER).into(), "settings.obs.disconnected"),
            LinkState::Disconnected => (mute().into(), "settings.obs.disconnected"),
        };
        let server = if self.state.online { (rgb(OK), "settings.server.on") } else { (rgb(DANGER), "settings.server.off") };
        let now = self.settings_tab();
        let tabs = TABS.into_iter().filter(|(tab, _)| self.offers_tab(*tab)).map(|(tab, key)| {
            div()
                .id(key)
                .flex()
                .items_center()
                .gap(px(7.))
                .h(px(40.))
                .px(px(18.))
                .mb(px(-1.))
                .border_b_2()
                .border_color(if tab == now { rgb(ACCENT) } else { rgba(0) })
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if tab == now { rgb(TEXT) } else { mute() })
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .role(Role::Tab)
                .aria_selected(tab == now)
                .hover(|s| s.bg(rgba(0xffffff0a)).text_color(rgb(TEXT)))
                .focus_visible(|s| s.bg(rgba(0xa18aff1f)))
                .child(self.t(key))
                .when(tab == Tab::Obs && !connected, |d| d.child(dot(rgb(DANGER))))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.settings.tab = tab;
                    (s.menu, s.settings.capturing) = (None, None);
                    if tab == Tab::Studio {
                        s.look_at_studio(cx);
                    }
                    cx.notify();
                }))
        });
        let tabs: Vec<_> = tabs.collect();
        let pane = match now {
            Tab::Obs => self.settings_obs(cx),
            Tab::Studio => self.settings_studio(window, cx),
            Tab::Clips => self.settings_clips(window, cx),
            Tab::Hotkeys => self.settings_hotkeys(cx),
            Tab::General => self.settings_general(cx),
        };
        // What had the keyboard may be gone (a button that was pressed): Escape still closes this.
        if self.settings.capturing.is_none() && window.focused(cx).is_none() {
            window.focus(&self.settings.keys, cx);
        }
        // The page around it has the title, the room and the scroll.
        div().id("settings").w_full().when(self.settings.capturing.is_none(), |d| d.track_focus(&self.settings.keys)).child(
            div()
                .w_full()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mb(px(16.))
                        .when(!self.without_obs(), |d| d.child(chip(obs.0, self.t(obs.1))))
                        .child(chip(server.0.into(), self.t(server.1)))
                        .child(div().flex_1())
                        .child(hint(self.t_with("settings.version", &[("version", env!("CARGO_PKG_VERSION"))]))),
                )
                .child(div().flex().mb(px(20.)).border_b_1().border_color(line()).children(tabs))
                .child(pane.flex().flex_col().gap(px(20.))),
        )
    }

    fn settings_obs(&self, cx: &mut Context<Self>) -> Div {
        let manual = self.obs.manual || self.state.target.manual;
        div().child(
            card()
                .child(heading(self.t("settings.obs")))
                .child(hint(self.t("settings.obsHint")).mb(px(14.)))
                .child(self.obs_hint().mb(px(12.)))
                .child(self.obs_fix("settings.retry", cx))
                .child(label(self.t("settings.mode")).mt(px(20.)))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .mb(px(14.))
                        .child(option("auto", !manual, self.t("settings.obsAuto"), Some(self.t("settings.obsAutoHint"))).on_click(cx.listener(|s, _, _, cx| {
                            s.obs.manual = false;
                            s.studio.use_auto_obs();
                            cx.notify();
                        })))
                        .child(option("manual", manual, self.t("settings.obsManual"), None).on_click(cx.listener(|s, _, _, cx| {
                            s.obs.manual = true;
                            cx.notify();
                        }))),
                )
                .when(manual, |d| d.child(self.obs_manual(cx).mb(px(14.))))
                .child(self.switch("open-obs", self.t("settings.openObs"), Some(self.t("settings.openObsHint")), self.state.prefs.open_obs_on_launch, true, cx, |s, on, _| {
                    s.studio.set_prefs(|p| p.open_obs_on_launch = on)
                })),
        )
    }

    // ---- Clips

    fn choice(&self, id: &'static str, title: &str, options: &[&str], now: usize, under: Option<&str>, cx: &mut Context<Self>, pick: fn(&mut Shell, usize)) -> Div {
        let select = Select { id, label: self.t(title), options: options.iter().map(|k| self.t(k)).collect(), now: Some(now), on: true, pill: false };
        labelled(self.t(title), self.select(select, cx, move |s, i, _| pick(s, i))).children(under.map(|k| hint(self.t(k)).mt(px(6.))))
    }

    fn fix_replay(&mut self, restart: bool, cx: &mut Context<Self>) {
        self.settings.replay.busy = true;
        self.settings.clip_asked = false;
        let studio = self.studio.clone();
        self.work(async move { studio.fix_replay(restart).await }, cx, |s, answer, _| s.settings.replay.done(answer));
        cx.notify();
    }

    fn settings_clips(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        const QUALITY: [ClipQuality; 3] = [ClipQuality::Source, ClipQuality::P1080, ClipQuality::P720];
        const SEEN: [Visibility; 3] = [Visibility::Private, Visibility::Unlisted, Visibility::Public];
        const AUTO: [Option<Sensitivity>; 4] = [None, Some(Sensitivity::Low), Some(Sensitivity::Medium), Some(Sensitivity::High)];
        let (p, set) = (&self.state.prefs, &self.settings);
        // Changed somewhere else; never what is being written.
        for (field, text) in [(&set.title, &p.clip_title), (&set.announce, &p.clip_announce_text), (&set.games, &p.game_highlights_dir)] {
            field.update(cx, |f, cx| f.show(text, window, cx));
        }
        set.announce.update(cx, |f, _| f.placeholder = self.t("clip.announce.placeholder"));
        set.games.update(cx, |f, _| f.placeholder = default_highlights_dir().display().to_string().into());

        let connected = self.obs_connected();
        let replay = if connected { self.state.obs.replay_active } else { None };
        let (color, key): (Hsla, _) = match replay {
            Some(true) => (rgb(OK).into(), "clip.replay.on"),
            Some(false) => (rgb(DANGER).into(), "clip.replay.off"),
            None => (mute().into(), "clip.replay.unknown"),
        };
        let asking = set.replay.asking && replay == Some(false);
        let busy = matches!(self.state.clip.phase, Phase::Saving | Phase::Compressing | Phase::Uploading);
        let ready = connected && !busy;
        let said = match set.replay.said {
            Some(said) => Some(status(self.t(&format!("clip.fix.{said}")), set.replay.tone())),
            None => set.clip_asked.then(|| status(self.t("clip.now.started"), Tone::Ok)),
        };
        let quality = QUALITY.iter().position(|q| *q == p.clip_quality).unwrap_or(0);
        let seen = SEEN.iter().position(|v| *v == p.clip_visibility).unwrap_or(0);
        let auto = AUTO.iter().position(|a| *a == p.auto_highlights).unwrap_or(0);
        let qualities = Select {
            id: "quality",
            label: self.t("clip.quality"),
            options: vec![self.t("clip.quality.source"), "1080p".into(), "720p".into()],
            now: Some(quality),
            on: true,
            pill: false,
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .pt(px(14.))
            .border_t_1()
            .border_color(line())
            .child(div().flex().child(self.choice(
                "auto",
                "clip.auto",
                &["clip.auto.off", "clip.auto.low", "clip.auto.medium", "clip.auto.high"],
                auto,
                Some("clip.auto.hint"),
                cx,
                |s, i| s.studio.set_prefs(|p| p.auto_highlights = AUTO[i]),
            )))
            .child(div().child(self.switch("games", self.t("clip.game"), None, p.game_highlights, true, cx, |s, on, _| s.studio.set_prefs(|p| p.game_highlights = on))).when(
                p.game_highlights,
                |d| {
                    set.games.update(cx, |f, _| f.set_label(self.t("clip.game")));
                    d.child(set.games.clone()).child(hint(self.t("clip.game.hint")).mt(px(6.)))
                },
            ))
            .child(div().flex().child(self.choice(
                "upload",
                "clip.uploadMode",
                &["clip.uploadMode.now", "clip.uploadMode.afterStream"],
                usize::from(p.clip_upload_mode == UploadMode::AfterStream),
                Some("clip.uploadMode.hint"),
                cx,
                |s, i| s.studio.set_prefs(|p| p.clip_upload_mode = if i == 1 { UploadMode::AfterStream } else { UploadMode::Now }),
            )))
            .child(
                div()
                    .flex()
                    .gap(px(24.))
                    .child(
                        labelled(self.t("clip.quality"), self.select(qualities, cx, |s, i, _| s.studio.set_prefs(|p| p.clip_quality = QUALITY[i])))
                            .child(hint(self.t("clip.quality.hint")).mt(px(6.))),
                    )
                    .child(self.choice("seen", "clip.visibility", &["clip.visibility.private", "clip.visibility.unlisted", "clip.visibility.public"], seen, None, cx, |s, i| {
                        s.studio.set_prefs(|p| p.clip_visibility = SEEN[i])
                    })),
            )
            .child(div().flex().child(named(self.t("clip.titleTpl"), &set.title, cx).child(hint(self.t("clip.titleTpl.hint")).mt(px(6.)))))
            .child(div().child(self.switch("announce", self.t("clip.announce"), None, p.clip_announce, true, cx, |s, on, _| s.studio.set_prefs(|p| p.clip_announce = on))).when(
                p.clip_announce,
                |d| {
                    set.announce.update(cx, |f, _| f.set_label(self.t("clip.announce")));
                    d.child(set.announce.clone()).child(hint(self.t("clip.announce.hint")).mt(px(6.)))
                },
            ))
            .child(
                div().flex().gap(px(24.)).child(self.clip_length(cx)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(label(self.t("clip.hotkey")))
                        .child(self.keycap(CLIP, Some(&p.clip_hotkey), cx).w_full())
                        .children(self.key_problem(CLIP).map(|d| d.mt(px(6.)))),
                ),
            )
            .when(asking, |d| d.child(self.ask_restart("replay", set.replay.busy, cx, |s, cx| s.fix_replay(true, cx), |s| s.settings.replay.asking = false)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(dot(color))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(mute()).child(self.t(key)))
                    .when(replay == Some(false) && !asking, |d| {
                        let on = !set.replay.busy;
                        d.child(button("replay-on", on).child(self.t("clip.replay.fix")).when(on, |b| b.on_click(cx.listener(|s, _, _, cx| s.fix_replay(false, cx)))))
                    })
                    .child(primary("clip-now", ready).child(self.t("clip.now")).when(ready, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| {
                            s.settings.replay.said = None;
                            s.settings.clip_asked = true;
                            s.clip_now();
                            cx.notify();
                        }))
                    })),
            )
            .children(said);
        div().child(
            card()
                .child(heading(self.t("clip.title")))
                .child(hint(self.t("clip.hint")).mb(px(6.)))
                .child(self.switch("clips", self.t("clip.enable"), None, p.clip_enabled, true, cx, |s, on, _| s.studio.set_prefs(|p| p.clip_enabled = on)))
                .when(p.clip_enabled, |d| d.child(body)),
        )
    }

    pub fn clip_now(&self) {
        let studio = self.studio.clone();
        tokio::spawn(async move { studio.clip(false).await });
    }

    fn set_length(&mut self, seconds: u32) {
        let studio = self.studio.clone();
        tokio::spawn(async move { studio.set_clip_seconds(seconds).await });
    }

    /// How long a clip is: a track to drag, in steps of five seconds.
    fn clip_length(&self, cx: &mut Context<Self>) -> Div {
        const STEP: u32 = 5;
        let (l, set) = (&self.state.limits, &self.settings);
        let (min, max) = (CLIP_MIN_SECONDS, l.max_seconds.max(CLIP_MIN_SECONDS));
        let kept = self.state.prefs.clip_seconds.or(self.state.obs.replay_seconds).unwrap_or(30);
        let shown = set.dragged.unwrap_or(kept).clamp(min, max);
        let part = if max > min { (shown - min) as f32 / (max - min) as f32 } else { 1. };
        let track = set.track.clone();
        let at = move |x: Pixels| {
            let b = track.get();
            let part = ((x - b.left()) / b.size.width.max(px(1.))).clamp(0., 1.);
            (min + ((max - min) as f32 * part / STEP as f32).round() as u32 * STEP).min(max)
        };
        let (at_down, at_move, measured) = (at.clone(), at, set.track.clone());
        let free = l.plan.as_deref() != Some("plus");
        let vars = [("max", length(max)), ("plusMax", length(l.plus_seconds))];
        let vars = vars.each_ref().map(|(k, v)| (*k, v.as_str()));
        let under = if kept > max {
            "clip.len.over"
        } else if free {
            "clip.len.freeHint"
        } else {
            "clip.len.plusHint"
        };
        let went = self.state.length.map(|s| match s {
            LengthStatus::Applied => ("clip.len.applied", Tone::Ok),
            LengthStatus::Pending => ("clip.len.pending", Tone::Ok),
            LengthStatus::Failed => ("clip.len.failed", Tone::Bad),
        });
        div()
            .flex_1()
            .min_w_0()
            .child(div().flex().child(label(self.t("clip.length")).flex_1()).child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(length(shown))))
            .child(
                div()
                    .id("length")
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .mx(px(8.))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .role(Role::Slider)
                    .aria_label(self.t("clip.length"))
                    .aria_numeric_value(shown as f64)
                    .aria_min_numeric_value(min as f64)
                    .aria_max_numeric_value(max as f64)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            s.settings.dragged = Some(at_down(e.position.x));
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
                        let to = match e.keystroke.key.as_str() {
                            "left" | "down" => shown.saturating_sub(STEP).max(min),
                            "right" | "up" => (shown + STEP).min(max),
                            _ => return,
                        };
                        cx.stop_propagation();
                        s.set_length(to);
                    }))
                    .child(canvas(move |b, _, _| measured.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(div().w_full().h(px(4.)).rounded_full().bg(rgb(RAISED)).child(div().h_full().w(relative(part)).rounded_full().bg(rgb(PRIMARY))))
                    .child(div().absolute().left(relative(part)).ml(px(-8.)).size(px(16.)).rounded_full().bg(rgb(ACCENT)))
                    .when(set.dragged.is_some(), |d| {
                        // The mouse is followed anywhere in the window until it is let go.
                        d.child(
                            canvas(|_, _, _| {}, {
                                let shell = cx.entity();
                                move |_, _, window, _| {
                                    let moving = shell.clone();
                                    window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                                        let to = at_move(e.position.x);
                                        moving.update(cx, |s, cx| {
                                            s.settings.dragged = s.settings.dragged.map(|_| to);
                                            cx.notify();
                                        });
                                    });
                                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                                        shell.update(cx, |s, cx| {
                                            if let Some(to) = s.settings.dragged.take() {
                                                s.state.prefs.clip_seconds = Some(to); // until the state says it
                                                s.set_length(to);
                                                cx.notify();
                                            }
                                        });
                                    });
                                }
                            })
                            .absolute()
                            .size_full(),
                        )
                    }),
            )
            .child(hint(self.t_with(under, &vars)))
            .when(free, |d| {
                d.child(div().flex().child(link("plus").px_0().min_h(px(28.)).text_size(px(13.)).child(self.t("clip.len.seePlus")).on_click(cx.listener(|s, _, _, cx| {
                    s.open_page("/app/billing");
                    cx.notify();
                }))))
            })
            .children(went.map(|(key, tone)| status(self.t(key), tone)))
    }

    // ---- Shortcuts

    pub fn keycap(&self, action: &str, now: Option<&String>, cx: &mut Context<Self>) -> Stateful<Div> {
        let capturing = self.settings.capturing.as_deref() == Some(action);
        // Push to talk and to mute act while their keys are down.
        let held = action.starts_with("ptt:") || action.starts_with("ptm:");
        let (action, side) = (action.to_owned(), action.to_owned());
        let pressed = action.clone();
        let text = match now {
            _ if capturing => self.t(if held { "studio.hk.pressHold" } else { "clip.press" }),
            Some(keys) => hotkeys::pretty(keys).into(),
            None => self.t("ctl.unset"),
        };
        button(ElementId::from(SharedString::from(format!("key-{action}"))), true)
            .min_w(px(150.))
            .when(capturing, |b| {
                b.track_focus(&self.settings.keys)
                    .border_color(rgb(ACCENT))
                    .text_color(rgb(ACCENT))
                    .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                        s.settings.capturing = None;
                        s.bind_hotkeys(cx);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
                        cx.stop_propagation();
                        let Some(keys) = (if held { hotkeys::held(&e.keystroke) } else { hotkeys::accelerator(&e.keystroke) }) else { return }; // still pressing
                        s.settings.capturing = None;
                        s.set_hotkey(&pressed, Some(keys), cx);
                        cx.notify();
                    }))
                    .when(held, |b| {
                        b.on_any_mouse_down(cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            let MouseButton::Navigate(way) = e.button else { return };
                            s.settings.capturing = None;
                            s.set_hotkey(&side, Some(if way == NavigationDirection::Back { "Mouse4" } else { "Mouse5" }.into()), cx);
                            cx.notify();
                        }))
                    })
            })
            .child(text)
            .on_click(cx.listener(move |s, e: &ClickEvent, window, cx| {
                if s.settings.capturing.is_none() && (e.is_keyboard() || s.settings.capturing.as_ref() != Some(&action)) {
                    s.settings.capturing = Some(action.clone());
                    s.bind_hotkeys(cx); // the system would keep the ones there are for itself
                    window.focus(&s.settings.keys, cx);
                    cx.notify();
                }
            }))
    }

    pub fn set_hotkey(&mut self, action: &str, keys: Option<String>, cx: &mut Context<Self>) {
        if action.contains(':') {
            if let Some(desk) = &self.desk {
                desk.update(cx, |d, cx| d.set_hotkey(action, &keys.unwrap_or_default(), cx));
            }
            return self.bind_hotkeys(cx);
        }
        let Some(action) = [CLIP].into_iter().chain(CONTROL_ACTIONS).find(|a| *a == action) else { return };
        self.studio.set_prefs(|p| match keys {
            Some(keys) if action == CLIP => p.clip_hotkey = keys,
            keys => {
                p.control_hotkeys.retain(|(a, _)| *a != action);
                p.control_hotkeys.extend(keys.map(|k| (action, k)));
            }
        });
        self.state = self.studio.state();
        self.bind_hotkeys(cx);
    }

    pub fn key_problem(&self, action: &str) -> Option<Stateful<Div>> {
        let problem = self.hotkeys.problems.get(action).filter(|_| self.settings.capturing.is_none())?;
        Some(status(self.t(if *problem == Problem::InUse { "clip.hk.in_use" } else { "clip.hk.invalid" }), Tone::Bad))
    }

    fn settings_hotkeys(&self, cx: &mut Context<Self>) -> Div {
        let kept = &self.state.prefs.control_hotkeys;
        let mut group = |title: &str, color: u32, actions: &[&'static str]| {
            let rows: Vec<_> = actions
                .iter()
                .enumerate()
                .map(|(n, action)| {
                    let action = *action;
                    let keys = kept.iter().find(|(a, _)| *a == action).map(|(_, k)| k);
                    div()
                        .py(px(9.))
                        .when(n > 0, |d| d.border_t_1().border_color(line()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(div().flex_1().min_w_0().child(self.t(&format!("ctl.{action}"))))
                                .child(self.keycap(action, keys, cx).min_h(px(36.)))
                                .when(keys.is_some(), |d| {
                                    d.child(link(SharedString::from(format!("remove-{action}"))).child(self.t("ctl.remove")).on_click(cx.listener(move |s, _, _, cx| {
                                        s.set_hotkey(action, None, cx);
                                        cx.notify();
                                    })))
                                }),
                        )
                        .children(self.key_problem(action))
                })
                .collect();
            div()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(14.))
                        .pb(px(4.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(mute())
                        .child(div().size(px(14.)).rounded(px(4.)).bg(rgb(color)))
                        .child(self.t(title)),
                )
                .children(rows)
        };
        let (alerts, music) = (group("ctl.group.alerts", ACCENT, &ALERTS), group("ctl.group.music", 0xff8a5c, &MUSIC));
        div().child(card().child(heading(self.t("ctl.title"))).child(hint(self.t("ctl.hint"))).child(alerts).child(music))
    }

    // ---- General

    fn updates(&self, cx: &mut Context<Self>) -> Div {
        let mut vars = vec![("v", env!("CARGO_PKG_VERSION").to_owned())];
        let (key, color): (_, Hsla) = match &self.state.update {
            Update::Unsupported => ("unsupported", mute().into()),
            Update::Idle => ("idle", mute().into()),
            Update::Checking => ("checking", mute().into()),
            Update::UpToDate => ("uptodate", rgb(OK).into()),
            Update::Error => ("error", rgb(DANGER).into()),
            Update::Downloading { version, percent } => {
                vars.extend([("version", version.clone()), ("percent", percent.to_string())]);
                ("downloading", rgb(ACCENT).into())
            }
            Update::Ready { version } => {
                vars.push(("version", version.clone()));
                ("ready", rgb(OK).into())
            }
        };
        let vars: Vec<_> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let on = matches!(self.state.update, Update::Idle | Update::UpToDate | Update::Error);
        let act = if matches!(self.state.update, Update::Ready { .. }) {
            primary("update", true).child(self.t("upd.install")).on_click(cx.listener(|s, _, _, cx| s.restart_into_update(cx)))
        } else {
            button("update", on).child(self.t("upd.check")).when(on, |b| {
                b.on_click(cx.listener(|s, _, _, _| {
                    let studio = s.studio.clone();
                    tokio::spawn(async move { studio.check_update().await });
                }))
            })
        };
        card()
            .child(heading(self.t("upd.title")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .mb(px(10.))
                    .child(dot(color))
                    .child(div().flex_1().min_w_0().child(self.t_with(&format!("upd.status.{key}"), &vars)))
                    .child(act),
            )
            .child(rule())
            .child(self.switch("auto-update", self.t("upd.auto"), Some(self.t("upd.autoHint")), self.state.prefs.auto_update, true, cx, |s, on, _| {
                s.studio.set_prefs(|p| p.auto_update = on)
            }))
    }

    /// Which engine; shared with the first setup.
    pub fn engines(&self, cx: &mut Context<Self>) -> Div {
        let one = |id: &'static str, engine: Engine, cx: &mut Context<Self>| {
            let on = self.state.prefs.engine == engine;
            option(id, on, self.t(&format!("onb.engine.{id}")), Some(self.t(&format!("onb.engine.{id}Desc")))).on_click(cx.listener(move |s, _, _, cx| {
                s.studio.set_prefs(|p| p.engine = engine);
                cx.notify();
            }))
        };
        div().flex().items_stretch().gap(px(10.)).child(one("studio", Engine::Studio, cx)).child(one("obs", Engine::Obs, cx))
    }
    /// Back to OBS only once the app opens again: the engine can't stop before.
    fn settings_engine(&self, cx: &mut Context<Self>) -> Div {
        let live = self.desk.as_ref().is_some_and(|d| d.read(cx).busy());
        let left = self.desk.is_some() && !self.own_engine();
        card().child(heading(self.t("settings.engine"))).child(self.engines(cx).mt(px(10.))).when(left, |c| {
            let text = self.t(if live { "settings.engine.restartLive" } else { "settings.engine.restart" });
            let again = button("restart", !live).child(self.t("settings.engine.restartBtn"));
            let again = again.when(!live, |b| b.on_click(cx.listener(|s, _, window, cx| s.restart(window, cx))));
            c.child(callout(text, Tone::Warn).mt(px(14.)).child(div().flex().mt(px(12.)).child(again)))
        })
    }

    /// One engine at a time: nothing about the other shows.
    fn offers_tab(&self, tab: Tab) -> bool {
        match tab {
            Tab::Obs => !self.without_obs(),
            Tab::Studio => self.own_engine() && self.desk.is_some(),
            _ => true,
        }
    }
    /// The one picked last, if it is still there.
    fn settings_tab(&self) -> Tab {
        [self.settings.tab, Tab::Studio, Tab::Obs].into_iter().find(|t| self.offers_tab(*t)).unwrap_or(Tab::Clips)
    }
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.state.view == app::View::Panel && !self.shows(Screen::Settings) {
            self.open_page("/app/settings?tab=desktop");
        }
        self.settings_shown(cx);
    }
    /// They come up: what they say is what there is now.
    pub fn settings_shown(&mut self, cx: &mut Context<Self>) {
        if self.settings_tab() == Tab::Studio {
            self.look_at_studio(cx);
        }
        cx.notify();
    }
    pub fn open_studio_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.tab = Tab::Studio;
        self.open_settings(cx);
    }

    fn settings_general(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.state.prefs;
        let developing = cfg!(debug_assertions); // this program is about to be built again
        let languages = div().w(px(220.)).child(self.languages(cx));
        let tray = if self.own_engine() { "settings.closeToTrayHintStudio" } else { "settings.closeToTrayHint" };
        div()
            .when(self.state.offers_engine, |d| d.child(self.settings_engine(cx)))
            .child(
                card()
                    .child(heading(self.t("settings.app")))
                    .child(div().flex().items_center().gap(px(16.)).py(px(10.)).child(div().flex_1().child(self.t("signin.lang"))).child(languages.w_auto()))
                    .child(rule())
                    .child(
                        self.switch("tray", self.t("settings.closeToTray"), Some(self.t(tray)), p.close_to_tray, true, cx, |s, on, _| s.studio.set_prefs(|p| p.close_to_tray = on)),
                    )
                    .child(rule())
                    .child(self.switch(
                        "login",
                        self.t("settings.openAtLogin"),
                        developing.then(|| self.t("settings.openAtLoginHint")),
                        self.settings.autostart,
                        !developing,
                        cx,
                        |s, on, _| {
                            set_autostart(on);
                            s.settings.autostart = autostarts();
                        },
                    )),
            )
            .child(card().child(heading(self.t("settings.games"))).child(self.switch(
                "lol",
                self.t("settings.lolDetect"),
                Some(self.t("settings.lolDetectHint")),
                p.lol_detect,
                true,
                cx,
                |s, on, _| s.studio.set_prefs(|p| p.lol_detect = on),
            )))
            .child(
                card()
                    .child(heading(self.t("notif.title")))
                    .child(hint(self.t("notif.hint")).mb(px(14.)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(button("test", true).child(self.t("notif.test")).on_click(cx.listener(|s, _, _, cx| {
                                s.studio.test_notification();
                                s.settings.notified = true;
                                cx.notify();
                            })))
                            .child(link("which").child(self.t("notif.configure")).on_click(cx.listener(|s, _, _, cx| {
                                s.open_page("/app/settings?tab=notifications");
                                cx.notify();
                            }))),
                    )
                    .when(self.settings.notified, |d| d.child(status(self.t("notif.sent"), Tone::Ok).mt(px(10.)))),
            )
            .children(self.server_card(cx))
            .child(self.updates(cx))
            .child(card().child(heading(self.t("settings.setup"))).child(hint(self.t("settings.setupHint")).mb(px(14.))).child(div().flex().child(
                button("again", true).child(self.t("settings.rerunSetup")).on_click(cx.listener(|s, _, _, _| {
                    s.open_page("/app");
                    s.studio.restart_onboarding();
                })),
            )))
    }
}
