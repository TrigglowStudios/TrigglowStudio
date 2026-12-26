//! Technical test for Trigglow Studio in Rust: GPUI, libobs and a web page in one window.
//! `cargo run -p spike [url]`; on Windows, with `TRIGGLOW_OBS_DIR` at an unpacked OBS and its bin/64bit in PATH.
mod native;
mod obs;
use gpui::*;
use gpui_platform::application;
use native::Native;
use std::{cell::RefCell, rc::Rc, time::Duration};

struct Shell {
    native: Rc<RefCell<Native>>,
    stats: String,
    clicks: usize,
}
impl Shell {
    fn hole(&self, which: usize) -> impl IntoElement {
        let native = self.native.clone();
        canvas(
            move |b, w, _| {
                let k = w.scale_factor();
                let p = |v: Pixels| (f32::from(v) * k).round();
                native.borrow_mut().place(
                    which,
                    (
                        p(b.origin.x) as i32,
                        p(b.origin.y) as i32,
                        p(b.size.width) as u32,
                        p(b.size.height) as u32,
                    ),
                );
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}
impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0d1210))
            .text_color(rgb(0xffffff))
            .child(
                div()
                    .h(px(52.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .child("Trigglow Studio · GPUI")
                    .child(
                        div()
                            .id("b")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x2c8f6b))
                            .child(format!("Clics: {}", self.clicks))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.clicks += 1;
                                cx.notify()
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .gap_3()
                    .p_3()
                    .child(div().flex_1().child(self.hole(0)))
                    .child(div().w(px(420.)).child(self.hole(1))),
            )
            .child(
                div()
                    .h(px(36.))
                    .px_4()
                    .text_sm()
                    .child(format!("Motor: {}", self.stats)),
            )
    }
}
fn main() {
    let url = std::env::args()
        .nth(1)
        .unwrap_or("trigglow-app://app/".into());
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.), px(720.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let native = Rc::new(RefCell::new(Native::new(window, &url)));
                cx.new(|cx: &mut Context<Shell>| {
                    cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
                        let mut n = 0u32;
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(16))
                                .await;
                            native::pump();
                            n += 1;
                            if this
                                .update(cx, |s, cx| {
                                    s.native.borrow_mut().engine.tick();
                                    if n % 30 == 0 {
                                        s.stats = s.native.borrow().engine.stats();
                                        cx.notify()
                                    }
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                    Shell {
                        native,
                        stats: String::new(),
                        clicks: 0,
                    }
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
