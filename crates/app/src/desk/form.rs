//! What the editor's dialogs are filled in with. Each control keeps its own state between redraws, under its id.
use super::view::{btn, icon_btn, slider};
use crate::field::{Field, FieldEvent};
use crate::ui::*;
use crate::widgets::checkbox;
use gpui::prelude::*;
use gpui::*;
use std::rc::Rc;

pub type Set<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Write {
    Line,
    Secret,
    Number,
    /// Several lines, told as they are typed.
    Lines,
}

struct Kept {
    field: Entity<Field>,
    set: Set<String>,
    _told: Subscription,
}
/// It shows `value` unless it is being written in, and tells what was written.
pub fn text_box(
    id: impl Into<ElementId>,
    label: SharedString,
    value: &str,
    kind: Write,
    on: bool,
    window: &mut Window,
    cx: &mut App,
    set: impl Fn(String, &mut Window, &mut App) + 'static,
) -> Div {
    let first = value.to_owned();
    let kept = window.use_keyed_state(id, cx, move |window, cx| {
        let field = cx.new(|cx| {
            let f = Field::new(&first, 10_000, window, cx);
            match kind {
                Write::Line => f,
                Write::Secret => f.secret(),
                Write::Number => f.number(),
                Write::Lines => f.lines(4),
            }
        });
        field.update(cx, |f, _| f.height = f.height.max(36.) - if kind == Write::Lines { 0. } else { 4. });
        let when = if kind == Write::Lines { FieldEvent::Typed } else { FieldEvent::Done };
        let told = cx.subscribe_in(&field, window, move |k: &mut Kept, field, e, window, cx| {
            if *e == when {
                let (set, text) = (k.set.clone(), field.read(cx).text().to_owned());
                window.defer(cx, move |window, cx| set(text, window, cx));
            }
        });
        Kept { field, set: Rc::new(|_, _, _| {}), _told: told }
    });
    let field = kept.update(cx, |k, _| {
        k.set = Rc::new(set);
        k.field.clone()
    });
    field.update(cx, |f, cx| {
        f.set_label(label);
        f.show(value, window, cx);
    });
    // One that is off is behind something the mouse can't go through.
    div().relative().w_full().min_w_0().child(field).when(!on, |d| d.opacity(0.5).child(div().absolute().top_0().size_full().occlude()))
}

/// As it is written: at most two decimals.
pub fn number(n: f64) -> String {
    let n = (n * 100.).round() / 100.;
    if n == 0. { "0".into() } else { n.to_string() }
}
pub fn number_box(
    id: impl Into<ElementId>,
    label: SharedString,
    value: f64,
    on: bool,
    window: &mut Window,
    cx: &mut App,
    set: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Div {
    text_box(id, label, &number(value), Write::Number, on, window, cx, move |text, window, cx| {
        if let Ok(n) = text.replace(',', ".").parse::<f64>() {
            set(n, window, cx);
        }
    })
}

pub fn tick(id: impl Into<ElementId>, label: SharedString, value: bool, on: bool, set: impl Fn(bool, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(10.))
        .min_h(px(36.))
        .rounded(px(6.))
        .text_size(px(13.))
        .line_height(px(17.))
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if value { Toggled::True } else { Toggled::False })
        .focusable()
        .tab_stop(on)
        .focus_visible(|s| s.bg(rgba(0xa18aff1f)))
        .map(|d| if on { d.cursor_pointer().on_click(move |_, window, cx| set(!value, window, cx)) } else { d.opacity(0.5) })
        .child(checkbox(value))
        .when(!label.is_empty(), |d| d.child(div().min_w_0().child(label)))
}

/// One of a list, which drops over the rest. With none chosen it shows its label.
pub fn choice(
    id: impl Into<ElementId>,
    label: SharedString,
    options: Vec<SharedString>,
    now: Option<usize>,
    on: bool,
    window: &mut Window,
    cx: &mut App,
    set: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let id = id.into();
    let open = window.use_keyed_state((id.clone(), "open"), cx, |_, _| false);
    let (is_open, set) = (on && *open.read(cx), Rc::new(set));
    let toggle = open.clone();
    let shown = now.and_then(|i| options.get(i).cloned()).unwrap_or_else(|| label.clone());
    let list = |open: Entity<bool>| {
        let rows = options.iter().cloned().enumerate().map(|(i, name)| {
            let (set, open) = (set.clone(), open.clone());
            div()
                .id(i)
                .flex_none()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(7.))
                .cursor_pointer()
                .role(Role::ListBoxOption)
                .aria_selected(now == Some(i))
                .when(now == Some(i), |o| o.bg(rgba(0xa18aff29)).text_color(rgb(0xffffff)))
                .hover(|s| s.bg(rgba(0xffffff14)))
                .on_click(move |_, window, cx| {
                    open.update(cx, |o, cx| {
                        *o = false;
                        cx.notify();
                    });
                    set(i, window, cx);
                })
                .child(if name.is_empty() { " ".into() } else { name })
        });
        div()
            .id("list")
            .min_w(px(200.))
            .max_w(px(420.))
            .max_h(px(260.))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .occlude()
            .p(px(5.))
            .rounded(px(10.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(line_strong())
            .shadow_lg()
            .role(Role::ListBox)
            .children(rows)
    };
    let away = open.clone();
    div()
        .relative()
        .w_full()
        .min_w_0()
        .text_size(px(13.))
        .line_height(px(18.))
        .child(
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(36.))
                .px(px(10.))
                .rounded(px(10.))
                .border_1()
                .border_color(if is_open { rgb(ACCENT) } else { line_strong() })
                .bg(rgb(DEEP))
                .role(Role::ComboBox)
                .aria_label(label)
                .aria_expanded(is_open)
                .focusable()
                .tab_stop(on)
                .focus_visible(|s| s.border_color(rgb(ACCENT)))
                .map(|d| {
                    if on {
                        d.cursor_pointer().on_click(move |_, _, cx| {
                            toggle.update(cx, |o, cx| {
                                *o = !is_open;
                                cx.notify();
                            });
                        })
                    } else {
                        d.opacity(0.5)
                    }
                })
                .child(div().flex_1().min_w_0().truncate().child(shown))
                .child(icon("chevron-down", 14., mute())),
        )
        .when(is_open, |d| {
            let list = list(open).on_mouse_down_out(move |_, window, cx| {
                // The press on its own control closes it by itself.
                let away = away.clone();
                window.defer(cx, move |_, cx| {
                    cx.defer(move |cx| {
                        away.update(cx, |o, cx| {
                            *o = false;
                            cx.notify();
                        });
                    });
                });
            });
            d.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().pt(px(4.)).child(list))).with_priority(1))
        })
}

/// "#rrggbb" and back; the engine keeps them the other way round, with the opacity on top.
fn to_hex(abgr: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", abgr & 0xff, abgr >> 8 & 0xff, abgr >> 16 & 0xff)
}
fn from_hex(text: &str) -> Option<u32> {
    let hex = text.trim().trim_start_matches('#');
    let n = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
    Some((n & 0xff) << 16 | n & 0xff00 | n >> 16)
}
fn to_color(abgr: u32) -> Rgba {
    rgb((abgr & 0xff) << 16 | abgr & 0xff00 | abgr >> 16 & 0xff)
}
/// Hue, saturation and value, 0 to 1.
fn to_hsv(abgr: u32) -> (f64, f64, f64) {
    let [r, g, b] = [abgr & 0xff, abgr >> 8 & 0xff, abgr >> 16 & 0xff].map(|c| f64::from(c) / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let hue = if d == 0. {
        0.
    } else if max == r {
        ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    (hue / 6., if max == 0. { 0. } else { d / max }, max)
}
fn from_hsv(h: f64, s: f64, v: f64) -> u32 {
    let part = |n: f64| {
        let k = (n + h * 6.).rem_euclid(6.);
        ((v - v * s * k.min(4. - k).clamp(0., 1.)) * 255.).round() as u32
    };
    part(1.) << 16 | part(3.) << 8 | part(5.)
}

struct Grabbed(ElementId);
struct Nothing;
impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
/// A box to press or drag in: where, from 0 to 1 each way.
fn pad(id: ElementId, set: impl Fn((f64, f64), &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let (set, seen) = (Rc::new(set), Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default())));
    let along = |p: Point<Pixels>, b: Bounds<Pixels>| {
        let k = |v: Pixels, all: Pixels| f64::from((v / all.max(px(1.))).clamp(0., 1.));
        (k(p.x - b.left(), b.size.width), k(p.y - b.top(), b.size.height))
    };
    let (mine, here, pressed) = (id.clone(), seen.clone(), set.clone());
    div()
        .id(id.clone())
        .relative()
        .overflow_hidden()
        .rounded(px(8.))
        .cursor(CursorStyle::Crosshair)
        .child(canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().size_full())
        .on_mouse_down(MouseButton::Left, move |e, window, cx| pressed(along(e.position, here.get()), window, cx))
        .on_drag(Grabbed(id), |_, _, _, cx| cx.new(|_| Nothing))
        .on_drag_move(move |e: &DragMoveEvent<Grabbed>, window, cx| {
            if e.drag(cx).0 == mine {
                set(along(e.event.position, e.bounds), window, cx);
            }
        })
}

pub fn colour(
    id: impl Into<ElementId>,
    label: SharedString,
    opacity: Option<SharedString>,
    value: u32,
    on: bool,
    window: &mut Window,
    cx: &mut App,
    set: impl Fn(u32, &mut Window, &mut App) + 'static,
) -> Div {
    let id = id.into();
    let part = |name: &'static str| ElementId::from((id.clone(), name));
    let open = window.use_keyed_state(part("open"), cx, |_, _| false);
    // Black and grey have no hue of their own: the one that was picked stays.
    let hue = window.use_keyed_state(part("hue"), cx, |_, _| to_hsv(value).0);
    let (h, s, v) = to_hsv(value);
    let h = if s == 0. || v == 0. { *hue.read(cx) } else { h };
    let (is_open, top, set) = (on && *open.read(cx), value & 0xff00_0000, Rc::new(set));
    let [typed, shaded, hued, faded] = [(); 4].map(|()| set.clone());
    let hex = text_box(part("hex"), label.clone(), &to_hex(value), Write::Line, on, window, cx, move |text, window, cx| {
        if let Some(c) = from_hex(&text) {
            typed(c | top, window, cx);
        }
    });
    let swatch = div()
        .id(part("swatch"))
        .flex_none()
        .w(px(48.))
        .h(px(36.))
        .p(px(3.))
        .rounded(px(10.))
        .border_1()
        .border_color(line_strong())
        .bg(rgb(DEEP))
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(on)
        .focus_visible(|s| s.border_color(rgb(ACCENT)))
        .when(on, |d| {
            d.cursor_pointer().on_click(move |_, _, cx| {
                open.update(cx, |o, cx| {
                    *o = !is_open;
                    cx.notify();
                });
            })
        })
        .child(div().size_full().rounded(px(7.)).bg(to_color(value)));
    let mark = |x: f64, y: f64| {
        div()
            .absolute()
            .left(relative(x as f32))
            .top(relative(y as f32))
            .child(div().ml(px(-6.)).mt(px(-6.)).size(px(12.)).rounded_full().border_2().border_color(rgb(0xffffff)).shadow_md())
    };
    let square = || {
        let pure = to_color(from_hsv(h, 1., 1.));
        let fade = |angle, from: Rgba, to: Rgba| div().absolute().size_full().bg(linear_gradient(angle, linear_color_stop(from, 0.), linear_color_stop(to, 1.)));
        pad(part("shade"), move |(s, y), window, cx| shaded(from_hsv(h, s, 1. - y) | top, window, cx))
            .h(px(120.))
            .child(fade(90., rgb(0xffffff), pure))
            .child(fade(180., rgba(0), rgb(0)))
            .child(mark(s, 1. - v))
    };
    let rainbow = || {
        let sixth = |i: u32| {
            let at = |i: u32| to_color(from_hsv(f64::from(i) / 6., 1., 1.));
            div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(at(i), 0.), linear_color_stop(at(i + 1), 1.)))
        };
        pad(part("rainbow"), move |(x, _), window, cx| {
            let x = x.min(0.999);
            hue.update(cx, |h, cx| {
                *h = x;
                cx.notify();
            });
            hued(from_hsv(x, s, v) | top, window, cx);
        })
        .h(px(16.))
        .child(div().absolute().size_full().flex().children((0..6).map(sixth)))
        .child(mark(h, 0.5))
    };
    div().flex().flex_col().gap(px(8.)).child(div().flex().items_center().gap(px(8.)).child(swatch).child(hex)).when(is_open, |d| d.child(square()).child(rainbow())).when_some(
        opacity,
        |d, text| {
            d.child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).child(div().flex_none().text_color(mute()).child(text.clone())).child(slider(
                part("opacity"),
                text,
                f64::from(value >> 24) / 255.,
                move |k, window, cx| faded((k * 255.).round() as u32 * 0x100_0000 + (value & 0xff_ffff), window, cx),
            )))
        },
    )
}

/// A path, with a button to look for it.
pub fn path_box(
    id: impl Into<ElementId>,
    label: SharedString,
    browse: SharedString,
    value: &str,
    folder: bool,
    on: bool,
    window: &mut Window,
    cx: &mut App,
    set: impl Fn(String, &mut Window, &mut App) + 'static,
) -> Div {
    let (id, set) = (id.into(), Rc::new(set));
    let picked = set.clone();
    let field = text_box(id.clone(), label, value, Write::Line, on, window, cx, move |text, window, cx| set(text, window, cx));
    let button = btn((id, "browse"), on).child(browse).when(on, |b| {
        b.on_click(move |_, window, cx| {
            let picked = picked.clone();
            pick_paths(folder, false, window, cx, move |paths, window, cx| {
                if let Some(path) = paths.into_iter().next() {
                    picked(path, window, cx);
                }
            });
        })
    });
    div().flex().items_center().gap(px(8.)).child(field.flex_1()).child(button)
}

/// The system's window to choose files, or a folder.
pub fn pick_paths(folder: bool, several: bool, window: &mut Window, cx: &mut App, then: impl FnOnce(Vec<String>, &mut Window, &mut App) + 'static) {
    let asked = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: several, prompt: None });
    window
        .spawn(cx, async move |cx| match asked.await {
            Ok(Ok(Some(paths))) => {
                let _ = cx.update(|window, cx| then(paths.iter().map(|p| p.to_string_lossy().into_owned()).collect(), window, cx));
            }
            Ok(Err(e)) => eprintln!("[files] {e}"),
            _ => {}
        })
        .detach();
}

/// Of files: each with buttons to move it and take it away.
pub fn file_list(id: impl Into<ElementId>, words: [SharedString; 5], files: Vec<String>, on: bool, set: impl Fn(Vec<String>, &mut Window, &mut App) + 'static) -> Div {
    let (id, set) = (id.into(), Rc::new(set));
    let [empty, add, up, down, remove] = words;
    let does = |change: fn(&mut Vec<String>, usize), i: usize| {
        let (set, mut files) = (set.clone(), files.clone());
        change(&mut files, i);
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| set(files.clone(), window, cx)
    };
    let rows: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let name = f.rsplit(['/', '\\']).next().unwrap_or(f).to_owned();
            div()
                .id(i)
                .flex()
                .items_center()
                .gap(px(2.))
                .min_h(px(30.))
                .pl(px(8.))
                .rounded(px(6.))
                .hover(|s| s.bg(rgba(0xffffff0a)))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(icon_btn("up", "up", up.clone(), 26.).on_click(does(|f, i| f.swap(i, i.saturating_sub(1)), i)))
                .child(icon_btn("down", "down", down.clone(), 26.).on_click(does(
                    |f, i| {
                        let to = (i + 1).min(f.len() - 1);
                        f.swap(i, to)
                    },
                    i,
                )))
                .child(icon_btn("remove", "trash", remove.clone(), 26.).on_click(does(|f, i| drop(f.remove(i)), i)))
        })
        .collect();
    let list = div().id("files").max_h(px(180.)).overflow_y_scroll().p(px(4.)).rounded(px(10.)).border_1().border_color(line()).bg(rgb(DEEP)).text_size(px(13.));
    let list = if rows.is_empty() { list.child(div().p(px(6.)).text_color(mute()).child(empty)) } else { list.children(rows) };
    let more = btn((id, "add"), on).child(add).when(on, |b| {
        b.on_click(move |_, window, cx| {
            let (set, files) = (set.clone(), files.clone());
            pick_paths(false, true, window, cx, move |new, window, cx| {
                if !new.is_empty() {
                    set(files.into_iter().chain(new).collect(), window, cx);
                }
            });
        })
    });
    div().flex().flex_col().gap(px(8.)).child(list).child(div().flex().child(more))
}

#[cfg(test)]
mod tests {
    use super::{from_hex, from_hsv, number, to_hex, to_hsv};

    #[test]
    fn colours_there_and_back() {
        // Red is the lowest byte.
        assert_eq!((from_hex("#ff8000"), to_hex(0xff00_80ff)), (Some(0x0000_80ff), "#ff8000".into()));
        assert_eq!((from_hex("ff80"), from_hex("nothex")), (None, None));
        for c in [0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0x0012_3456, 0x00ff_ffff, 0, 0x0080_8080, 0x00c0_10fe] {
            let (h, s, v) = to_hsv(c);
            assert_eq!(from_hsv(h, s, v), c, "{c:06x} {h} {s} {v}");
        }
        assert_eq!((number(3.1387), number(-0.001), number(20.)), ("3.14".into(), "0".into(), "20".into()));
    }
}
