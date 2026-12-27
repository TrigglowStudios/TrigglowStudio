//! The pieces the screens are made of.
use crate::field::Field;
use crate::shell::Shell;
use crate::ui::*;
use gpui::prelude::*;
use gpui::*;

pub struct Select {
    pub id: &'static str,
    pub label: SharedString,
    pub options: Vec<SharedString>,
    pub now: Option<usize>,
    pub on: bool,
    /// The language's, with its globe.
    pub pill: bool,
}

/// How a message reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Plain,
    Ok,
    Warn,
    Bad,
}

pub fn card() -> Div {
    div().w_full().flex().flex_col().px(px(20.)).py(px(16.)).rounded(px(14.)).bg(rgb(SURFACE)).border_1().border_color(line())
}
pub fn heading(text: SharedString) -> Div {
    div().mb(px(2.)).text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(text)
}
pub fn hint(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).line_height(px(17.)).text_color(mute()).child(text.into())
}
pub fn label(text: SharedString) -> Div {
    div().mb(px(6.)).text_size(px(13.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(rgba(0xefe9e1c7)).child(text)
}
/// A field with its name over it.
pub fn labelled(text: SharedString, field: impl IntoElement) -> Div {
    div().flex_1().min_w_0().child(label(text)).child(field)
}
pub fn named(text: SharedString, field: &Entity<Field>, cx: &mut App) -> Div {
    field.update(cx, |f, _| f.set_label(text.clone()));
    labelled(text, field.clone())
}
pub fn status(text: SharedString, tone: Tone) -> Stateful<Div> {
    let color = match tone {
        Tone::Ok => rgb(OK),
        Tone::Bad => rgb(DANGER),
        _ => mute(),
    };
    div().id("status").role(Role::Status).text_size(px(13.)).line_height(px(18.)).text_color(color).child(text)
}
pub fn callout(text: SharedString, tone: Tone) -> Stateful<Div> {
    let (edge, back) = match tone {
        Tone::Plain => (line(), rgba(0xffffff08)),
        Tone::Ok => (rgba(0x5fd68a66), rgba(0x5fd68a14)),
        Tone::Warn => (rgba(0xf4b54566), rgba(0xf4b54514)),
        Tone::Bad => (rgba(0xf2645f73), rgba(0xf2645f14)),
    };
    div().id("callout").role(Role::Status).px(px(14.)).py(px(12.)).rounded(px(10.)).bg(back).border_1().border_color(edge).text_size(px(14.)).line_height(px(20.)).child(text)
}
pub fn dot(color: impl Into<Hsla>) -> Div {
    div().flex_none().size(px(8.)).rounded_full().bg(color.into())
}
/// A line between two rows.
pub fn rule() -> Div {
    div().w_full().h(px(1.)).bg(line())
}
/// One of a few ways of doing something, side by side.
pub fn option(id: &'static str, on: bool, name: SharedString, under: Option<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .px(px(14.))
        .py(px(11.))
        .rounded(px(10.))
        .border_1()
        .map(|b| if on { b.border_color(rgb(ACCENT)).bg(rgba(0xa18aff14)) } else { b.border_color(line()).hover(|s| s.border_color(rgba(0xffffff33))) })
        .cursor_pointer()
        .focusable()
        .tab_stop(true)
        .role(Role::RadioButton)
        .aria_selected(on)
        .focus_visible(|s| s.border_color(rgb(ACCENT)))
        .child(div().line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).child(name))
        .children(under.map(|text| hint(text).mt(px(2.))))
}
pub fn checkbox(on: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(px(6.))
        .map(|b| if on { b.bg(rgb(PRIMARY)).child(icon("check", 13., rgb(0xffffff))) } else { b.bg(rgb(DEEP)).border_1().border_color(rgba(0xefe9e12e)) })
}

impl Shell {
    pub fn select(&self, s: Select, cx: &mut Context<Self>, pick: impl Fn(&mut Shell, usize, &mut Context<Shell>) + 'static) -> Div {
        let Select { id, label, options, now, on, pill } = s;
        let shown = now.and_then(|i| options.get(i).cloned()).unwrap_or_default();
        let open = on && self.menu == Some(id);
        let pick = std::rc::Rc::new(pick);
        div()
            .relative()
            .w_full()
            .child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .w_full()
                    .h(px(40.))
                    .px(px(12.))
                    .map(|b| if pill { b.rounded_full().bg(rgb(SURFACE)).font_weight(FontWeight::MEDIUM) } else { b.rounded(px(10.)).bg(rgb(DEEP)) })
                    .border_1()
                    .border_color(if open { rgb(ACCENT) } else { line_strong() })
                    .text_size(px(if pill { 13. } else { 14. }))
                    .line_height(px(20.))
                    .role(Role::ComboBox)
                    .aria_label(label)
                    .aria_expanded(open)
                    .focusable()
                    .tab_stop(on)
                    .focus_visible(|s| s.border_color(rgb(ACCENT)))
                    .map(|b| if on { b.cursor_pointer().hover(|s| s.border_color(rgba(0xefe9e13d))) } else { b.opacity(0.5) })
                    .when(on, |b| {
                        b.on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                            let closing = matches!(e, ClickEvent::Mouse(e) if s.menu_press.take() == Some(e.down.position));
                            s.menu = (s.menu != Some(id) && !closing).then_some(id);
                            cx.notify();
                        }))
                    })
                    .when(pill, |b| b.child(icon("globe", 14., rgb(ACCENT))))
                    .child(div().flex_1().min_w_0().truncate().child(shown))
                    .child(icon("chevron-down", 14., rgb(TEXT))),
            )
            .when(open, |d| {
                let options = options.into_iter().enumerate().map(|(i, name)| {
                    let pick = pick.clone();
                    div()
                        .id(i)
                        .flex_none()
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .focusable()
                        .tab_stop(true)
                        .role(Role::ListBoxOption)
                        .aria_selected(now == Some(i))
                        .when(now == Some(i), |o| o.bg(rgba(0xa18aff29)).text_color(rgb(0xffffff)))
                        .hover(|s| s.bg(rgba(0xffffff14)))
                        .focus_visible(|s| s.bg(rgba(0xffffff14)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.menu = None;
                            pick(s, i, cx);
                            cx.notify();
                        }))
                        .child(name)
                });
                let place = self.list_place.clone();
                d.child(
                    deferred(
                        div()
                            .absolute()
                            .top(px(46.))
                            .left_0()
                            .w_full()
                            .min_w(px(150.))
                            .child(
                                div()
                                    .id("list")
                                    .max_h(px(300.))
                                    .flex()
                                    .flex_col()
                                    .overflow_y_scroll()
                                    .occlude()
                                    .p(px(6.))
                                    .rounded(px(12.))
                                    .bg(rgb(PANEL))
                                    .border_1()
                                    .border_color(line())
                                    .shadow_lg()
                                    .text_size(px(13.))
                                    .line_height(px(20.))
                                    .role(Role::ListBox)
                                    .on_mouse_down_out(cx.listener(|s, e: &MouseDownEvent, _, cx| {
                                        s.menu = None;
                                        s.menu_press = Some(e.position);
                                        cx.notify();
                                    }))
                                    .children(options),
                            )
                            .child(canvas(move |b, _, _| place.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()),
                    )
                    .with_priority(1),
                )
            })
    }

    /// A row with its checkbox on the right.
    pub fn switch(
        &self,
        id: &'static str,
        text: SharedString,
        under: Option<SharedString>,
        on: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Shell, bool, &mut Context<Shell>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(16.))
            .py(px(10.))
            .role(Role::CheckBox)
            .aria_label(text.clone())
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .focusable()
            .tab_stop(enabled)
            .rounded(px(6.))
            .focus_visible(|s| s.bg(rgba(0xa18aff1f)))
            .child(div().flex_1().min_w_0().child(div().text_size(px(15.)).line_height(px(21.)).child(text)).children(under.map(|t| hint(t).mt(px(2.)))))
            .child(checkbox(on))
            .map(|b| {
                if enabled {
                    b.cursor_pointer().on_click(cx.listener(move |s, _, _, cx| {
                        set(s, !on, cx);
                        cx.notify();
                    }))
                } else {
                    b.opacity(0.5)
                }
            })
    }
}
