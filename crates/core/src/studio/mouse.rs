//! The mouse on the preview: what is under it, and moving, resizing and cropping, holding on to the edges and centres
//! of the canvas and of the other items. All in the canvas's pixels.
use super::editor::{Editor, Rect, Transform};
use super::scenes::{Crop, Item};

/// Which sides a handle moves: -1 left or top, 1 right or bottom, 0 neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(pub i8, pub i8);

impl Handle {
    const ALL: [Handle; 8] = [Handle(-1, -1), Handle(0, -1), Handle(1, -1), Handle(1, 0), Handle(1, 1), Handle(0, 1), Handle(-1, 1), Handle(-1, 0)];
    fn is_corner(self) -> bool {
        self.0 != 0 && self.1 != 0
    }
    fn at(self, r: &Rect) -> (f64, f64) {
        let along = |side: i8, from: f64, len: f64| from + len * (f64::from(side) + 1.) / 2.;
        (along(self.0, r.x, r.width), along(self.1, r.y, r.height))
    }
}

/// Where the engine draws the canvas inside the preview: its corner, and canvas pixels per pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub per_px: f64,
}

impl Region {
    /// All of it, centred.
    pub fn new(canvas: (f64, f64), preview: (f64, f64)) -> Region {
        let per_px = (canvas.0 / preview.0.max(1.)).max(canvas.1 / preview.1.max(1.));
        Region { x: (preview.0 - canvas.0 / per_px) / 2., y: (preview.1 - canvas.1 / per_px) / 2., per_px }
    }
    pub fn to_canvas(&self, (x, y): (f64, f64)) -> (f64, f64) {
        ((x - self.x) * self.per_px, (y - self.y) * self.per_px)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Move,
    Resize(Handle),
    Crop(Handle, Transform),
}

struct Drag {
    from: (f64, f64),
    doing: Doing,
    /// Each one's outline when it began; what was pressed goes first.
    items: Vec<(u32, Rect)>,
    turned: bool,
    alerts: bool,
}

#[derive(Default)]
pub struct Mouse {
    drag: Option<Drag>,
    /// Under it, for its thin outline.
    pub hover: Option<u32>,
    /// The lines it holds on to: across, and down.
    pub guides: (Option<f64>, Option<f64>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    Move,
    Resize(Handle),
}

/// Handles are only for one item, and a turned one only has corners: it keeps its shape.
pub fn handles(e: &Editor) -> Vec<(Handle, (f64, f64))> {
    let mut selected = e.scene().items.iter().filter(|i| e.selected.contains(&i.id));
    let (Some(item), None) = (selected.next(), selected.next()) else { return Vec::new() };
    if !item.visible || item.locked {
        return Vec::new();
    }
    let outline = e.outline(item);
    Handle::ALL.into_iter().filter(|h| is_upright(item) || h.is_corner()).map(|h| (h, h.at(&outline))).collect()
}
fn is_upright(item: &Item) -> bool {
    item.rotation.unwrap_or(0.) % 360. == 0.
}

/// The top one there. Locked ones are out of its way.
pub fn item_at(e: &Editor, at: (f64, f64)) -> Option<u32> {
    let there = |i: &&Item| {
        let r = e.outline(i);
        i.visible && !i.locked && r.width > 0. && r.holds(at)
    };
    e.scene().items.iter().rev().find(there).map(|i| i.id)
}
fn handle_at(e: &Editor, at: (f64, f64), per_px: f64) -> Option<Handle> {
    let near = 9. * per_px;
    handles(e).into_iter().find(|(_, h)| (h.0 - at.0).abs() <= near && (h.1 - at.1).abs() <= near).map(|(h, _)| h)
}

impl Mouse {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn cropping(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| matches!(d.doing, Doing::Crop(..)))
    }

    pub fn press(&mut self, e: &mut Editor, at: (f64, f64), per_px: f64, keys: Keys) {
        let handle = handle_at(e, at, per_px);
        let hit = if handle.is_some() { e.selected.iter().next().copied() } else { item_at(e, at) };
        if let Some(id) = hit.filter(|_| keys.control) {
            return e.select(Some(id), true);
        }
        if hit.is_none_or(|id| !e.selected.contains(&id)) {
            e.select(hit, false);
        }
        let Some(item) = hit.and_then(|id| e.item(id)) else { return };
        let (alerts, turned) = (e.is_alerts(item), !is_upright(item));
        let doing = match handle {
            None => Doing::Move,
            // What is fitted into a box is cropped in its own window.
            Some(h) if keys.alt && !turned && !alerts && item.bounds.is_none() => Doing::Crop(h, e.transform(item.id).expect("it is there")),
            Some(h) => Doing::Resize(h),
        };
        let mut items = vec![(item.id, e.outline(item))];
        if doing == Doing::Move {
            let others = e.scene().items.iter().filter(|i| i.id != item.id && e.selected.contains(&i.id) && i.visible && !i.locked && !e.is_alerts(i));
            items.extend(others.map(|i| (i.id, e.outline(i))));
        }
        e.new_step();
        self.drag = Some(Drag { from: at, doing, items, turned, alerts });
    }

    /// Whether anything has to be drawn again, and the cursor.
    pub fn moved(&mut self, e: &mut Editor, at: (f64, f64), per_px: f64, keys: Keys) -> (bool, Cursor) {
        let Some(drag) = &self.drag else {
            let handle = handle_at(e, at, per_px);
            let under = item_at(e, at).filter(|_| handle.is_none());
            let cursor = match (handle, under.and_then(|id| e.item(id))) {
                (Some(h), _) => Cursor::Resize(h),
                (None, Some(i)) if !e.is_alerts(i) => Cursor::Move,
                _ => Cursor::Arrow,
            };
            let changed = self.hover != under;
            self.hover = under;
            return (changed, cursor);
        };
        let (dx, dy) = (at.0 - drag.from.0, at.1 - drag.from.1);
        let (id, before) = drag.items[0];
        self.guides = (None, None);
        match drag.doing {
            Doing::Move if drag.alerts => (false, Cursor::Arrow),
            Doing::Move => {
                let all = Rect::around(drag.items.iter().map(|i| i.1)).expect("at least one");
                let mut to = Rect { x: all.x + dx, y: all.y + dy, ..all };
                if !keys.alt {
                    (to, self.guides) = snap(e, to, &drag.items, 10. * per_px);
                }
                let (dx, dy) = ((to.x - all.x).round(), (to.y - all.y).round());
                for (id, r) in &drag.items {
                    e.set_outline(*id, Rect { x: r.x + dx, y: r.y + dy, ..*r }, "drag");
                }
                (true, Cursor::Move)
            }
            Doing::Resize(h) => {
                e.set_outline(id, resized(before, h, (dx, dy), !keys.shift || drag.turned), "drag");
                (true, Cursor::Resize(h))
            }
            Doing::Crop(h, was) => {
                if let Some(to) = cropped(e, id, &was, h, (dx, dy)) {
                    e.set_transform(id, to, "drag");
                }
                (true, Cursor::Resize(h))
            }
        }
    }

    pub fn release(&mut self) {
        (self.drag, self.guides) = (None, (None, None));
    }
}

/// The opposite side stays put; a corner keeps the shape.
fn resized(b: Rect, h: Handle, (dx, dy): (f64, f64), keep_shape: bool) -> Rect {
    let grown = |side: i8, len: f64, by: f64| (len + f64::from(side) * by).max(16.);
    let (mut width, mut height) = (grown(h.0, b.width, dx), grown(h.1, b.height, dy));
    if h.is_corner() && keep_shape {
        let k = (width / b.width.max(1.)).max(height / b.height.max(1.));
        (width, height) = (b.width * k, b.height * k);
    }
    let x = if h.0 < 0 { b.x + b.width - width } else { b.x };
    let y = if h.1 < 0 { b.y + b.height - height } else { b.y };
    Rect { x: x.round(), y: y.round(), width: width.round(), height: height.round() }
}

/// That side is cropped, in the source's pixels, and the rest of the picture stays where it was.
fn cropped(e: &Editor, id: u32, was: &Transform, h: Handle, (dx, dy): (f64, f64)) -> Option<Transform> {
    let all = e.natural_size(e.item(id)?);
    let c = was.crop;
    let (kx, ky) = (was.width / (all.width - (c.left + c.right) as f64), was.height / (all.height - (c.top + c.bottom) as f64));
    if !(kx.is_finite() && ky.is_finite() && kx > 0. && ky > 0.) {
        return None;
    }
    let cut = |side: u32, by: f64, other: u32, len: f64| (side as f64 + by).round().clamp(0., (len - other as f64 - 1.).max(0.)) as u32;
    let crop = Crop {
        left: if h.0 < 0 { cut(c.left, dx / kx, c.right, all.width) } else { c.left },
        right: if h.0 > 0 { cut(c.right, -dx / kx, c.left, all.width) } else { c.right },
        top: if h.1 < 0 { cut(c.top, dy / ky, c.bottom, all.height) } else { c.top },
        bottom: if h.1 > 0 { cut(c.bottom, -dy / ky, c.top, all.height) } else { c.bottom },
    };
    Some(Transform {
        x: was.x + (crop.left as f64 - c.left as f64) * kx,
        y: was.y + (crop.top as f64 - c.top as f64) * ky,
        width: (all.width - (crop.left + crop.right) as f64) * kx,
        height: (all.height - (crop.top + crop.bottom) as f64) * ky,
        crop,
        ..*was
    })
}

/// Its edges and centre, to those of the canvas and to the edges of the other items, if any is that near.
fn snap(e: &Editor, r: Rect, moving: &[(u32, Rect)], near: f64) -> (Rect, (Option<f64>, Option<f64>)) {
    let others = e.scene().items.iter().filter(|i| i.visible && !moving.iter().any(|m| m.0 == i.id)).map(|i| e.outline(i));
    let others: Vec<_> = others.filter(|r| r.width > 0.).collect();
    let canvas = e.collection.canvas;
    let to = |from: f64, len: f64, whole: f64, edges: &dyn Fn(&Rect) -> [f64; 2]| {
        let lines = [0., whole, whole / 2.].into_iter().chain(others.iter().flat_map(edges));
        let best = lines.flat_map(|line| [from, from + len, from + len / 2.].map(|own| (line - own, line))).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
        best.filter(|b| b.0.abs() <= near).map_or((from, None), |(by, line)| (from + by, Some(line)))
    };
    let (x, across) = to(r.x, r.width, canvas.width, &|r| [r.x, r.x + r.width]);
    let (y, down) = to(r.y, r.height, canvas.height, &|r| [r.y, r.y + r.height]);
    (Rect { x, y, ..r }, (across, down))
}

#[cfg(test)]
mod tests {
    use super::super::scenes::{CANVAS, Collection, Hotkeys, Overlay, Scene, Size, WINDOWS, new_id};
    use super::*;

    const NONE: Keys = Keys { control: false, alt: false, shift: false };

    /// Two pictures of 200 × 100, at 100, 100 and at 600, 500, and the alerts over them.
    fn editor() -> (Editor, u32, u32) {
        let scene = Scene { id: new_id("scn"), name: "S".into(), items: Vec::new(), folders: Vec::new(), transition: None };
        let mut e = Editor::new(Collection::new(CANVAS, "S".into(), Vec::new(), vec![scene], Hotkeys::new()), WINDOWS);
        for (name, x, y) in [("A", 100., 100.), ("B", 600., 500.)] {
            e.add_source("image_source", name);
            e.sizes.insert(e.source(name).unwrap().id.clone(), Size::new(200., 100.));
            let id = e.scene().items.last().unwrap().id;
            e.set_outline(id, Rect { x, y, width: 200., height: 100. }, "");
        }
        e.select(None, false);
        let (a, b) = (e.scene().items[0].id, e.scene().items[1].id);
        (e, a, b)
    }
    fn at(e: &Editor, id: u32) -> [f64; 4] {
        let r = e.outline(e.item(id).unwrap());
        [r.x, r.y, r.width, r.height]
    }
    fn drag(e: &mut Editor, from: (f64, f64), to: (f64, f64), keys: Keys) -> Mouse {
        let mut m = Mouse::default();
        m.press(e, from, 1., keys);
        m.moved(e, ((from.0 + to.0) / 2., to.1), 1., keys);
        m.moved(e, to, 1., keys);
        m
    }

    #[test]
    fn the_canvas_in_the_preview() {
        let r = Region::new((1920., 1080.), (960., 640.));
        assert_eq!((r.x, r.y, r.per_px), (0., 50., 2.));
        assert_eq!(r.to_canvas((480., 320.)), (960., 540.));
    }

    #[test]
    fn moves_and_holds_on() {
        let (mut e, a, b) = editor();
        let m = drag(&mut e, (150., 150.), (443., 350.), NONE);
        // Its right edge was 7 px from the other's left one.
        assert_eq!((at(&e, a), m.guides), ([400., 300., 200., 100.], (Some(600.), None)));
        drag(&mut e, (450., 350.), (457., 350.), Keys { alt: true, ..NONE });
        assert_eq!(at(&e, a)[0], 407.);
        // Both selected: together, each at its distance.
        e.select(Some(b), true);
        drag(&mut e, (450., 350.), (480., 380.), Keys { alt: true, ..NONE });
        assert_eq!((at(&e, a)[..2].to_vec(), at(&e, b)[..2].to_vec()), (vec![437., 330.], vec![630., 530.]));
        e.undo();
        assert_eq!((at(&e, a)[0], at(&e, b)[0]), (407., 600.));
        // Nothing there: nothing selected.
        Mouse::default().press(&mut e, (1900., 10.), 1., NONE);
        assert!(e.selected.is_empty());
    }

    #[test]
    fn resizes_from_the_handles() {
        let (mut e, a, _) = editor();
        e.select(Some(a), false);
        assert_eq!(handles(&e).len(), 8);
        drag(&mut e, (300., 200.), (500., 210.), NONE);
        assert_eq!(at(&e, a), [100., 100., 400., 200.], "a corner keeps the shape");
        drag(&mut e, (100., 100.), (200., 150.), Keys { shift: true, ..NONE });
        assert_eq!(at(&e, a), [200., 150., 300., 150.]);
        drag(&mut e, (500., 225.), (0., 225.), NONE);
        assert_eq!(at(&e, a), [200., 150., 16., 150.], "never inside out");
    }

    #[test]
    fn crops_with_alt() {
        let (mut e, a, _) = editor();
        e.select(Some(a), false);
        drag(&mut e, (300., 200.), (500., 300.), NONE); // twice as big
        let m = drag(&mut e, (100., 200.), (150., 200.), Keys { alt: true, ..NONE });
        assert!(m.cropping());
        assert_eq!((at(&e, a), e.item(a).unwrap().crop.unwrap().left), ([150., 100., 350., 200.], 25));
        drag(&mut e, (500., 200.), (-900., 200.), Keys { alt: true, ..NONE });
        assert_eq!(at(&e, a)[2], 2., "one pixel stays");
    }

    #[test]
    fn what_cannot_be_moved() {
        let (mut e, a, _) = editor();
        e.add_overlay(Overlay::Alerts);
        let alerts = e.scene().items.last().unwrap().id;
        drag(&mut e, (960., 540.), (100., 100.), NONE);
        assert_eq!(e.outline(e.item(alerts).unwrap()).centre(), (960., 540.));
        assert_eq!(Mouse::default().moved(&mut e, (960., 540.), 1., NONE).1, Cursor::Arrow);
        e.set_locked(a, true);
        assert_eq!(item_at(&e, (150., 150.)), None);
        e.select(Some(a), false);
        assert!(handles(&e).is_empty());
    }
}
