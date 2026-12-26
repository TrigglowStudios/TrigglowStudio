//! The editor's dialogs: windows of their own over ours, for the same reason as its menus.
use super::Desk;
use super::view::{btn, btn_primary};
use crate::field::{Field, FieldEvent};
use crate::shell::{Escape, NextField, PreviousField};
use crate::ui::*;
use crate::widgets::label;
use gpui::prelude::*;
use gpui::*;

/// The title bar and what is under it.
struct Frame {
    title: SharedString,
    body: AnyView,
    focus: FocusHandle,
}

pub const HEAD: f32 = 40.;

impl Desk {
    /// `wide` by `tall`, in the middle of the editor.
    pub fn open_dialog<V: Render>(
        &mut self,
        title: SharedString,
        (wide, tall): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) {
        let sized = size(px(wide), px(tall));
        let ours = window.bounds();
        let at = point(ours.center().x - sized.width / 2., (ours.center().y - sized.height / 2.).max(px(0.)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(at, sized))),
            titlebar: Some(TitlebarOptions { title: Some(title.clone()), appears_transparent: true, traffic_light_position: None }),
            kind: WindowKind::Dialog,
            is_minimizable: false,
            window_min_size: Some(size(px(wide.min(400.)), px(tall.min(200.)))),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("com.trigglow.desktop".into()),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            window.activate_window();
            let body = cx.new(|cx| build(window, cx)).into();
            let focus = cx.focus_handle();
            // Something has to have it for the keys to work.
            if window.focused(cx).is_none() {
                window.focus(&focus, cx);
            }
            cx.new(|_| Frame { title, body, focus })
        })
        .detach_and_log_err(cx);
    }

    pub fn ask_name(
        &mut self,
        title: SharedString,
        what: SharedString,
        now: &str,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, String, &mut Context<Desk>) + 'static,
    ) {
        let (desk, now, words) = (cx.weak_entity(), now.to_owned(), (self.t("studio.cancel"), self.t("studio.ok")));
        self.open_dialog(title, (440., 210.), window, cx, move |window, cx| {
            let field = cx.new(|cx| Field::new(&now, 2000, window, cx));
            field.update(cx, |f, cx| {
                f.set_label(what.clone());
                f.select_all(cx);
                window.focus(&f.focus_handle(cx), cx);
            });
            cx.subscribe_in(&field, window, |a: &mut Name, _, e, window, cx| {
                if *e == FieldEvent::Entered {
                    a.done(window, cx);
                }
            })
            .detach();
            Name { desk, what, words, field, then: Some(Box::new(then)) }
        });
    }

    pub fn ask(&mut self, title: SharedString, text: SharedString, window: &Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Desk, &mut Context<Desk>) + 'static) {
        let (desk, words) = (cx.weak_entity(), (self.t("studio.cancel"), self.t("studio.ok")));
        self.open_dialog(title, (440., 200.), window, cx, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Confirm { desk, text, words, focus, then: Some(Box::new(then)) }
        });
    }
}

impl Render for Frame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(SURFACE))
            .border_1()
            .border_color(line_strong())
            .text_color(rgb(TEXT))
            .font_family(FONT)
            .text_size(px(14.))
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .on_action(|_: &Escape, window, _| window.remove_window())
            .child(
                div()
                    .flex_none()
                    .h(px(HEAD))
                    .flex()
                    .items_center()
                    .pl(px(16.))
                    .border_b_1()
                    .border_color(line())
                    .window_control_area(WindowControlArea::Drag)
                    .when(cfg!(not(windows)), |b| b.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::BOLD).child(self.title.clone()))
                    .child(
                        div()
                            .id("close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(46.))
                            .h_full()
                            .occlude()
                            .window_control_area(WindowControlArea::Close)
                            .hover(|s| s.bg(rgb(0xc42b1c)))
                            .role(Role::Button)
                            .child(icon("cross", 16., rgb(0xa8a29c)))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.body.clone()))
    }
}

/// The buttons at the bottom, on the right.
pub fn foot() -> Div {
    div().flex_none().flex().justify_end().gap(px(8.)).px(px(16.)).py(px(12.)).border_t_1().border_color(line())
}

type Named = Box<dyn FnOnce(&mut Desk, String, &mut Context<Desk>)>;
struct Name {
    desk: WeakEntity<Desk>,
    what: SharedString,
    words: (SharedString, SharedString),
    field: Entity<Field>,
    then: Option<Named>,
}
impl Name {
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().trim().to_owned();
        if let Some(then) = self.then.take().filter(|_| !text.is_empty()) {
            let _ = self.desk.update(cx, |d, cx| then(d, text, cx));
        }
        window.remove_window();
    }
}
impl Render for Name {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().flex_col().child(div().flex_1().flex().flex_col().justify_center().px(px(16.)).child(label(self.what.clone())).child(self.field.clone())).child(
            foot()
                .child(btn("cancel", true).on_click(|_, window, _| window.remove_window()).child(self.words.0.clone()))
                .child(btn_primary("ok", true).on_click(cx.listener(|a, _, window, cx| a.done(window, cx))).child(self.words.1.clone())),
        )
    }
}

type Confirmed = Box<dyn FnOnce(&mut Desk, &mut Context<Desk>)>;
struct Confirm {
    desk: WeakEntity<Desk>,
    text: SharedString,
    words: (SharedString, SharedString),
    focus: FocusHandle,
    then: Option<Confirmed>,
}
impl Confirm {
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(then) = self.then.take() {
            let _ = self.desk.update(cx, then);
        }
        window.remove_window();
    }
}
impl Render for Confirm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|a, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" {
                    a.done(window, cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().flex().items_center().px(px(16.)).line_height(px(20.)).child(div().w_full().child(self.text.clone())))
            .child(
                foot()
                    .child(btn("cancel", true).on_click(|_, window, _| window.remove_window()).child(self.words.0.clone()))
                    .child(btn_primary("ok", true).on_click(cx.listener(|a, _, window, cx| a.done(window, cx))).child(self.words.1.clone())),
            )
    }
}
