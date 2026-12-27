//! The settings' tab about broadcasting: where to, how it looks and sounds, and the editor's shortcuts.
use crate::desk::Desk;
use crate::desk::advise::Advice;
use crate::desk::form::{Write, choice, number, number_box, pick_paths, text_box, tick};
use crate::desk::output::{Choices, OUTPUT_KEYS};
use crate::field::Field;
use crate::import_card::Bring;
use crate::shell::Shell;
use crate::ui::*;
use crate::widgets::*;
use gpui::prelude::*;
use gpui::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use studio_core::locale::Locale;
use studio_core::studio::editor::has_sound;
use studio_core::studio::settings::*;
use studio_core::texts::tr;
use studio_services::broadcast::{Profiles, Targets};

/// What the tab has asked for or is being written in it.
pub struct Tab {
    /// None: not asked for yet.
    targets: Option<Targets>,
    choices: Choices,
    platform: usize,
    label: Entity<Field>,
    server: Entity<Field>,
    key: Entity<Field>,
    key_wrong: bool,
    pub bring: Bring,
    /// The scenes and sources whose shortcuts are in sight.
    unfolded: BTreeSet<String>,
}
impl Tab {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Tab {
        Tab {
            targets: None,
            choices: Choices::default(),
            platform: 0,
            label: cx.new(|cx| Field::new("", 60, window, cx)),
            server: cx.new(|cx| Field::new("", 500, window, cx)),
            key: cx.new(|cx| Field::new("", 512, window, cx).secret()),
            key_wrong: false,
            bring: Bring::default(),
            unfolded: BTreeSet::new(),
        }
    }
}

/// As their makers call them; the rest, as the engine does.
fn encoder_name(id: &str) -> &str {
    match id {
        "obs_nvenc_h264_tex" => "NVIDIA NVENC H.264",
        "h264_texture_amf" => "AMD AMF H.264",
        "obs_qsv11_v2" => "Intel Quick Sync H.264",
        "obs_x264" => "x264 (CPU)",
        "obs_nvenc_hevc_tex" => "NVIDIA NVENC HEVC",
        "h265_texture_amf" => "AMD AMF HEVC",
        "obs_qsv11_hevc" => "Intel Quick Sync HEVC",
        "obs_nvenc_av1_tex" => "NVIDIA NVENC AV1",
        "av1_texture_amf" => "AMD AMF AV1",
        "obs_qsv11_av1" => "Intel Quick Sync AV1",
        "ffmpeg_svt_av1" => "SVT-AV1 (CPU)",
        "ffmpeg_aom_av1" => "AOM AV1 (CPU)",
        _ => id,
    }
}

/// The controls of the settings, by the name each one is saved with.
struct Form<'a> {
    desk: Entity<Desk>,
    locale: Locale,
    now: Value,
    window: &'a mut Window,
    cx: &'a mut App,
}
impl Form<'_> {
    fn t(&self, key: &str) -> SharedString {
        tr(self.locale, key).to_owned().into()
    }
    fn keep(&self, name: &'static str) -> impl Fn(Value, &mut App) + 'static {
        let desk = self.desk.clone();
        move |v, cx| desk.update(cx, |d, cx| d.set(&json!({ name: v }), cx))
    }
    fn pick<V: Into<Value>>(&mut self, name: &'static str, label: &str, options: impl IntoIterator<Item = (V, SharedString)>) -> Div {
        self.pick_if(true, name, label, options)
    }
    fn pick_if<V: Into<Value>>(&mut self, on: bool, name: &'static str, label: &str, options: impl IntoIterator<Item = (V, SharedString)>) -> Div {
        let (values, names): (Vec<Value>, Vec<_>) = options.into_iter().map(|(v, n)| (v.into(), n)).unzip();
        let (label, set, now) = (self.t(label), self.keep(name), &self.now[name]);
        let at = values.iter().position(|v| v == now || v.as_f64().is_some_and(|v| now.as_f64() == Some(v)));
        labelled(label.clone(), choice(name, label, names, at, on, self.window, self.cx, move |i, _, cx| set(values[i].clone(), cx)))
    }
    /// With the words of `<words>.<value>`.
    fn pick_named(&mut self, name: &'static str, label: &str, values: &[&'static str], words: &str) -> Div {
        let options: Vec<_> = values.iter().map(|v| (*v, self.t(&format!("{words}.{v}")))).collect();
        self.pick(name, label, options)
    }
    fn number(&mut self, name: &'static str, label: &str) -> Div {
        let (label, set, now) = (self.t(label), self.keep(name), self.now[name].as_f64().unwrap_or_default());
        labelled(label.clone(), number_box(name, label, now, true, self.window, self.cx, move |v, _, cx| set(v.into(), cx)))
    }
    fn tick(&mut self, name: &'static str, label: &str) -> Stateful<Div> {
        let set = self.keep(name);
        tick(name, self.t(label), self.now[name] == true, true, move |v, _, cx| set(v.into(), cx))
    }
    fn is(&self, name: &str, value: impl Into<Value>) -> bool {
        self.now[name] == value.into()
    }
}
fn two() -> Div {
    div().mt(px(12.)).grid().grid_cols(2).gap_x(px(16.)).gap_y(px(12.))
}
fn row() -> Div {
    div().mt(px(12.)).flex().flex_wrap().items_center().gap(px(8.))
}
fn part(text: SharedString) -> Div {
    div().mt(px(16.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(text)
}
/// "1920×1080"
fn sized(size: &str) -> SharedString {
    size.replace('x', "×").into()
}

impl Shell {
    /// What may have changed since the last time it was looked at.
    pub fn look_at_studio(&mut self, cx: &mut Context<Self>) {
        let Some(desk) = &self.desk else { return };
        self.settings.studio.choices = desk.read(cx).choices();
        self.look_for_scenes(cx);
        let studio = self.studio.clone();
        self.work(async move { studio.targets().await }, cx, |s, targets, _| s.settings.studio.targets = Some(targets));
    }

    pub fn settings_studio(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(desk) = self.desk.clone() else { return div() };
        let now = json!(desk.read(cx).settings());
        let mut f = Form { desk: desk.clone(), locale: self.state.locale, now, window, cx };
        let restart = f.desk.read(f.cx).to_restart();
        let cards = [self.audio_card(&mut f), self.video_card(&mut f)];
        let [audio, video] = cards;
        let (stream, record, transition, advanced, delay) =
            (self.encoder_card(&mut f), record_card(&mut f), transition_card(&mut f), self.advanced_card(&mut f), delay_card(&mut f));
        let again = |of: bool, id: &'static str, text: &str, cx: &mut Context<Self>| {
            let busy = desk.read(cx).busy();
            of.then(|| {
                callout(self.t(text), Tone::Warn)
                    .mt(px(12.))
                    .child(row().child(button(id, !busy).child(self.t("studio.restartApp")).when(!busy, |b| b.on_click(cx.listener(|s, _, window, cx| s.restart(window, cx))))))
                    .when(busy, |c| c.child(hint(self.t("settings.engine.restartLive"))))
            })
        };
        let (video, audio) =
            (video.children(again(restart.0, "again-canvas", "studio.canvas.restart", cx)), audio.children(again(restart.1, "again-sound", "studio.audioRestart", cx)));
        let (import, profiles, target, keys, shortcuts) =
            (self.import_card(window, cx), self.profiles_card(window, cx), self.target_card(window, cx), self.keys_card(window, cx), self.shortcut_cards(cx));
        div()
            .child(import)
            .child(profiles)
            .child(target)
            .child(keys)
            .child(stream)
            .child(video)
            .child(audio)
            .child(record)
            .child(transition)
            .child(advanced)
            .child(delay)
            .children(shortcuts)
    }

    fn profiles_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (desk, shell) = (self.desk.clone().expect("the tab shows"), cx.entity());
        let Profiles { current, list } = self.studio.profiles();
        let called = |name: &str| if name.is_empty() { self.t("studio.prof.default") } else { name.to_owned().into() };
        let at = list.iter().position(|p| p.id == current);
        let (names, title) = (list.iter().map(|p| called(&p.name)).collect(), self.t("studio.prof.title"));
        let busy = desk.read(cx).busy();
        // They are the settings of what is going out.
        let ids: Vec<_> = list.iter().map(|p| p.id.clone()).collect();
        let pick =
            choice("profile", title.clone(), names, at, !busy, window, cx, move |i, _, cx| shell.update(cx, |s, cx| s.change_profile(cx, |studio| studio.use_profile(&ids[i]))));
        let ask = |id: &'static str, words: &str, name: SharedString, cx: &mut Context<Self>, then: fn(&studio_services::app::Studio, &str)| {
            let on = !busy || id == "prof-rename";
            let words = self.t(words);
            button(id, on).child(words.clone()).when(on, |b| {
                b.on_click(cx.listener(move |s, _, window, cx| {
                    let (words, name, shell) = (words.clone(), name.clone(), cx.weak_entity());
                    s.with_desk(cx, |d, cx| {
                        d.ask_name(words, d.t("studio.prof.name"), &name, window, cx, move |_, name, cx| {
                            // The editor is being changed now.
                            cx.defer(move |cx| drop(shell.update(cx, |s, cx| s.change_profile(cx, |studio| then(studio, &name)))));
                        });
                    });
                }))
            })
        };
        let now = at.map(|i| called(&list[i].name)).unwrap_or_default();
        let new = ask("prof-new", "studio.prof.new", "".into(), cx, |s, name| s.add_profile(name, false));
        let copy = ask("prof-copy", "studio.col.duplicate", "".into(), cx, |s, name| s.add_profile(name, true));
        let rename = ask("prof-rename", "studio.rename", now.clone(), cx, |s, name| s.rename_profile(&s.profiles().current, name));
        // The one in use can go when there is another to take its place.
        let on = !busy && list.len() > 1;
        let remove = button("prof-remove", on).child(self.t("studio.remove")).when(on, |b| {
            b.on_click(cx.listener(move |s, _, window, cx| {
                let (gone, shell) = (now.clone(), cx.weak_entity());
                s.with_desk(cx, |d, cx| {
                    let text = d.t_with("studio.col.removeAsk", &[("name", &gone)]);
                    d.ask(d.t("studio.remove"), text, window, cx, move |_, cx| {
                        cx.defer(move |cx| {
                            let _ = shell.update(cx, |s, cx| {
                                s.change_profile(cx, |studio| {
                                    let all = studio.profiles();
                                    if let Some(other) = all.list.iter().find(|p| p.id != all.current) {
                                        studio.use_profile(&other.id);
                                        studio.remove_profile(&all.current);
                                    }
                                })
                            });
                        });
                    });
                });
            }))
        });
        card()
            .child(heading(title))
            .child(hint(self.t("studio.prof.hint")))
            .child(div().mt(px(12.)).child(pick))
            .child(row().child(new).child(copy).child(rename).child(remove))
            .when(busy && !desk.read(cx).trying(), |c| c.child(hint(self.t("studio.prof.busy")).mt(px(8.))))
    }
    fn with_desk(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Desk, &mut Context<Desk>)) {
        if let Some(desk) = &self.desk {
            desk.update(cx, f);
        }
    }
    /// The settings on disk change, and the editor takes them.
    fn change_profile(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&studio_services::app::Studio)) {
        change(&self.studio);
        self.with_desk(cx, |d, cx| d.read_settings(cx));
        cx.notify();
    }

    fn platform(&self, id: &str) -> SharedString {
        match id {
            "twitch" => "Twitch".into(),
            "youtube" => "YouTube".into(),
            "kick" => "Kick".into(),
            "tiktok" => "TikTok".into(),
            _ => self.t("studio.dest.custom"),
        }
    }
    /// "Twitch · name"
    fn channel(&self, platform: &str, label: &str) -> SharedString {
        let platform = self.platform(platform);
        if label.is_empty() { platform } else { format!("{platform} · {label}").into() }
    }

    fn target_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let desk = self.desk.clone().expect("the tab shows");
        let given = self.settings.studio.targets.clone().unwrap_or_default();
        let within = |group: &str, name: SharedString| SharedString::from(format!("{}: {name}", self.t(group)));
        let mut all: Vec<(String, SharedString)> = Vec::new();
        if given.multistream {
            all.push((MULTISTREAM.into(), self.t("studio.target.multistream")));
        }
        for a in &given.accounts {
            let words = if a.ready { "studio.account.auto" } else { "studio.account.noScope" };
            all.push((format!("account:{}", a.platform), self.t_with(words, &[("platform", &self.platform(&a.platform)), ("name", &a.label)])));
        }
        for c in &given.channels {
            let name = self.channel(&c.platform, &c.label);
            all.push((c.id.clone(), within("studio.grp.channels", if c.enabled { name } else { self.t_with("studio.target.off", &[("name", &name)]) })));
        }
        all.extend(self.studio.stream_keys().iter().map(|k| (format!("key:{}", k.id), within("studio.grp.keys", self.channel(k.platform, &k.label)))));
        let now = desk.read(cx).settings().target.clone();
        let (ids, names): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let at = ids.iter().position(|id| *id == now);
        // Linked before its key could be read.
        let closed: Vec<_> = given.accounts.iter().filter(|a| !a.ready).map(|a| format!("account:{}", a.platform)).collect();
        let relink = closed.iter().any(|a| a == "account:twitch");
        let title = self.t("studio.target");
        let pick = choice("target", title.clone(), names, at, true, window, cx, move |i, _, cx| {
            if !closed.contains(&ids[i]) {
                desk.update(cx, |d, cx| d.set(&json!({ "target": ids[i] }), cx));
            }
        });
        let manage = button("manage", true).child(self.t("studio.manageChannels")).on_click(cx.listener(|s, _, _, cx| {
            s.open_page("/app/multistream");
            cx.notify();
        }));
        let link = button("relink", true).child(self.t("studio.relinkTwitch")).on_click(cx.listener(|s, _, _, cx| {
            // It asks for its permissions again.
            let url = format!("{}/auth/twitch/start?intent=link&next=%2Fapp%2Fsettings%3Ftab%3Ddesktop", s.place.api);
            s.link(url, cx);
        }));
        card()
            .child(heading(title))
            .child(hint(self.t("studio.target.hint")))
            .child(div().mt(px(12.)).child(pick))
            .when(given.offline, |c| c.child(status(self.t("studio.err.offline"), Tone::Bad).mt(px(8.))))
            .when(relink, |c| c.child(hint(self.t("studio.relinkHint")).mt(px(8.))))
            .when(given.multistream || relink, |c| c.child(row().when(given.multistream, |r| r.child(manage)).when(relink, |r| r.child(link))))
    }

    fn keys_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (tab, shell) = (&self.settings.studio, cx.entity());
        let kept = self.studio.stream_keys();
        let none = kept.is_empty();
        let rows = kept.into_iter().map(|k| {
            let id = k.id.clone();
            let remove = link(SharedString::from(format!("key-{id}"))).child(self.t("ctl.remove")).on_click(cx.listener(move |s, _, _, cx| {
                let id = id.clone();
                s.change_profile(cx, |studio| studio.remove_stream_key(&id));
            }));
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(8.))
                .border_b_1()
                .border_color(line())
                .child(div().flex_1().min_w_0().truncate().child(self.channel(k.platform, &k.label)))
                .child(remove)
        });
        let rows: Vec<_> = rows.collect();
        let platform = PLATFORMS[tab.platform];
        let names = PLATFORMS.map(|p| if p == "custom" { self.t("studio.keyOther") } else { self.platform(p) }).to_vec();
        let what = self.t("studio.keyPlatform");
        let pick = choice("key-platform", what.clone(), names, Some(tab.platform), true, window, cx, move |i, _, cx| {
            shell.update(cx, |s, cx| {
                s.settings.studio.platform = i;
                cx.notify();
            });
        });
        let save = primary("key-save", true).child(self.t("studio.keySave")).on_click(cx.listener(|s, _, window, cx| s.save_key(window, cx)));
        let (label, server, key) = (tab.label.clone(), tab.server.clone(), tab.key.clone());
        card()
            .child(heading(self.t("studio.keys")))
            .child(hint(self.t("studio.keysHint")))
            .child(div().mt(px(8.)).children(rows))
            .when(none, |c| c.child(hint(self.t("studio.noKeys")).mt(px(4.))))
            .child(part(self.t("studio.addKey")))
            .child(two().child(labelled(what, pick)).child(named(self.t("studio.keyLabel"), &label, cx)))
            .child(match server_of(platform) {
                Some(server) => hint(self.t_with("studio.keyServerFixed", &[("server", server)])).mt(px(8.)),
                None => named(self.t("studio.keyServer"), &server, cx).mt(px(12.)),
            })
            .child(named(self.t("studio.keyValue"), &key, cx).mt(px(12.)))
            .when(tab.key_wrong, |c| c.child(status(self.t("studio.err.invalid_key"), Tone::Bad).mt(px(8.))))
            .child(row().child(save))
    }
    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.settings.studio;
        let text = |f: &Entity<Field>, cx: &App| f.read(cx).text().trim().to_owned();
        let (label, server, key) = (text(&tab.label, cx), text(&tab.server, cx), text(&tab.key, cx));
        let saved = self.studio.add_stream_key(PLATFORMS[tab.platform], &label, &server, &key);
        self.settings.studio.key_wrong = !saved;
        if saved {
            // It is never shown again.
            window.blur(cx);
            for f in [&self.settings.studio.label, &self.settings.studio.server, &self.settings.studio.key] {
                f.update(cx, |f, cx| f.put("", cx));
            }
            self.with_desk(cx, |d, cx| d.read_settings(cx));
        }
        cx.notify();
    }

    fn encoder_card(&self, f: &mut Form) -> Div {
        let have = &self.settings.studio.choices.encoders;
        let auto = ("auto", self.t("studio.encoder.auto"));
        let encoder = f.pick("encoder", "studio.encoder", [auto].into_iter().chain(have.iter().map(|e| (*e, SharedString::from(encoder_name(e).to_owned())))));
        let bitrate = f.number("bitrate", "studio.bitrate");
        let audio = f.pick("audioBitrate", "studio.audioBitrate", AUDIO_BITRATES.map(|b| (b, format!("{b} kbps").into())));
        // Its own window is about the one in use.
        let used = f.now["encoder"].as_str().filter(|e| *e != "auto").or(have.first().copied()).unwrap_or_default().to_owned();
        let desk = f.desk.clone();
        let open = button("encoder-own", !used.is_empty())
            .child(self.t("studio.encoderSettings"))
            .on_click(move |_, window, cx| desk.update(cx, |d, cx| d.open_encoder(&used, encoder_name(&used).to_owned().into(), window, cx)));
        let (later, busy, advice) = {
            let d = f.desk.read(f.cx);
            let text = match &d.advice {
                Advice::None => None,
                Advice::Working => Some((self.t("studio.ac.running"), Tone::Plain)),
                Advice::Failed => Some((self.t("studio.ac.failed"), Tone::Bad)),
                Advice::Applied => Some((self.t("studio.ac.applied"), Tone::Ok)),
                Advice::Ready(a) => {
                    let (fps, kbps, encoder) = (a.picture.fps.to_string(), a.kbps.to_string(), encoder_name(a.encoder));
                    let all = [("size", &*sized(a.picture.output)), ("fps", &fps), ("kbps", &kbps), ("encoder", encoder)];
                    Some((self.t_with(if a.measured { "studio.ac.measured" } else { "studio.ac.estimated" }, &all), Tone::Plain))
                }
            };
            (d.later, d.busy(), text.map(|t| (t, matches!(d.advice, Advice::Ready(_)))))
        };
        let (find, take) = (f.desk.clone(), f.desk.clone());
        let find = button("advise", !busy).child(self.t("studio.ac.run")).when(!busy, |b| b.on_click(move |_, _, cx| find.update(cx, |d, cx| d.advise(cx))));
        let advice = advice.map(|((text, tone), ready)| {
            let take = primary("advice-take", !busy).child(self.t("studio.ac.apply")).on_click(move |_, _, cx| take.update(cx, |d, cx| d.take_advice(cx)));
            div().mt(px(12.)).child(status(text, tone)).when(ready, |d| d.child(row().child(take)))
        });
        card()
            .child(heading(self.t("studio.streamGroup")))
            .child(two().child(encoder).child(bitrate).child(audio))
            .child(row().child(open).child(find))
            .children(advice)
            .when(later, |c| c.child(status(self.t("studio.savedNext"), Tone::Plain).mt(px(8.))))
    }

    fn video_card(&self, f: &mut Form) -> Div {
        let (screen, canvas) = (f.desk.read(f.cx).screen_canvas(), f.desk.read(f.cx).canvas());
        let auto = self.t_with("studio.canvas.auto", &[("size", &format!("{}×{}", screen.width, screen.height))]);
        let canvases = CANVASES.map(|c| (c, if c == "auto" { auto.clone() } else { sized(c) }));
        let outputs = OUTPUTS.into_iter().filter(|o| size_of(o).is_some_and(|(_, h)| f64::from(h) <= canvas.height)).map(|o| (o, sized(o)));
        let comma = if [Locale::Es, Locale::PtBr].contains(&self.state.locale) { "," } else { "." };
        let grid = two()
            .child(f.pick("canvas", "studio.canvas", canvases))
            .child(f.pick("output", "studio.output", outputs))
            .child(f.pick("fps", "studio.fps", FPS.map(|n| (n, number(n).replace('.', comma).into()))))
            .child(f.pick_named("scaleFilter", "studio.scaleFilter", &SCALE_FILTERS, "studio.scale"))
            .child(f.pick("colorFormat", "studio.colorFormat", COLOR_FORMATS.map(|c| (c, c.into()))))
            .child(f.pick("colorSpace", "studio.colorSpace", COLOR_SPACES.map(|c| (c, if c == "sRGB" { c.into() } else { format!("Rec. {c}").into() }))))
            .child(f.pick_named("colorRange", "studio.colorRange", &COLOR_RANGES, "studio.range"));
        card().child(heading(self.t("studio.videoGroup"))).child(grid)
    }

    fn audio_card(&self, f: &mut Form) -> Div {
        let has = &self.settings.studio.choices;
        let channels = CHANNELS.map(|c| (c, if ["mono", "stereo"].contains(&c) { self.t(&format!("studio.ch.{c}")) } else { c.into() }));
        let named = |all: &[(String, String)]| all.iter().filter(|(id, _)| id != "default").map(|(id, name)| (id.clone(), name.clone().into())).collect::<Vec<_>>();
        let usual = ("default".to_owned(), self.t("studio.deviceDefault"));
        let grid = two()
            .child(f.pick("sampleRate", "studio.sampleRate", SAMPLE_RATES.map(|r| (r, format!("{} kHz", number(f64::from(r) / 1000.)).into()))))
            .child(f.pick("channels", "studio.channels", channels))
            .child(f.pick("monitoringDevice", "studio.monitoringDevice", [usual.clone()].into_iter().chain(named(&has.monitoring))));
        let ducking = cfg!(windows).then(|| f.tick("disableDucking", "studio.disableDucking"));
        // Of the channels heard in every scene: 1 and 2 are the desktop's.
        let channel = |channel: u8| {
            let (list, words, n) = if channel <= 2 { (&has.outputs, "studio.desktopAudioN", channel) } else { (&has.inputs, "studio.micAudioN", channel - 2) };
            let used = f.desk.read(f.cx).channel_device(channel).unwrap_or_default();
            let all: Vec<_> = [(String::new(), self.t("studio.deviceOff")), usual.clone()].into_iter().chain(named(list)).collect();
            let (ids, names): (Vec<_>, Vec<_>) = all.into_iter().unzip();
            let (at, desk, label) = (ids.iter().position(|id| *id == used), f.desk.clone(), self.t_with(words, &[("n", &n.to_string())]));
            let set = move |i: usize, _: &mut Window, cx: &mut App| {
                let device = Some(ids[i].as_str()).filter(|d| !d.is_empty());
                desk.update(cx, |d, cx| d.set_global_audio(channel, device, cx));
            };
            labelled(label.clone(), choice(("channel", usize::from(channel)), label, names, at, true, f.window, f.cx, set))
        };
        let channels: Vec<_> = (1..=6).map(channel).collect();
        card()
            .child(heading(self.t("studio.audioGroup")))
            .child(grid)
            .children(ducking.map(|d| d.mt(px(8.))))
            .child(part(self.t("studio.globalAudio")))
            .child(hint(self.t("studio.globalAudioHint")))
            .child(two().children(channels))
    }

    fn advanced_card(&self, f: &mut Form) -> Div {
        let usual = ("default".to_owned(), self.t("studio.bindIP.default"));
        let ways = self.settings.studio.choices.networks.iter().filter(|(ip, _)| ip != "default").map(|(ip, name)| (ip.clone(), name.clone().into()));
        let (reconnect, delay) = (f.is("reconnect", true), f.is("delay", true));
        let priority = cfg!(windows).then(|| f.pick_named("processPriority", "studio.priority", &PRIORITIES, "studio.priority"));
        card()
            .child(heading(self.t("studio.advancedGroup")))
            .child(f.tick("reconnect", "studio.reconnect"))
            .when(reconnect, |c| {
                c.child(two().mt(px(4.)).mb(px(8.)).child(f.number("reconnectDelay", "studio.reconnectDelay")).child(f.number("reconnectRetries", "studio.reconnectRetries")))
            })
            .child(f.tick("delay", "studio.delay"))
            .when(delay, |c| c.child(two().mt(px(4.)).mb(px(8.)).items_end().child(f.number("delaySec", "studio.delaySec")).child(f.tick("delayPreserve", "studio.delayPreserve"))))
            .child(f.tick("dynamicBitrate", "studio.dynamicBitrate"))
            .when(cfg!(windows), |c| c.child(f.tick("lowLatency", "studio.lowLatency")).child(f.tick("networkOptimizations", "studio.networkOptimizations")))
            .child(two().child(f.pick("bindIP", "studio.bindIP", [usual].into_iter().chain(ways))).children(priority))
            .when(cfg!(windows), |c| c.child(f.tick("discordStreamerMode", "studio.discordStreamer")).child(hint(self.t("studio.discordStreamer.hint"))))
    }

    // ---- Shortcuts

    fn shortcut(&self, action: String, label: SharedString, cx: &mut Context<Self>) -> Div {
        let keys = self.desk.as_ref().and_then(|d| d.read(cx).hotkey(&action));
        let gone = action.clone();
        div()
            .py(px(6.))
            .border_b_1()
            .border_color(line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().child(label))
                    .when(keys.is_some(), |d| {
                        d.child(link(SharedString::from(format!("remove-{action}"))).child(self.t("ctl.remove")).on_click(cx.listener(move |s, _, _, cx| {
                            s.set_hotkey(&gone, None, cx);
                            cx.notify();
                        })))
                    })
                    .child(self.keycap(&action, keys.as_ref(), cx).min_h(px(36.))),
            )
            .children(self.key_problem(&action))
    }
    fn shortcut_cards(&self, cx: &mut Context<Self>) -> [Div; 2] {
        let own = OUTPUT_KEYS.map(|(action, words)| self.shortcut(action.into(), self.t(words), cx));
        let c = self.desk.as_ref().expect("the tab shows").read(cx).collection().clone();
        let switch: Vec<_> = c.scenes.iter().map(|s| self.shortcut(format!("scene:{}", s.id), self.t_with("studio.hk.switch", &[("name", &s.name)]), cx)).collect();
        let id_of = |name: &str| c.sources.iter().find(|s| s.name == name).map(|s| &s.id).or_else(|| c.scenes.iter().find(|s| s.name == name).map(|s| &s.id));
        let mut items = Vec::new();
        for scene in c.scenes.iter().filter(|s| !s.items.is_empty()) {
            let mut rows = Vec::new();
            let names: BTreeSet<_> = scene.items.iter().map(|i| &i.source).collect();
            for (name, id) in names.into_iter().filter_map(|n| Some((n, id_of(n)?))) {
                for (kind, words) in [("show", "studio.hk.show"), ("hide", "studio.hk.hide")] {
                    rows.push((format!("{kind}:{}:{id}", scene.id), self.t_with(words, &[("name", name)])));
                }
            }
            items.push(self.fold(&scene.id, &scene.name, rows, cx));
        }
        let mut sounds = Vec::new();
        for s in c.sources.iter().filter(|s| has_sound(s)) {
            let rows = ["mute", "unmute", "ptt", "ptm"].map(|k| (format!("{k}:{}", s.id), self.t(&format!("studio.hk.{k}"))));
            sounds.push(self.fold(&s.id, &s.name, rows.into(), cx));
        }
        [
            card().child(heading(self.t("studio.hotkeys"))).child(hint(self.t("studio.hkHint"))).children(own),
            card()
                .child(heading(self.t("studio.hk.title")))
                .child(hint(self.t("studio.hk.hint")))
                .child(part(self.t("studio.hk.scenes")))
                .children(switch)
                .child(part(self.t("studio.hk.items")))
                .children(items)
                .child(part(self.t("studio.hk.audio")))
                .children(sounds),
        ]
    }
    /// Rows under a name that opens them.
    fn fold(&self, id: &str, name: &str, rows: Vec<(String, SharedString)>, cx: &mut Context<Self>) -> Div {
        let (open, id) = (self.settings.studio.unfolded.contains(id), id.to_owned());
        let used = rows.iter().filter(|r| self.desk.as_ref().is_some_and(|d| d.read(cx).hotkey(&r.0).is_some())).count();
        let head = div()
            .id(SharedString::from(format!("fold-{id}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(36.))
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .focus_visible(|s| s.bg(rgba(0xa18aff1f)))
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 14., mute()))
            .child(div().min_w_0().truncate().child(name.to_owned()))
            .when(used > 0, |d| d.child(hint(used.to_string())))
            .on_click(cx.listener(move |s, _, _, cx| {
                let open = &mut s.settings.studio.unfolded;
                if !open.remove(&id) {
                    open.insert(id.clone());
                }
                cx.notify();
            }));
        let rows: Vec<_> = if open { rows.into_iter().map(|(action, label)| self.shortcut(action, label, cx)).collect() } else { Vec::new() };
        div().child(head).child(div().pl(px(22.)).children(rows))
    }
}

fn record_card(f: &mut Form) -> Div {
    let t = |f: &Form, key: &str| f.t(key);
    let folder = f.now["recordFolder"].as_str().unwrap_or_default().to_owned();
    let (set, label) = (std::rc::Rc::new(f.keep("recordFolder")), t(f, "studio.recFolder"));
    let typed = set.clone();
    let path = text_box("recordFolder", label.clone(), &folder, Write::Line, true, f.window, f.cx, move |v, _, cx| typed(v.into(), cx));
    let change = button("folder-pick", true).child(t(f, "studio.change")).on_click(move |_, window, cx| {
        let set = set.clone();
        pick_paths(true, false, window, cx, move |paths, _, cx| {
            if let Some(p) = paths.into_iter().next() {
                set(p.into(), cx)
            }
        });
    });
    let open = button("folder-open", true).child(t(f, "studio.open")).on_click(move |_, _, cx| cx.open_with_system(std::path::Path::new(&folder)));
    let grid = two()
        .child(f.pick("recordFormat", "studio.recFormat", RECORD_FORMATS.map(|r| (r, r.to_uppercase().into()))))
        // Several tracks need an encoding of their own.
        .child({
            let options = RECORD_QUALITIES.map(|q| (q, f.t(&format!("studio.recq.{q}"))));
            f.pick_if(f.is("recordTracks", 1), "recordQuality", "studio.recQuality", options)
        })
        .child(f.pick_named("splitMode", "studio.split", &SPLITS, "studio.split"));
    let grid = match f.now["splitMode"].as_str() {
        Some("time") => grid.child(f.number("splitMinutes", "studio.splitMinutes")),
        Some("size") => grid.child(f.number("splitMB", "studio.splitMB")),
        _ => grid,
    };
    let copies = ["mkv", "flv", "ts"].iter().any(|r| f.is("recordFormat", *r));
    let tracks = f.now["recordTracks"].as_u64().unwrap_or(1);
    let keeps: Vec<_> = (0..6)
        .map(|n| {
            let (set, to) = (f.keep("recordTracks"), tracks ^ (1 << n));
            // One at least.
            tick(("track", n as usize), (n + 1).to_string().into(), tracks & (1 << n) != 0, true, move |_, _, cx| {
                if to != 0 {
                    set(to.into(), cx);
                }
            })
        })
        .collect();
    card()
        .child(heading(t(f, "studio.recordGroup")))
        .child(labelled(label, div().flex().items_center().gap(px(8.)).child(path.flex_1()).child(change).child(open)).mt(px(12.)))
        .child(grid)
        .when(copies, |c| c.child(f.tick("remux", "studio.remux").mt(px(8.))))
        .child(part(t(f, "studio.recTracks")))
        .child(div().flex().gap(px(18.)).children(keeps))
        .child(hint(t(f, "studio.recTracksHint")))
}

/// Trigglow Dynamic Delay.
fn delay_card(f: &mut Form) -> Div {
    let desk = f.desk.read(f.cx);
    let (there, scenes) = (desk.has_delay(), desk.collection().scenes.iter().map(|s| (s.id.clone(), SharedString::from(s.name.clone()))).collect::<Vec<_>>());
    let none = |f: &Form, key: &str| [(String::new(), f.t(key))].into_iter().chain(scenes.clone());
    let quality = f.pick("dynDelayQuality", "studio.dd.quality", DELAY_QUALITIES.map(|h| (h, format!("{h}p").into())));
    let numbers = two().child(f.number("dynDelaySeconds", "studio.dd.seconds")).child(quality);
    let first = none(f, "studio.dd.liveNone");
    let live = f.pick("dynDelayLive", "studio.dd.live", first);
    let first = none(f, "studio.dd.loadingNone");
    let loading = f.pick("dynDelayLoading", "studio.dd.loading", first);
    let corners = [0, 1, 2, 3].map(|c| (c, f.t(&format!("studio.dd.corner{c}"))));
    let corner = f.pick_if(f.is("dynDelayBadge", true), "dynDelayCorner", "studio.dd.corner", corners);
    card()
        .child(heading(f.t("studio.dd.title")))
        .child(hint(f.t("studio.dd.desc")))
        .when(!there, |c| c.child(callout(f.t("studio.dd.missing"), Tone::Plain).mt(px(12.))))
        .child(numbers)
        .child(hint(f.t("studio.dd.qualityHint")).mt(px(4.)))
        .child(live.mt(px(12.)))
        .child(hint(f.t("studio.dd.liveHint")).mt(px(4.)))
        .child(loading.mt(px(12.)))
        .child(two().items_end().child(f.tick("dynDelayBadge", "studio.dd.badge")).child(corner))
}

fn transition_card(f: &mut Form) -> Div {
    let grid = two().child(f.pick_named("transition", "studio.transition", &TRANSITIONS, "studio.tr")).child(f.number("transitionMs", "studio.trMs"));
    let stinger = f.is("transition", "stinger").then(|| {
        let (set, label, file) = (f.keep("stingerFile"), f.t("studio.stinger.file"), f.now["stingerFile"].as_str().unwrap_or_default().to_owned());
        let path = crate::desk::form::path_box("stingerFile", label.clone(), f.t("studio.browse"), &file, false, true, f.window, f.cx, move |v, _, cx| set(v.into(), cx));
        two().child(labelled(label, path)).child(f.number("stingerPointMs", "studio.stinger.point"))
    });
    card().child(heading(f.t("studio.transitionGroup"))).child(grid).children(stinger)
}

#[cfg(test)]
mod tests {
    use super::{CHANNELS, COLOR_RANGES, PRIORITIES, RECORD_QUALITIES, SCALE_FILTERS, SPLITS, TRANSITIONS};
    use studio_core::locale::Locale;
    use studio_core::texts::tr;

    #[test]
    fn every_choice_has_its_words() {
        let named = [
            ("scale", &SCALE_FILTERS[..]),
            ("range", &COLOR_RANGES),
            ("ch", &CHANNELS[..2]),
            ("recq", &RECORD_QUALITIES),
            ("split", &SPLITS),
            ("priority", &PRIORITIES),
            ("tr", &TRANSITIONS),
        ];
        for (group, values) in named {
            for v in values {
                let key = format!("studio.{group}.{v}");
                assert_ne!(tr(Locale::Es, &key), key);
            }
        }
    }
}
