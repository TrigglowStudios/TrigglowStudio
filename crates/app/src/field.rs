//! A line of text to write in, or several. It keeps its own text; whoever has it is told when it is done (Enter or leaving it).
use crate::ui::*;
use gpui::prelude::*;
use gpui::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(field, [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, Home, End, SelectHome, SelectEnd, Paste, Cut, Copy, Enter, Up, Down]);

pub fn bind(cx: &mut App) {
    let here = Some("Field");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, here),
        KeyBinding::new("delete", Delete, here),
        KeyBinding::new("left", Left, here),
        KeyBinding::new("right", Right, here),
        KeyBinding::new("shift-left", SelectLeft, here),
        KeyBinding::new("shift-right", SelectRight, here),
        KeyBinding::new("home", Home, here),
        KeyBinding::new("end", End, here),
        KeyBinding::new("shift-home", SelectHome, here),
        KeyBinding::new("shift-end", SelectEnd, here),
        KeyBinding::new("ctrl-a", SelectAll, here),
        KeyBinding::new("ctrl-v", Paste, here),
        KeyBinding::new("ctrl-c", Copy, here),
        KeyBinding::new("ctrl-x", Cut, here),
        KeyBinding::new("enter", Enter, here),
        KeyBinding::new("up", Up, here),
        KeyBinding::new("down", Down, here),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldEvent {
    Typed,
    /// Enter, or the focus went elsewhere, with something changed.
    Done,
    /// Enter, changed or not.
    Entered,
}

pub struct Field {
    focus: FocusHandle,
    text: String,
    pub placeholder: SharedString,
    label: SharedString,
    max: usize,
    secret: bool,
    /// What may be written, when not anything.
    only: Option<fn(char) -> bool>,
    /// How many show; more than one: Enter writes another.
    lines: usize,
    pub height: f32,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// Each line, and where it starts in what is drawn.
    rows: Vec<(usize, ShapedLine)>,
    bounds: Option<Bounds<Pixels>>,
    /// How far the text has moved so that the cursor shows.
    scroll: Point<Pixels>,
    row_height: Pixels,
    selecting: bool,
    changed: bool,
    _blur: Subscription,
}
impl EventEmitter<FieldEvent> for Field {}
impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const DOT: &str = "•";

impl Field {
    pub fn new(text: &str, max: usize, window: &mut Window, cx: &mut Context<Self>) -> Field {
        let focus = cx.focus_handle().tab_stop(true);
        let blur = cx.on_blur(&focus, window, |f, _, cx| f.done(cx));
        Field {
            focus,
            text: text.to_owned(),
            placeholder: SharedString::default(),
            label: SharedString::default(),
            max,
            secret: false,
            only: None,
            lines: 1,
            height: 40.,
            selected: text.len()..text.len(),
            reversed: false,
            marked: None,
            rows: Vec::new(),
            bounds: None,
            scroll: Point::default(),
            row_height: px(20.),
            selecting: false,
            changed: false,
            _blur: blur,
        }
    }
    /// Shown as dots, and never copied.
    pub fn secret(mut self) -> Field {
        self.secret = true;
        self
    }
    pub fn digits(mut self) -> Field {
        self.only = Some(|c| c.is_ascii_digit());
        self
    }
    pub fn number(mut self) -> Field {
        self.only = Some(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | ','));
        self
    }
    pub fn lines(mut self, show: usize) -> Field {
        (self.lines, self.height) = (show, show as f32 * 20. + 18.);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn set_label(&mut self, label: SharedString) {
        self.label = label;
    }
    /// From outside: never over what is being written.
    pub fn show(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) && self.text != text {
            self.put(text, cx);
        }
    }
    pub fn put(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.selected = text.len()..text.len();
        (self.marked, self.changed) = (None, false);
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        (self.selected, self.reversed) = (0..self.text.len(), false);
        cx.notify();
    }

    fn done(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.changed) {
            cx.emit(FieldEvent::Done);
        }
    }

    /// What is drawn, and where a place in the text falls in it.
    fn drawn(&self) -> SharedString {
        if self.secret { DOT.repeat(self.text.graphemes(true).count()).into() } else { self.text.clone().into() }
    }
    fn to_drawn(&self, at: usize) -> usize {
        if self.secret { self.text[..at].graphemes(true).count() * DOT.len() } else { at }
    }
    fn undrawn(&self, at: usize) -> usize {
        if self.secret { self.text.grapheme_indices(true).nth(at / DOT.len()).map_or(self.text.len(), |(i, _)| i) } else { at }
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }
    fn before(&self, at: usize) -> usize {
        self.text.grapheme_indices(true).rev().map(|(i, _)| i).find(|i| *i < at).unwrap_or(0)
    }
    fn after(&self, at: usize) -> usize {
        self.text.grapheme_indices(true).map(|(i, _)| i).find(|i| *i > at).unwrap_or(self.text.len())
    }
    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at..at;
        self.reversed = false;
        cx.notify();
    }
    fn select_to(&mut self, at: usize, cx: &mut Context<Self>) {
        let fixed = if self.reversed { self.selected.end } else { self.selected.start };
        self.reversed = at < fixed;
        self.selected = fixed.min(at)..fixed.max(at);
        cx.notify();
    }
    fn at(&self, p: Point<Pixels>) -> usize {
        let Some(b) = self.bounds.filter(|_| !self.text.is_empty()) else { return 0 };
        let row = ((p.y - b.top() + self.scroll.y) / self.row_height).max(0.) as usize;
        let Some((start, line)) = self.rows.get(row).or(self.rows.last()) else { return 0 };
        self.undrawn(start + line.closest_index_for_x(p.x - b.left() + self.scroll.x))
    }
    /// Its corner, within the text.
    fn place_of(&self, at: usize) -> Point<Pixels> {
        place_in(&self.rows, self.to_drawn(at), self.row_height)
    }
    /// The one above or below, or None when there isn't.
    fn beside(&self, down: bool) -> Option<usize> {
        let (b, here) = (self.bounds?, self.place_of(self.cursor()));
        let y = here.y + self.row_height * if down { 1.5 } else { -0.5 };
        (y > px(0.) && y < self.row_height * self.rows.len() as f32).then(|| self.at(b.origin + point(here.x, y) - self.scroll))
    }
    fn move_line(&mut self, down: bool, cx: &mut Context<Self>) {
        match self.beside(down) {
            Some(at) => self.move_to(at, cx),
            None if self.lines == 1 => cx.propagate(),
            None => {}
        }
    }
    fn line_start(&self) -> usize {
        self.text[..self.cursor()].rfind('\n').map_or(0, |i| i + 1)
    }
    fn line_end(&self) -> usize {
        self.text[self.cursor()..].find('\n').map_or(self.text.len(), |i| self.cursor() + i)
    }

    fn erase(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(to, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }
    fn copy(&self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() && !self.secret {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_owned()));
        }
    }

    fn utf8(&self, at: usize) -> usize {
        let mut units = 0;
        let past = |(_, c): &(usize, char)| {
            let before = units;
            units += c.len_utf16();
            before >= at
        };
        self.text.char_indices().find(past).map_or(self.text.len(), |(i, _)| i)
    }
    fn to_utf16(&self, at: usize) -> usize {
        self.text[..at].encode_utf16().count()
    }
    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.utf8(r.start)..self.utf8(r.end)
    }
    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.to_utf16(r.start)..self.to_utf16(r.end)
    }

    /// Returns where the new text is.
    fn replace(&mut self, range: Option<Range<usize>>, new: &str, cx: &mut Context<Self>) -> Range<usize> {
        let range = range.map(|r| self.range_from_utf16(&r)).or(self.marked.take()).unwrap_or(self.selected.clone());
        let room = self.max.saturating_sub(self.text.chars().count() - self.text[range.clone()].chars().count());
        let new = new.chars().map(|c| if c == '\n' && self.lines == 1 { ' ' } else { c });
        let new: String = new.filter(|c| (*c == '\n' || !c.is_control()) && self.only.is_none_or(|ok| ok(*c))).take(room).collect();
        self.changed |= !new.is_empty() || !range.is_empty();
        self.text.replace_range(range.clone(), &new);
        let end = range.start + new.len();
        self.move_to(end, cx);
        cx.emit(FieldEvent::Typed);
        range.start..end
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }
    fn set_selected_text_range(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.range_from_utf16(&range);
        self.reversed = false;
        cx.notify();
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to_utf16(self.text.len()))
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.replace(range, new, cx);
    }
    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, selected: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let put = self.replace(range, new, cx);
        if let Some(s) = selected {
            let start = self.to_utf16(put.start);
            let r = self.range_from_utf16(&(start + s.start..start + s.end));
            self.selected = r.start.min(put.end)..r.end.min(put.end);
        }
        self.marked = Some(put).filter(|r| !r.is_empty());
    }
    fn bounds_for_range(&mut self, range: Range<usize>, b: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let at = |i| b.origin + self.place_of(i) - self.scroll;
        Some(Bounds::from_corners(at(range.start), at(range.end) + point(px(0.), self.row_height)))
    }
    fn selection_bounds_for_range(&mut self, range: Range<usize>, b: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, b, window, cx).into_iter().collect()
    }
    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to_utf16(self.at(p)))
    }
}

fn place_in(rows: &[(usize, ShapedLine)], at: usize, height: Pixels) -> Point<Pixels> {
    let row = rows.iter().rposition(|(start, _)| *start <= at).unwrap_or(0);
    rows.get(row).map_or(Point::default(), |(start, line)| point(line.x_for_index(at - start), height * row as f32))
}

/// The text itself, with its cursor and what is selected.
struct Line(Entity<Field>);
struct Shaped {
    rows: Vec<(usize, ShapedLine)>,
    marks: Vec<PaintQuad>,
    scroll: Point<Pixels>,
}
impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Shaped;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * self.0.read(cx).lines as f32).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Shaped {
        let f = self.0.read(cx);
        let focused = f.focus.is_focused(window);
        let style = window.text_style();
        let (text, color) = if f.text.is_empty() { (f.placeholder.clone(), mute().into()) } else { (f.drawn(), style.color) };
        let run = |len, marked: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: marked.then(|| UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
            strikethrough: None,
        };
        let size = style.font_size.to_pixels(window.rem_size());
        let marked = f.marked.as_ref().map(|m| f.to_drawn(m.start)..f.to_drawn(m.end)).unwrap_or_default();
        let (mut rows, mut start) = (Vec::new(), 0);
        for line in text.split('\n') {
            let cut = |at: usize| at.clamp(start, start + line.len()) - start;
            let (from, to) = (cut(marked.start), cut(marked.end));
            let runs: Vec<_> = [run(from, false), run(to - from, true), run(line.len() - to, false)].into_iter().filter(|r| r.len > 0).collect();
            rows.push((start, window.text_system().shape_line(line.to_owned().into(), size, &runs, None)));
            start += line.len() + 1;
        }
        let height = window.line_height();
        let place = |at: usize| if f.text.is_empty() { Point::default() } else { place_in(&rows, f.to_drawn(at), height) };
        let cursor = place(f.cursor());
        // Along each axis: as it was, unless the cursor would be out of sight or there would be nothing to see.
        let keep = |was: Pixels, cursor: Pixels, long: Pixels, all: Pixels, seen: Pixels| was.min((all - seen).max(px(0.))).min(cursor).max(cursor + long - seen).max(px(0.));
        let widest = if f.text.is_empty() { px(0.) } else { rows.iter().map(|r| r.1.width()).fold(px(0.), Pixels::max) };
        let scroll = point(keep(f.scroll.x, cursor.x, px(2.), widest + px(2.), b.size.width), keep(f.scroll.y, cursor.y, height, height * rows.len() as f32, b.size.height));
        let bar = |from: Point<Pixels>, wide: Pixels, color: Rgba| fill(Bounds::new(b.origin + from - scroll, gpui::size(wide, height)), color);
        let mut marks = Vec::new();
        if focused && !f.selected.is_empty() {
            let (from, to) = (f.to_drawn(f.selected.start), f.to_drawn(f.selected.end));
            for (i, (start, line)) in rows.iter().enumerate().filter(|(_, (start, line))| *start <= to && start + line.len() >= from) {
                let x = |at: usize| line.x_for_index(at.clamp(*start, start + line.len()) - start);
                marks.push(bar(point(x(from), height * i as f32), (x(to) - x(from)).max(px(3.)), rgba(0xa18aff55)));
            }
        } else if focused {
            marks.push(bar(cursor, px(1.5), rgb(TEXT)));
        }
        Shaped { rows, marks, scroll }
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), shaped: &mut Shaped, window: &mut Window, cx: &mut App) {
        let focus = self.0.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(b, self.0.clone()), cx);
        window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
            for mark in shaped.marks.drain(..) {
                window.paint_quad(mark);
            }
            let height = window.line_height();
            for (i, (_, line)) in shaped.rows.iter().enumerate() {
                let _ = line.paint(b.origin - shaped.scroll + point(px(0.), height * i as f32), height, TextAlign::Left, None, window, cx);
            }
        });
        let height = window.line_height();
        self.0.update(cx, |f, _| {
            f.rows = std::mem::take(&mut shaped.rows);
            f.row_height = height;
            f.bounds = Some(b);
            f.scroll = shaped.scroll;
        });
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        div()
            .id("field")
            .key_context("Field")
            .track_focus(&self.focus)
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|f, _: &Backspace, window, cx| f.erase(f.before(f.cursor()), window, cx)))
            .on_action(cx.listener(|f, _: &Delete, window, cx| f.erase(f.after(f.cursor()), window, cx)))
            .on_action(cx.listener(|f, _: &Left, _, cx| f.move_to(if f.selected.is_empty() { f.before(f.cursor()) } else { f.selected.start }, cx)))
            .on_action(cx.listener(|f, _: &Right, _, cx| f.move_to(if f.selected.is_empty() { f.after(f.cursor()) } else { f.selected.end }, cx)))
            .on_action(cx.listener(|f, _: &SelectLeft, _, cx| f.select_to(f.before(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &SelectRight, _, cx| f.select_to(f.after(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &Home, _, cx| f.move_to(f.line_start(), cx)))
            .on_action(cx.listener(|f, _: &End, _, cx| f.move_to(f.line_end(), cx)))
            .on_action(cx.listener(|f, _: &SelectHome, _, cx| f.select_to(f.line_start(), cx)))
            .on_action(cx.listener(|f, _: &SelectEnd, _, cx| f.select_to(f.line_end(), cx)))
            .on_action(cx.listener(|f, _: &Up, _, cx| f.move_line(false, cx)))
            .on_action(cx.listener(|f, _: &Down, _, cx| f.move_line(true, cx)))
            .on_action(cx.listener(|f, _: &SelectAll, _, cx| f.select_all(cx)))
            .on_action(cx.listener(|f, _: &Copy, _, cx| f.copy(cx)))
            .on_action(cx.listener(|f, _: &Cut, window, cx| {
                f.copy(cx);
                f.replace_text_in_range(None, "", window, cx);
            }))
            .on_action(cx.listener(|f, _: &Paste, window, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    f.replace_text_in_range(None, &text, window, cx);
                }
            }))
            .on_action(cx.listener(|f, _: &Enter, window, cx| {
                if f.lines > 1 {
                    return f.replace_text_in_range(None, "\n", window, cx);
                }
                f.done(cx);
                cx.emit(FieldEvent::Entered);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|f, e: &MouseDownEvent, window, cx| {
                    window.focus(&f.focus, cx);
                    f.selecting = true;
                    let at = f.at(e.position);
                    match e.click_count {
                        1 if e.modifiers.shift => f.select_to(at, cx),
                        1 => f.move_to(at, cx),
                        _ => f.select_all(cx),
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|f, _, _, _| f.selecting = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|f, _, _, _| f.selecting = false))
            .on_mouse_move(cx.listener(|f, e: &MouseMoveEvent, _, cx| {
                if f.selecting {
                    f.select_to(f.at(e.position), cx);
                }
            }))
            .w_full()
            .h(px(self.height))
            .flex()
            .items_center()
            .px(px(12.))
            .rounded(px(10.))
            .bg(rgb(INK))
            .border_1()
            .border_color(if focused { rgb(ACCENT) } else { line_strong() })
            .text_size(px(14.))
            .line_height(px(20.))
            .child(Line(cx.entity()))
    }
}
