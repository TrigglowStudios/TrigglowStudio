//! The editor's menus: windows of their own, because the engine's preview is drawn over anything in ours.
use super::Desk;
use crate::ui::*;
use gpui::prelude::*;
use gpui::*;
use std::rc::Rc;

pub type Do = Rc<dyn Fn(&mut Desk, &mut Window, &mut Context<Desk>)>;

#[derive(Clone)]
pub enum Entry {
    Item { label: SharedString, checked: Option<bool>, on: bool, run: Do },
    More(SharedString, Vec<Entry>),
    Line,
}

pub fn item(label: impl Into<SharedString>, run: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static) -> Entry {
    Entry::Item { label: label.into(), checked: None, on: true, run: Rc::new(run) }
}
impl Entry {
    pub fn when(self, can: bool) -> Entry {
        match self {
            Entry::Item { label, checked, run, .. } => Entry::Item { label, checked, on: can, run },
            other => other,
        }
    }
    pub fn checked(self, is: bool) -> Entry {
        match self {
            Entry::Item { label, on, run, .. } => Entry::Item { label, checked: Some(is), on, run },
            other => other,
        }
    }
    fn can(&self) -> bool {
        !matches!(self, Entry::Line | Entry::Item { on: false, .. })
    }
    fn label(&self) -> SharedString {
        match self {
            Entry::Item { label, .. } | Entry::More(label, _) => label.clone(),
            Entry::Line => SharedString::default(),
        }
    }
    fn height(&self) -> f32 {
        if matches!(self, Entry::Line) { LINE } else { ROW }
    }
}

const ROW: f32 = 30.;
const LINE: f32 = 9.;
const EDGE: f32 = 6.;

/// The ones that are open: each one was opened from the one before.
#[derive(Default)]
pub struct Menus {
    open: Vec<WindowHandle<Menu>>,
    /// Changes with each menu, so that one that took long to open doesn't come late.
    turn: usize,
    keys: Option<Subscription>,
}
impl Menus {
    pub fn is_open(&self) -> bool {
        self.keys.is_some()
    }
}

pub struct Menu {
    desk: WeakEntity<Desk>,
    entries: Vec<Entry>,
    at: Option<usize>,
    level: usize,
    main: AnyWindowHandle,
}

fn width_of(entries: &[Entry], window: &Window) -> f32 {
    let run = |len| TextRun { len, font: Font { weight: FontWeight::MEDIUM, ..font(FONT) }, color: black(), background_color: None, underline: None, strikethrough: None };
    let widths = entries.iter().map(Entry::label).map(|l| f32::from(window.text_system().shape_line(l.clone(), px(13.), &[run(l.len())], None).width()));
    (widths.fold(0., f32::max) + 76.).clamp(170., 460.).ceil()
}

impl Desk {
    /// At that point of the window.
    pub fn open_menu(&mut self, entries: Vec<Entry>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus(cx);
        let keys = cx.weak_entity();
        self.menus.keys = Some(cx.intercept_keystrokes(move |e, _, cx| {
            if keys.update(cx, |d, cx| d.menu_key(&e.keystroke.key, cx)).unwrap_or(false) {
                cx.stop_propagation();
            }
        }));
        let at = window.bounds().origin + at;
        self.open_level(0, entries, Bounds::new(at, size(px(0.), px(0.))), window, cx);
    }

    /// Beside `from`, on the screen.
    fn open_level(&mut self, level: usize, entries: Vec<Entry>, from: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        self.close_level(level, cx);
        let (w, h) = (width_of(&entries, window), entries.iter().map(Entry::height).sum::<f32>() + 2. * EDGE);
        let (mut x, mut y) = (f32::from(from.right()), f32::from(from.top()));
        if let Some(screen) = window.display(cx).map(|d| d.bounds()) {
            if x + w > f32::from(screen.right()) {
                x = (f32::from(from.left()) - w).max(f32::from(screen.left()));
            }
            y = y.min(f32::from(screen.bottom()) - h).max(f32::from(screen.top()));
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(x), px(y)), size(px(w), px(h))))),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            window_background: if cfg!(windows) { WindowBackgroundAppearance::Transparent } else { WindowBackgroundAppearance::Opaque },
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };
        let (desk, main, turn) = (cx.weak_entity(), self.window, self.menus.turn);
        let opened = cx.open_window(options, move |_, cx| cx.new(|_| Menu { desk, entries, at: None, level, main }));
        cx.spawn(async move |this: WeakEntity<Desk>, cx: &mut AsyncApp| {
            let Ok(window) = opened.await else { return };
            let kept = this.update(cx, |d, cx| {
                let fits = d.menus.turn == turn && d.menus.open.len() == level;
                if fits {
                    d.menus.open.push(window);
                } else {
                    close(window, cx);
                }
            });
            if kept.is_err() {
                let _ = window.update(cx, |_, w, _| w.remove_window());
            }
        })
        .detach();
    }

    fn close_level(&mut self, level: usize, cx: &mut Context<Self>) {
        self.menus.turn += 1;
        self.menus.open.drain(level.min(self.menus.open.len())..).for_each(|w| close(w, cx));
    }
    pub fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.close_level(0, cx);
        self.menus.keys = None;
    }

    /// They go when nothing of ours is in front.
    pub fn check_menus(&mut self, cx: &mut Context<Self>) {
        let ours = cx.active_window().is_some_and(|w| w == self.window || self.menus.open.iter().any(|m| AnyWindowHandle::from(*m) == w));
        if self.menus.is_open() && !ours {
            self.close_menus(cx);
        }
    }

    fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(top) = self.menus.open.last().copied() else { return false };
        match key {
            "escape" => self.close_menus(cx),
            "left" if self.menus.open.len() > 1 => self.close_level(self.menus.open.len() - 1, cx),
            "up" | "down" | "enter" | "right" | "space" => {
                let key = key.to_owned();
                cx.defer(move |cx| {
                    let _ = top.update(cx, |m, window, cx| m.key(&key, window, cx));
                });
            }
            _ => {}
        }
        true
    }
}

fn close(window: WindowHandle<Menu>, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, w, _| w.remove_window());
    });
}

impl Menu {
    fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.entries.len();
        match key {
            "up" | "down" => {
                let step = if key == "down" { 1 } else { n - 1 };
                let mut at = self.at.unwrap_or(if key == "down" { n - 1 } else { 0 });
                for _ in 0..n {
                    at = (at + step) % n;
                    if self.entries[at].can() {
                        self.at = Some(at);
                        break;
                    }
                }
                cx.notify();
            }
            _ => {
                if let Some(at) = self.at.filter(|at| key != "right" || matches!(self.entries[*at], Entry::More(..))) {
                    self.pick(at, window, cx);
                }
            }
        }
    }

    fn hover(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.at == Some(i) {
            return;
        }
        self.at = Some(i);
        cx.notify();
        if let Entry::More(..) = &self.entries[i] {
            self.pick(i, window, cx);
        } else {
            let level = self.level + 1;
            let _ = self.desk.update(cx, |d, cx| d.close_level(level, cx));
        }
    }

    fn pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.entries[i].clone() {
            Entry::Item { on: true, run, .. } => {
                let (main, desk) = (self.main, self.desk.clone());
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        desk.update(cx, |d, cx| {
                            d.close_menus(cx);
                            run(d, window, cx);
                            cx.notify();
                        })
                    });
                });
            }
            Entry::More(_, entries) => {
                let above: f32 = self.entries[..i].iter().map(Entry::height).sum();
                let mine = window.bounds();
                let from = Bounds::new(point(mine.left() + px(4.), mine.top() + px(above)), size(mine.size.width - px(8.), px(ROW)));
                let level = self.level + 1;
                let _ = self.desk.update(cx, |d, cx| d.open_level(level, entries, from, window, cx));
            }
            _ => {}
        }
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.entries.iter().enumerate().map(|(i, e)| {
            if matches!(e, Entry::Line) {
                return div().h(px(LINE)).flex().items_center().child(div().w_full().h(px(1.)).bg(line())).into_any_element();
            }
            let on = e.can();
            let (checked, more) = (matches!(e, Entry::Item { checked: Some(true), .. }), matches!(e, Entry::More(..)));
            div()
                .id(i)
                .h(px(ROW))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .rounded(px(6.))
                .role(Role::MenuItem)
                .aria_label(e.label())
                .when(self.at == Some(i) && on, |r| r.bg(rgba(0xffffff14)))
                .map(|r| if on { r.cursor_pointer() } else { r.opacity(0.4) })
                .on_mouse_move(cx.listener(move |m, _, window, cx| m.hover(i, window, cx)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |m, _, window, cx| m.pick(i, window, cx)))
                .child(div().w(px(14.)).flex_none().when(checked, |d| d.child(icon("check", 14., rgb(ACCENT)))))
                .child(div().flex_1().min_w_0().truncate().child(e.label()))
                .when(more, |r| r.child(icon("chevron-right", 13., mute())))
                .into_any_element()
        });
        div()
            .id("menu")
            .size_full()
            .p(px(EDGE - 1.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(line_strong())
            .when(cfg!(windows), |d| d.rounded(px(10.)))
            .font_family(FONT)
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.))
            .text_color(rgb(TEXT))
            .role(Role::Menu)
            .children(rows)
    }
}
