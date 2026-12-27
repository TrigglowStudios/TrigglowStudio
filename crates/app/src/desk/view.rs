//! What the editor looks like.
use super::menu::{Entry, item};
use super::*;
use crate::ui::*;
use gpui::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use studio_core::studio::editor::{Arrange, FolderAction, Move, db_to_slider, volume_to_db};
use studio_core::studio::mouse::Handle;
use studio_core::studio::scenes::{Item, Overlay, Source};
use studio_core::studio::settings::TRANSITIONS;

const STAGE: u32 = 0x0c0b0e;
const BAD: u32 = 0xff9b97;

pub fn btn(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    small(button(id, on))
}
pub fn btn_primary(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    small(primary(id, on))
}
fn small(b: Stateful<Div>) -> Stateful<Div> {
    b.min_h(px(36.)).px(px(14.)).text_size(px(13.)).whitespace_nowrap()
}
fn btn_danger(id: &'static str) -> Stateful<Div> {
    btn(id, true).bg(rgba(0xf2645f1f)).border_color(rgba(0xf2645f73)).text_color(rgb(0xffd9d7)).hover(|s| s.bg(rgba(0xf2645f33)).border_color(rgb(DANGER)))
}
/// Only its drawing; `label` is for who can't see it.
pub fn icon_btn(id: impl Into<ElementId>, name: &'static str, label: SharedString, side: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(8.))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .focus_visible(|s| s.border_1().border_color(rgb(ACCENT)))
        .hover(|s| s.bg(rgba(0xffffff12)))
        .child(icon(name, 16., mute()))
}

/// What is being dragged along its slider.
struct Held(ElementId);
struct Nothing;
impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// From 0 to 1.
pub fn slider(id: impl Into<ElementId>, label: SharedString, at: f64, set: impl Fn(f64, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let (id, set, along) = (id.into(), Rc::new(set), Rc::new(Cell::new(Bounds::<Pixels>::default())));
    let value = |p: Point<Pixels>, b: Bounds<Pixels>| f64::from(((p.x - b.left() - px(7.)) / (b.size.width - px(14.)).max(px(1.))).clamp(0., 1.));
    let (mine, seen, pressed, dragged, typed) = (id.clone(), along.clone(), set.clone(), set.clone(), set);
    let at = at.clamp(0., 1.);
    div()
        .id(id.clone())
        .relative()
        .w_full()
        .h(px(16.))
        .flex()
        .items_center()
        .cursor_pointer()
        .role(Role::Slider)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .rounded(px(4.))
        .focus_visible(|s| s.bg(rgba(0xa18aff33)))
        .on_mouse_down(MouseButton::Left, move |e, window, cx| pressed(value(e.position, along.get()), window, cx))
        .on_drag(Held(id), |_, _, _, cx| cx.new(|_| Nothing))
        .on_drag_move(move |e: &DragMoveEvent<Held>, window, cx| {
            if e.drag(cx).0 == mine {
                dragged(value(e.event.position, e.bounds), window, cx);
            }
        })
        .on_key_down(move |e, window, cx| {
            let by = match e.keystroke.key.as_str() {
                "left" => -0.02,
                "right" => 0.02,
                _ => return,
            };
            cx.stop_propagation();
            typed((at + by).clamp(0., 1.), window, cx);
        })
        .child(canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().size_full())
        .child(div().w_full().h(px(4.)).rounded_full().bg(rgba(0xffffff1f)).child(div().h_full().rounded_full().bg(rgb(TEXT)).w(relative(at as f32))))
        .child(div().absolute().left_0().right(px(14.)).h(px(14.)).child(div().absolute().left(relative(at as f32)).size(px(14.)).rounded_full().bg(rgb(TEXT))))
}

/// What a source is drawn with and called, by the engine's id, whatever the system.
pub fn face(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "game_capture" => ("game", "game_capture"),
        "monitor_capture" | "xshm_input_v2" | "pipewire-screen-capture-source" => ("monitor", "monitor_capture"),
        "window_capture" | "xcomposite_input" => ("window", "window_capture"),
        "dshow_input" | "v4l2_input" => ("camera", "dshow_input"),
        "wasapi_input_capture" | "pulse_input_capture" => ("mic", "wasapi_input_capture"),
        "wasapi_output_capture" | "pulse_output_capture" => ("speaker", "wasapi_output_capture"),
        "wasapi_process_output_capture" => ("app", "wasapi_process_output_capture"),
        "image_source" => ("image", "image_source"),
        "slideshow" => ("images", "slideshow"),
        "ffmpeg_source" => ("film", "ffmpeg_source"),
        "text_gdiplus_v3" | "text_ft2_source_v2" => ("text", "text_gdiplus_v3"),
        "browser_source" => ("globe", "browser_source"),
        "color_source_v3" => ("palette", "color_source_v3"),
        _ => ("scene", "scene"),
    }
}
pub fn overlay_icon(o: Overlay) -> &'static str {
    match o {
        Overlay::Alerts => "bell",
        Overlay::Chat => "chat",
        Overlay::Activity => "list",
        Overlay::Goals => "target",
        Overlay::Quests => "flag",
        Overlay::Giveaway => "gift",
        Overlay::Loyalty => "star",
        Overlay::Music => "music",
        Overlay::Credits => "credits",
        Overlay::Emotes => "smile",
    }
}

pub fn dock(title: SharedString, side: Option<AnyElement>) -> Div {
    let head = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(44.))
        .pl(px(14.))
        .pr(px(8.))
        .border_b_1()
        .border_color(line())
        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::BOLD).child(title))
        .children(side);
    div().flex().flex_col().min_w_0().min_h_0().h_full().rounded(px(14.)).border_1().border_color(line()).bg(rgb(SURFACE)).overflow_hidden().child(head)
}
fn rows(id: &'static str) -> Stateful<Div> {
    div().id(id).flex_1().min_h_0().p(px(6.)).overflow_y_scroll().flex().flex_col()
}
/// Its actions show under the mouse, or when it is the chosen one.
fn row(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .group("row")
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .min_h(px(34.))
        .pl(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .map(|r| if on { r.bg(rgba(0x7452ee29)) } else { r.hover(|s| s.bg(rgba(0xffffff0a))) })
}
fn quiet(b: Stateful<Div>, on: bool) -> Stateful<Div> {
    b.when(!on, |b| b.opacity(0.).group_hover("row", |s| s.opacity(1.)))
}
fn name(text: impl Into<SharedString>) -> Div {
    div().flex_1().min_w_0().truncate().px(px(6.)).child(text.into())
}
fn badge(text: SharedString) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(10.))
        .rounded_full()
        .bg(rgba(0xf2645f21))
        .text_size(px(12.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(BAD))
        .child(div().size(px(7.)).rounded_full().bg(rgb(BAD)))
        .child(text)
}

impl Desk {
    // ---- Menus

    fn scene_menu(&self, name: &str, cx: &App) -> Vec<Entry> {
        let t = |key: &str| self.t(key);
        let c = &self.editor.collection;
        let Some(at) = c.scenes.iter().position(|s| s.name == name) else { return Vec::new() };
        let own = c.scenes[at].transition;
        let me = Rc::<str>::from(name);
        let does = |f: fn(&mut Editor, &str)| {
            let me = me.clone();
            move |d: &mut Desk, _: &mut Window, cx: &mut Context<Desk>| d.edit(cx, |e| f(e, &me))
        };
        let ms = own.as_ref().map_or(300, |o| o.ms);
        let mut transitions = vec![item(t("studio.sceneTransition.default"), does(|e, n| e.set_scene_transition(n, None))).checked(own.is_none()), Entry::Line];
        transitions.extend(TRANSITIONS.iter().map(|kind| {
            let me = me.clone();
            item(t(&format!("studio.tr.{kind}")), move |d, _, cx| d.edit(cx, |e| e.set_scene_transition(&me, Some((kind, ms)))))
                .checked(own.as_ref().is_some_and(|o| o.kind == *kind))
        }));
        let (rename, copy, remove, long) = (me.clone(), me.clone(), me.clone(), me.clone());
        let kind = own.as_ref().map(|o| o.kind);
        transitions.extend([
            Entry::Line,
            item(t("studio.sceneTransition.ms"), move |d, window, cx| {
                let (scene, Some(kind)) = (long.clone(), kind) else { return };
                d.ask_name(d.t("studio.sceneTransition.ms"), d.t("studio.trMs"), &ms.to_string(), window, cx, move |d, text, cx| {
                    if let Ok(ms) = text.parse() {
                        d.edit(cx, |e| e.set_scene_transition(&scene, Some((kind, ms))));
                    }
                });
            })
            .when(kind.is_some()),
        ]);
        vec![
            item(t("studio.rename"), move |d, window, cx| d.ask_rename(&rename, window, cx)),
            item(t("studio.duplicate"), move |d, window, cx| {
                let from = copy.clone();
                d.ask_name(d.t("studio.duplicate"), d.t("studio.sceneName"), &copy, window, cx, move |d, name, cx| d.edit(cx, |e| e.duplicate_scene(&from, &name)));
            }),
            Entry::Line,
            Entry::More(t("studio.sceneTransition"), transitions),
            Entry::Line,
            Entry::More(t("studio.proj.open"), self.projector_menu(&Shows::Only(c.scenes[at].id.clone()), cx)),
            Entry::Line,
            item(t("studio.up"), does(|e, n| e.move_scene(n, true))).when(at > 0),
            item(t("studio.down"), does(|e, n| e.move_scene(n, false))).when(at + 1 < c.scenes.len()),
            Entry::Line,
            item(t("studio.removeScene"), move |d, window, cx| {
                let name = remove.clone();
                d.ask(d.t("studio.removeScene"), d.t_with("studio.confirmRemoveScene", &[("name", &remove)]), window, cx, move |d, cx| d.edit(cx, |e| e.remove_scene(&name)));
            })
            .when(c.scenes.len() > 1),
        ]
    }

    pub(super) fn item_menu(&self, id: u32, cx: &App) -> Vec<Entry> {
        let t = |key: &str| self.t(key);
        let e = &self.editor;
        let Some(it) = e.item(id) else { return Vec::new() };
        let (scene, alerts) = (e.scene_named(&it.source).is_some(), e.is_alerts(it));
        let overlay = e.source(&it.source).is_some_and(|s| s.trigglow.is_some());
        let does = |key: &str, f: fn(&mut Editor, u32)| item(t(key), move |d, _, cx| d.edit(cx, |e| f(e, id)));
        let turn = |key: &str, how: Arrange| item(t(key), move |d, _, cx| d.edit(cx, |e| e.arrange(id, how))).when(!alerts || matches!(how, Arrange::Reset | Arrange::Fit));
        let source: Rc<str> = it.source.as_str().into();
        let mut folders = vec![item(t("studio.folder.new"), move |d, window, cx| {
            d.ask_name(d.t("studio.folder.new"), d.t("studio.folder.name"), &d.t("studio.folder.defaultName"), window, cx, move |d, name, cx| {
                let picked: Vec<u32> = if d.editor.selected.contains(&id) { d.editor.selected.iter().copied().collect() } else { vec![id] };
                d.edit(cx, |e| e.add_folder(&picked, &name));
            });
        })];
        if !e.scene().folders.is_empty() {
            folders.push(Entry::Line);
        }
        folders.extend(e.scene().folders.iter().map(|f| {
            let to = f.id.clone();
            item(f.name.clone(), move |d, _, cx| d.edit(cx, |e| e.set_item_folder(id, Some(&to)))).checked(it.folder.as_ref() == Some(&f.id))
        }));
        if it.folder.is_some() {
            folders.extend([Entry::Line, does("studio.folder.out", |e, id| e.set_item_folder(id, None))]);
        }
        let (rename, filters, copy, paste) = (source.clone(), source.clone(), source.clone(), source.clone());
        let (locked, visible) = (it.locked, it.visible);
        let shown = e.scene_named(&it.source).map(|s| &s.id).or(e.source(&it.source).map(|s| &s.id)).cloned().unwrap_or_default();
        vec![
            item(t(if scene { "studio.openScene" } else { "studio.props" }), move |d, window, cx| d.open_item(id, window, cx)),
            item(t("studio.filters"), move |d, window, cx| d.open_filters(&filters, window, cx)).when(!scene),
            Entry::Line,
            item(t("studio.rename"), move |d, window, cx| d.ask_rename(&rename, window, cx)),
            does("studio.duplicate", |e, id| e.duplicate_item(id)).when(!scene && !overlay),
            Entry::Line,
            Entry::More(
                t("studio.transform"),
                vec![
                    item(t("studio.tf.edit"), move |d, window, cx| d.open_transform(id, window, cx)),
                    turn("studio.tf.reset", Arrange::Reset),
                    Entry::Line,
                    turn("studio.tf.rotateCw", Arrange::RotateRight),
                    turn("studio.tf.rotateCcw", Arrange::RotateLeft),
                    turn("studio.tf.rotate180", Arrange::Rotate180),
                    Entry::Line,
                    turn("studio.tf.flipH", Arrange::FlipAcross),
                    turn("studio.tf.flipV", Arrange::FlipDown),
                    Entry::Line,
                    turn("studio.tf.fit", Arrange::Fit),
                    turn("studio.tf.stretch", Arrange::Stretch),
                    turn("studio.tf.center", Arrange::Centre),
                    turn("studio.tf.centerV", Arrange::CentreDown),
                    turn("studio.tf.centerH", Arrange::CentreAcross),
                    Entry::Line,
                    item(t("studio.tf.copy"), move |d, _, _| d.copied_transform = d.editor.transform(id)),
                    item(t("studio.tf.paste"), move |d, _, cx| {
                        if let Some(to) = d.copied_transform {
                            d.edit(cx, |e| e.set_transform(id, to, ""));
                        }
                    })
                    .when(self.copied_transform.is_some()),
                ],
            ),
            Entry::More(
                t("studio.order"),
                vec![
                    does("studio.up", |e, id| e.move_item(id, Move::Up)),
                    does("studio.down", |e, id| e.move_item(id, Move::Down)),
                    does("studio.toTop", |e, id| e.move_item(id, Move::Top)),
                    does("studio.toBottom", |e, id| e.move_item(id, Move::Bottom)),
                ],
            ),
            Entry::More(t("studio.folder"), folders),
            item(t("studio.lock"), move |d, _, cx| d.edit(cx, |e| e.set_locked(id, !locked))).checked(locked),
            item(t("studio.visible"), move |d, _, cx| d.edit(cx, |e| e.set_visible(id, !visible))).checked(visible),
            Entry::Line,
            Entry::More(t("studio.proj.open"), self.projector_menu(&Shows::Only(shown), cx)),
            Entry::Line,
            item(t("studio.copyFilters"), move |d, _, _| d.copied_filters = Some(copy.to_string())).when(!scene),
            item(t("studio.pasteFilters"), move |d, _, cx| {
                if let Some(from) = d.copied_filters.clone() {
                    d.edit(cx, |e| e.paste_filters(&from, &paste));
                }
            })
            .when(!scene && self.copied_filters.as_ref().is_some_and(|f| **f != *source)),
            Entry::Line,
            item(t("studio.remove"), move |d, window, cx| d.ask_remove(vec![id], window, cx)),
        ]
    }

    fn folder_menu(&self, id: &str, called: &str) -> Vec<Entry> {
        let (me, called, all) = (id.to_owned(), called.to_owned(), id.to_owned());
        vec![
            item(self.t("studio.rename"), move |d, window, cx| {
                let me = me.clone();
                d.ask_name(d.t("studio.rename"), d.t("studio.folder.name"), &called, window, cx, move |d, name, cx| d.edit(cx, |e| e.rename_folder(&me, &name)));
            }),
            item(self.t("studio.folder.ungroup"), move |d, _, cx| d.edit(cx, |e| e.folder(&all, FolderAction::Ungroup))),
        ]
    }

    fn mixer_menu(&self, source: &str) -> Vec<Entry> {
        let (filters, rename) = (source.to_owned(), source.to_owned());
        vec![
            item(self.t("studio.audioAdvanced"), |d, window, cx| d.open_audio(window, cx)),
            item(self.t("studio.filters"), move |d, window, cx| d.open_filters(&filters, window, cx)),
            item(self.t("studio.rename"), move |d, window, cx| d.ask_rename(&rename, window, cx)),
        ]
    }

    fn collections_menu(&self) -> Vec<Entry> {
        let one = |c: &studio_services::broadcast::Saved| {
            let id = c.id.clone();
            item(c.name.clone(), move |d, _, cx| {
                if d.files.open != id {
                    d.reopen(|f| f.switch(&id), cx);
                }
            })
            .checked(c.id == self.files.open)
        };
        self.files.list.iter().map(one).collect()
    }
    fn collection_menu(&self) -> Vec<Entry> {
        let t = |key: &str| self.t(key);
        let now = self.files.list.iter().find(|c| c.id == self.files.open).map(|c| c.name.clone()).unwrap_or_default();
        let add = |key: &'static str, copy: bool| {
            let now = if copy { now.clone() } else { String::new() };
            item(t(key), move |d, window, cx| {
                d.ask_name(d.t(key), d.t("studio.col.name"), &now, window, cx, move |d, name, cx| {
                    let copied = copy.then(|| d.editor.collection.clone());
                    d.reopen(|f| f.add(&name, copied.as_ref()), cx);
                });
            })
        };
        let mut all = vec![
            add("studio.col.new", false),
            add("studio.col.duplicate", true),
            item(t("studio.rename"), {
                let now = now.clone();
                move |d, window, cx| {
                    d.ask_name(d.t("studio.rename"), d.t("studio.col.name"), &now, window, cx, |d, name, cx| {
                        let id = d.files.open.clone();
                        let _ = d.files.rename(&id, &name);
                        cx.notify();
                    });
                }
            }),
        ];
        let others: Vec<_> = self.files.list.iter().filter(|c| c.id != self.files.open).cloned().collect();
        if !others.is_empty() {
            let remove = others.into_iter().map(|c| {
                item(c.name.clone(), move |d, window, cx| {
                    let id = c.id.clone();
                    d.ask(d.t("studio.col.remove"), d.t_with("studio.col.removeAsk", &[("name", &c.name)]), window, cx, move |d, cx| {
                        let _ = d.files.remove(&id);
                        cx.notify();
                    });
                })
            });
            all.extend([Entry::Line, Entry::More(t("studio.col.remove"), remove.collect())]);
        }
        all
    }

    fn ask_rename(&mut self, now: &str, window: &Window, cx: &mut Context<Self>) {
        let from = now.to_owned();
        self.ask_name(self.t("studio.rename"), self.t("studio.sourceName"), now, window, cx, move |d, name, cx| {
            d.edit(cx, |e| e.rename(&from, &name));
        });
    }
    fn ask_remove(&mut self, ids: Vec<u32>, window: &Window, cx: &mut Context<Self>) {
        let names: Vec<_> = ids.iter().filter_map(|id| self.editor.item(*id)).map(|i| i.source.clone()).collect();
        if !names.is_empty() {
            self.ask(self.t("studio.remove"), self.t_with("studio.confirmRemove", &[("name", &names.join(", "))]), window, cx, move |d, cx| d.edit(cx, |e| e.remove_items(&ids)));
        }
    }
    pub(super) fn remove_selected(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.ask_remove(self.editor.selected.iter().copied().collect(), window, cx);
    }

    /// A scene inside this one opens as itself.
    pub(super) fn open_item(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.editor.item(id).map(|i| i.source.clone()) else { return };
        if self.editor.scene_named(&source).is_some() {
            self.edit(cx, |e| e.select_scene(&source));
        } else if let Some(overlay) = self.editor.source(&source).and_then(|s| s.trigglow) {
            self.open_overlay(overlay, window, cx);
        } else {
            self.open_properties(&source, window, cx);
        }
    }

    // ---- The screen

    fn top(&self, cx: &mut Context<Self>) -> Div {
        let t = |key: &str| self.t(key);
        let on = matches!(self.power, Power::On);
        let s = &self.stats;
        let mut numbers = format!("{} fps · CPU {:.1}% · {} MB", s.fps.round(), s.cpu, s.memory / 1_048_576);
        if self.live {
            numbers += &format!(" · {} kbps · {}", s.stream_kbps, self.t_with("studio.dropped", &[("n", &s.dropped.0.to_string())]));
        }
        let studio_mode = self.editor.program.is_some();
        let dot = |round: bool| div().size(px(8.)).map(|d| if round { d.rounded_full().bg(rgb(DANGER)) } else { d.rounded(px(2.)).bg(rgb(0xffd9d7)) });
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(16.))
            .min_h(px(40.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_w_0()
                    .child(div().min_w_0().truncate().text_size(px(18.)).font_weight(FontWeight::BOLD).child(self.editor.scene().name.clone()))
                    .when(self.live, |d| d.child(badge(t("studio.liveBadge"))))
                    .when(self.recording, |d| d.child(badge(t("studio.recording")))),
            )
            .child(
                div()
                    .id("message")
                    .role(Role::Status)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(if self.message.1 { rgb(BAD).into() } else { Hsla::from(mute()) })
                    .child(self.message.0.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("stats")
                            .role(Role::Button)
                            .aria_label(t("studio.stats"))
                            .px(px(6.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(mute())
                            .hover(|s| s.bg(rgb(RAISED)).text_color(rgb(TEXT)))
                            .on_click(cx.listener(|d, _, window, cx| d.open_stats(window, cx)))
                            .child(if on { numbers } else { String::new() }),
                    )
                    .child(
                        icon_btn("projectors", "monitor", t("studio.proj.title"), 36.)
                            .on_click(cx.listener(|d, e: &ClickEvent, window, cx| d.open_menu(d.projectors_menu(cx), e.position(), window, cx))),
                    )
                    .child(
                        icon_btn("docks", "sidebar", t("studio.docks"), 36.)
                            .on_click(cx.listener(|d, e: &ClickEvent, window, cx| d.open_menu(d.docks_menu(), e.position(), window, cx))),
                    )
                    .child(icon_btn("settings", "settings", t("studio.settings"), 36.).on_click(cx.listener(|_, _, _, cx| cx.emit(super::Settings))))
                    .child(
                        btn("studio-mode", on)
                            .when(studio_mode, |b| b.bg(rgba(0xa18aff29)).border_color(rgba(0xa18aff8c)).text_color(rgb(0xe6deff)))
                            .child(t("studio.sm.mode"))
                            .on_click(cx.listener(move |d, _, _, cx| d.edit(cx, |e| e.set_studio_mode(!studio_mode)))),
                    )
                    .children(self.delay_words().map(|(words, on)| {
                        btn("delay", true)
                            .when(on, |b| b.bg(rgba(0xa18aff29)).border_color(rgba(0xa18aff8c)).text_color(rgb(0xe6deff)))
                            .aria_toggled(if on { Toggled::True } else { Toggled::False })
                            .child(words)
                            .on_click(cx.listener(|d, _, _, cx| d.toggle_delay(cx)))
                    }))
                    .map(|a| {
                        if self.recording {
                            a.child(btn_danger("rec").child(dot(false)).child(t("studio.recordStop")).on_click(cx.listener(|d, _, _, _| d.record(false))))
                        } else {
                            a.child(btn("rec", on).child(dot(true)).child(t("studio.record")).on_click(cx.listener(move |d, _, _, cx| {
                                d.record(on);
                                cx.notify();
                            })))
                        }
                    })
                    .map(|a| {
                        if self.live {
                            a.child(btn_danger("go").child(t("studio.stop")).on_click(cx.listener(|d, _, _, _| d.stop_stream())))
                        } else {
                            let can = on && !self.starting;
                            a.child(btn_primary("go", can).child(t("studio.golive")).when(can, |b| b.on_click(cx.listener(|d, _, _, cx| d.go_live(cx)))))
                        }
                    }),
            )
    }

    /// Where the engine draws, and the mouse on it.
    fn picture(&self, which: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let desk = cx.entity();
        let cursor = match self.cursor {
            Cursor::Arrow => CursorStyle::Arrow,
            Cursor::Move => CursorStyle::ClosedHand,
            Cursor::Resize(Handle(0, _)) => CursorStyle::ResizeUpDown,
            Cursor::Resize(Handle(_, 0)) => CursorStyle::ResizeLeftRight,
            Cursor::Resize(Handle(a, b)) if a == b => CursorStyle::ResizeUpLeftDownRight,
            Cursor::Resize(_) => CursorStyle::ResizeUpRightDownLeft,
        };
        let placed = desk.clone();
        canvas(
            move |b, window, cx| {
                let at = physical(b, window);
                placed.update(cx, |d, _| d.place(which, Some(at), window));
                window.insert_hitbox(b, HitboxBehavior::Normal)
            },
            move |b, hitbox, window, _| {
                if which != PREVIEW {
                    return;
                }
                window.set_cursor_style(cursor, &hitbox);
                let (down, moved, up, over) = (desk.clone(), desk.clone(), desk, hitbox.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && over.is_hovered(window) {
                        down.update(cx, |d, cx| d.press(e, b, window, cx));
                    }
                });
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() && (hitbox.is_hovered(window) || moved.read(cx).mouse.dragging()) {
                        moved.update(cx, |d, cx| d.moved(e, b, window.scale_factor(), cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        up.update(cx, |d, cx| d.release(cx));
                    }
                });
            },
        )
        .size_full()
    }

    fn stage(&self, cx: &mut Context<Self>) -> Div {
        let stage = div().flex_1().min_h(px(160.)).flex().rounded(px(14.)).border_1().border_color(line()).bg(rgb(STAGE)).overflow_hidden();
        match &self.power {
            Power::Starting => stage.items_center().justify_center().child(spinner("starting", 24.)),
            Power::Off(e) => stage.items_center().justify_center().text_color(rgb(BAD)).text_size(px(13.)).child(self.t_with("studio.err.generic", &[("error", e)])),
            Power::On => {
                // Its corners are the engine's: square, inside ours.
                let half = |which, cx: &mut Context<Self>| div().flex_1().min_w_0().p(px(4.)).child(self.picture(which, cx));
                let ahead = self.editor.program.as_ref().is_some_and(|p| *p != self.editor.scene().id);
                stage.child(half(PREVIEW, cx)).when(self.editor.program.is_some(), |s| {
                    let go = btn_primary("transition", ahead).child(self.t("studio.sm.transition"));
                    let go = go.when(ahead, |b| {
                        b.on_click(cx.listener(|d, _, _, cx| {
                            d.edit(cx, |e| e.send_to_program());
                        }))
                    });
                    s.child(div().flex().flex_none().items_center().px(px(10.)).border_l_1().border_r_1().border_color(line()).child(go)).child(half(PROGRAM, cx))
                })
            }
        }
    }

    fn scenes(&self, cx: &mut Context<Self>) -> Div {
        let t = |key: &str| self.t(key);
        let c = &self.editor.collection;
        let add = icon_btn("add-scene", "plus", t("studio.addScene"), 32.).on_click(cx.listener(|d, _, window, cx| {
            let new = d.t("studio.newScene");
            d.ask_name(new.clone(), d.t("studio.sceneName"), &new, window, cx, |d, name, cx| drop(d.edit(cx, |e| e.add_scene(&name))));
        }));
        let open = self.files.list.iter().find(|c| c.id == self.files.open).map(|c| c.name.clone()).unwrap_or_default();
        let list = c.scenes.iter().enumerate().map(|(i, s)| {
            let on = s.name == c.current;
            let [pick, twice, right, more] = [(); 4].map(|()| s.name.clone());
            row(i, on)
                .role(Role::ListBoxOption)
                .aria_selected(on)
                .child(name(s.name.clone()))
                .child(quiet(icon_btn("more", "more", t("studio.more"), 28.), on).on_click(cx.listener(move |d, e: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    d.open_menu(d.scene_menu(&more, cx), e.position(), window, cx);
                })))
                .on_click(cx.listener(move |d, e: &ClickEvent, window, cx| {
                    if e.click_count() == 2 {
                        d.ask_rename(&twice, window, cx);
                    } else {
                        d.edit(cx, |e| e.select_scene(&pick));
                    }
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |d, e: &MouseDownEvent, window, cx| d.open_menu(d.scene_menu(&right, cx), e.position, window, cx)))
        });
        let picked = div()
            .id("collection")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .h(px(34.))
            .px(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(line())
            .bg(rgb(DEEP))
            .text_size(px(13.))
            .cursor_pointer()
            .hover(|s| s.border_color(line_strong()))
            .role(Role::ComboBox)
            .aria_label(t("studio.col.title"))
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_color(rgb(ACCENT)))
            .child(div().flex_1().min_w_0().truncate().child(open))
            .child(icon("chevron-down", 14., mute()))
            .on_click(cx.listener(|d, e: &ClickEvent, window, cx| d.open_menu(d.collections_menu(), e.position(), window, cx)));
        dock(t("studio.scenes"), Some(add.into_any_element()))
            .child(
                div().flex().items_center().gap(px(6.)).pt(px(8.)).pb(px(4.)).pl(px(8.)).pr(px(8.)).child(picked).child(
                    icon_btn("collection-menu", "more", t("studio.col.title"), 32.)
                        .on_click(cx.listener(|d, e: &ClickEvent, window, cx| d.open_menu(d.collection_menu(), e.position(), window, cx))),
                ),
            )
            .child(rows("scenes").role(Role::ListBox).children(list))
    }

    fn sources(&self, cx: &mut Context<Self>) -> Div {
        let t = |key: &str| self.t(key);
        let scene = self.editor.scene();
        let add = icon_btn("add-source", "plus", t("studio.addSource"), 32.).on_click(cx.listener(|d, _, window, cx| d.pick_source(window, cx)));
        let mut list = Vec::new();
        let mut last: Option<&str> = None;
        // On top in the picture, on top here.
        for it in scene.items.iter().rev() {
            let folder = scene.folders.iter().find(|f| Some(&f.id) == it.folder.as_ref());
            if let Some(f) = folder.filter(|f| last != Some(f.id.as_str())) {
                list.push(self.folder_row(f, cx).into_any_element());
            }
            last = folder.map(|f| f.id.as_str());
            if folder.is_none_or(|f| !f.closed) {
                list.push(self.item_row(it, folder.is_some(), cx).into_any_element());
            }
        }
        dock(t("studio.sources"), Some(add.into_any_element())).map(|d| {
            if list.is_empty() {
                d.child(div().px(px(14.)).py(px(10.)).text_size(px(13.)).text_color(mute()).child(t("studio.emptyScene")))
            } else {
                d.child(rows("sources").children(list))
            }
        })
    }

    fn item_row(&self, it: &Item, inside: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = |key: &str| self.t(key);
        let (id, on, locked, visible) = (it.id, self.editor.selected.contains(&it.id), it.locked, it.visible);
        let drawn = self.editor.source(&it.source).map_or("scene", |s| s.trigglow.map_or_else(|| face(&s.kind).0, overlay_icon));
        row(("item", id as usize), on)
            .when(inside, |r| r.pl(px(26.)))
            .child(icon(drawn, 16., if visible { rgb(TEXT).into() } else { Hsla::from(mute()) }))
            .child(name(it.source.clone()).when(!visible, |n| n.text_color(mute())))
            .child(quiet(icon_btn("more", "more", t("studio.more"), 28.), on).on_click(cx.listener(move |d, e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                d.item_menu_at(id, e.position(), window, cx);
            })))
            .child(quiet(icon_btn("lock", if locked { "lock" } else { "unlock" }, t(if locked { "studio.unlock" } else { "studio.lock" }), 28.), on || locked).on_click(
                cx.listener(move |d, _, _, cx| {
                    cx.stop_propagation();
                    d.edit(cx, |e| e.set_locked(id, !locked));
                }),
            ))
            .child(icon_btn("eye", if visible { "eye" } else { "eye-off" }, t(if visible { "studio.hide" } else { "studio.show" }), 28.).on_click(cx.listener(
                move |d, _, _, cx| {
                    cx.stop_propagation();
                    d.edit(cx, |e| e.set_visible(id, !visible));
                },
            )))
            .on_click(cx.listener(move |d, e: &ClickEvent, window, cx| {
                if e.click_count() == 2 {
                    return d.open_item(id, window, cx);
                }
                d.editor.select(Some(id), e.modifiers().control);
                d.mark();
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |d, e: &MouseDownEvent, window, cx| d.item_menu_at(id, e.position, window, cx)))
    }
    fn item_menu_at(&mut self, id: u32, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editor.selected.contains(&id) {
            self.editor.select(Some(id), false);
            self.mark();
        }
        self.open_menu(self.item_menu(id, cx), at, window, cx);
        cx.notify();
    }

    fn folder_row(&self, f: &studio_core::studio::scenes::Folder, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = |key: &str| self.t(key);
        let inside = || self.editor.scene().items.iter().filter(|i| i.folder.as_ref() == Some(&f.id));
        let (hidden, locked) = (inside().all(|i| !i.visible), inside().all(|i| i.locked));
        let [fold, lock, eye, more, right] = [(); 5].map(|()| f.id.clone());
        let [called, called_too] = [(); 2].map(|()| f.name.clone());
        row(SharedString::from(f.id.clone()), false)
            .font_weight(FontWeight::SEMIBOLD)
            .aria_expanded(!f.closed)
            .child(icon(if f.closed { "chevron-right" } else { "chevron-down" }, 16., mute()))
            .child(name(f.name.clone()))
            .child(quiet(icon_btn("more", "more", t("studio.more"), 28.), false).on_click(cx.listener(move |d, e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                d.open_menu(d.folder_menu(&more, &called), e.position(), window, cx);
            })))
            .child(quiet(icon_btn("lock", if locked { "lock" } else { "unlock" }, t(if locked { "studio.unlock" } else { "studio.lock" }), 28.), locked).on_click(cx.listener(
                move |d, _, _, cx| {
                    cx.stop_propagation();
                    d.edit(cx, |e| e.folder(&lock, FolderAction::Lock(!locked)));
                },
            )))
            .child(icon_btn("eye", if hidden { "eye-off" } else { "eye" }, t(if hidden { "studio.show" } else { "studio.hide" }), 28.).on_click(cx.listener(move |d, _, _, cx| {
                cx.stop_propagation();
                d.edit(cx, |e| e.folder(&eye, FolderAction::Show(hidden)));
            })))
            .on_click(cx.listener(move |d, _, _, cx| d.edit(cx, |e| e.folder(&fold, FolderAction::Fold))))
            .on_mouse_down(MouseButton::Right, cx.listener(move |d, e: &MouseDownEvent, window, cx| d.open_menu(d.folder_menu(&right, &called_too), e.position, window, cx)))
    }

    fn mixer(&self, cx: &mut Context<Self>) -> Div {
        let list: Vec<_> = self.editor.mixer().map(|s| self.channel(s, cx)).collect();
        dock(self.t("studio.mixer"), None).child(rows("mixer").children(list))
    }
    fn channel(&self, s: &Source, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = |key: &str| self.t(key);
        let db = self.levels.get(&s.id).copied().unwrap_or(f32::NEG_INFINITY);
        let color = if db > -9. {
            DANGER
        } else if db > -20. {
            0xe8b44c
        } else {
            OK
        };
        let (muted, desk) = (s.muted, cx.weak_entity());
        let [slid, mute_name, more, right] = [(); 4].map(|()| s.name.clone());
        let meter = div()
            .h(px(5.))
            .rounded(px(3.))
            .bg(rgba(0xffffff12))
            .overflow_hidden()
            .child(div().h_full().rounded(px(3.)).bg(rgb(color)).when(muted, |b| b.opacity(0.35)).w(relative(((db + 60.) / 60.).clamp(0., 1.))));
        let volume = slider("volume", s.name.clone().into(), db_to_slider(volume_to_db(s.volume)), move |at, _, cx| {
            let _ = desk.update(cx, |d, cx| d.edit(cx, |e| e.set_slider(&slid, at)));
        });
        div()
            .id(SharedString::from(s.id.clone()))
            .group("row")
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pt(px(6.))
            .pb(px(4.))
            .pl(px(10.))
            .pr(px(4.))
            .rounded(px(8.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .hover(|r| r.bg(rgba(0xffffff0a)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(20.))
                    .child(div().flex_1().min_w_0().truncate().when(muted, |n| n.text_color(mute())).child(s.name.clone()))
                    .when(s.monitoring.is_some(), |r| r.child(icon("headphones", 14., mute()))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(div().flex_1().min_w_0().pr(px(6.)).flex().flex_col().gap(px(3.)).child(meter).child(volume.when(muted, |v| v.opacity(0.45))))
                    .child(icon_btn("mute", if muted { "mute" } else { "volume" }, t(if muted { "studio.unmute" } else { "studio.mute" }), 28.).on_click(cx.listener(
                        move |d, _, _, cx| {
                            d.edit(cx, |e| e.set_muted(&mute_name, !muted));
                        },
                    )))
                    .child(
                        quiet(icon_btn("more", "more", t("studio.more"), 28.), false)
                            .on_click(cx.listener(move |d, e: &ClickEvent, window, cx| d.open_menu(d.mixer_menu(&more), e.position(), window, cx))),
                    ),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(move |d, e: &MouseDownEvent, window, cx| d.open_menu(d.mixer_menu(&right), e.position, window, cx)))
    }
}

impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let beside = self.docks_column(window, cx);
        let share = |k: f32, d: Div| {
            let mut d = d.flex_basis(px(0.));
            d.style().flex_grow = Some(k);
            d
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .capture_any_mouse_down(cx.listener(|d, _, _, cx| {
                if d.menus.is_open() {
                    d.close_menus(cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(16.))
            .pt(px(12.))
            .pb(px(16.))
            .text_size(px(14.))
            .child(self.top(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(12.)).child(self.stage(cx)).child(
                        div().flex_none().h(px(236.)).flex().gap(px(12.)).child(share(0.8, self.scenes(cx))).child(share(1.2, self.sources(cx))).child(share(1.2, self.mixer(cx))),
                    ))
                    .children(beside),
            )
    }
}
