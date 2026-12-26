//! Our own title bar: the logo, back / forward / reload for the panel, how OBS is doing, settings and the window's buttons.
use crate::shell::Shell;
use crate::ui::*;
use gpui::prelude::*;
use gpui::*;
use studio_core::obs_detect::LinkState;
use studio_services::app::View;

pub const HEIGHT: f32 = 36.;

impl Shell {
    pub fn titlebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let small = |id: &'static str, icon_name: &'static str, on: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(8.))
                .occlude()
                .role(Role::Button)
                .aria_label(self.t(&format!("titlebar.{id}")))
                .map(|b| if on { b.cursor_pointer().hover(|s| s.bg(rgba(0xffffff14))) } else { b.opacity(0.3) })
                .child(icon(icon_name, 16., mute()))
        };
        let panel = self.state.view == View::Panel;
        let obs = match self.state.obs.link {
            LinkState::Connected => (rgb(OK), rgb(TEXT)),
            LinkState::Error => (rgb(DANGER), mute()),
            _ => (mute(), mute()),
        };
        let max = if window.is_maximized() { "restore" } else { "maximize" };
        let control = |id: &'static str, name: &'static str, area: WindowControlArea, hover: u32| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(46.))
                .h_full()
                .occlude()
                .window_control_area(area)
                .hover(move |s| s.bg(rgba(hover)))
                .child(icon(name, 16., rgb(0xa8a29c)))
                // Windows does it by itself, from the area.
                .when(cfg!(not(windows)), |b| {
                    b.on_click(cx.listener(move |shell, _, window, cx| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Close => shell.close(window, cx),
                        _ => window.zoom_window(),
                    }))
                })
        };
        div()
            .id("titlebar")
            .flex_none()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(12.))
            .bg(rgb(DEEP))
            .border_b_1()
            .border_color(line())
            .text_size(px(12.))
            .window_control_area(WindowControlArea::Drag)
            .when(cfg!(not(windows)), |b| b.on_mouse_down(MouseButton::Left, |e, window, _| if e.click_count == 2 { window.zoom_window() } else { window.start_window_move() }))
            .child(logo(18., 5.))
            .child(div().font_weight(FontWeight::BOLD).child("Trigglow Studio"))
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .ml(px(8.))
                    .child(small("back", "back", panel).on_click(cx.listener(|s, _, _, cx| {
                        if !std::mem::take(&mut s.settings.open) && !std::mem::take(&mut s.editing) {
                            s.web(|w| w.back());
                        }
                        cx.notify();
                    })))
                    .child(small("forward", "forward", panel).on_click(cx.listener(|s, _, _, _| s.web(|w| w.forward()))))
                    .child(small("reload", "reload", true).on_click(cx.listener(|s, _, _, _| s.reload()))),
            )
            .child(div().flex_1())
            .when(!self.without_obs(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(24.))
                        .px(px(8.))
                        .mr(px(4.))
                        .rounded_full()
                        .border_1()
                        .border_color(line())
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(obs.1)
                        .child(div().size(px(7.)).rounded_full().bg(obs.0))
                        .child("OBS"),
                )
            })
            .child(small("settings", "settings", panel).on_click(cx.listener(|s, _, _, cx| {
                if std::mem::take(&mut s.settings.open) {
                    cx.notify();
                } else {
                    s.open_settings(cx);
                }
            })))
            .child(
                div()
                    .flex()
                    .h_full()
                    .ml(px(4.))
                    .child(control("min", "minimize", WindowControlArea::Min, 0xffffff14))
                    .child(control("max", max, WindowControlArea::Max, 0xffffff14))
                    .child(control("close", "cross", WindowControlArea::Close, 0xc42b1cff)),
            )
    }
}
