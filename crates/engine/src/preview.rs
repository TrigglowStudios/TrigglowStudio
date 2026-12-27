//! What is drawn in the app's windows: what goes out, or a scene or a source, with the editor's marks over it.
use crate::ffi::*;
use crate::{Engine, Size};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use studio_core::studio::editor::{Editor, Rect};
use studio_core::studio::mouse::{Mouse, Region, handles};

/// The colour around the picture, and those of the marks (0xAARRGGBB).
const AROUND: u32 = 0xff13_0f11; // this one, 0xAABBGGRR
const ACCENT: u32 = 0xffa1_8aff;
const CROPPING: u32 = 0xff5c_d6ff;
const GUIDE: u32 = 0xffff_5c8a;
const FAINT: u32 = 0x99ef_e9e1;
const WHITE: u32 = 0xffff_ffff;

/// Outlines, handles and lines, in the canvas's pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    outlines: Vec<(Rect, u32, f32)>,
    handles: Vec<(f64, f64)>,
    guides: (Option<f64>, Option<f64>),
}

impl Marks {
    pub fn of(e: &Editor, mouse: &Mouse) -> Marks {
        let items = &e.scene().items;
        let hovered = items.iter().find(|i| Some(i.id) == mouse.hover && i.visible && !e.selected.contains(&i.id));
        let colour = |locked| {
            if locked {
                FAINT
            } else if mouse.cropping() {
                CROPPING
            } else {
                ACCENT
            }
        };
        let selected = items.iter().filter(|i| i.visible && e.selected.contains(&i.id)).map(|i| (e.outline(i), colour(i.locked), 2.));
        Marks {
            outlines: hovered.map(|i| (e.outline(i), FAINT, 1.)).into_iter().chain(selected).collect(),
            handles: handles(e).into_iter().map(|h| h.1).collect(),
            guides: mouse.guides,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Shows {
    /// What goes out.
    Program,
    /// A scene or a source, by its id.
    Only(String),
}

struct Drawn {
    /// Null: what goes out.
    source: P,
    size: Size,
    marks: Marks,
}

// The engine draws from its own thread, with the lock; its sources can be used from any.
unsafe impl Send for Drawn {}

/// A window of ours the engine draws in.
pub struct Display {
    handle: P,
    drawn: Arc<Mutex<Drawn>>,
    shows: Shows,
}

extern "C" fn on_draw(p: P, w: u32, h: u32) {
    let drawn = unsafe { &*(p as *const Mutex<Drawn>) }.lock().unwrap_or_else(|e| e.into_inner());
    let size = if drawn.source.is_null() { drawn.size } else { unsafe { Size::new(obs_source_get_width(drawn.source).into(), obs_source_get_height(drawn.source).into()) } };
    if size.width < 1. || size.height < 1. {
        return;
    }
    let region = Region::new((size.width, size.height), (w.into(), h.into()));
    unsafe {
        gs_viewport_push();
        gs_projection_push();
        gs_ortho(0., size.width as f32, 0., size.height as f32, -100., 100.);
        let shown = (size.width / region.per_px, size.height / region.per_px);
        gs_set_viewport(region.x.round() as i32, region.y.round() as i32, shown.0.round() as i32, shown.1.round() as i32);
        if drawn.source.is_null() {
            obs_render_main_texture();
        } else {
            obs_source_video_render(drawn.source);
        }
        gs_ortho(0., w as f32, 0., h as f32, -100., 100.);
        gs_set_viewport(0, 0, w as i32, h as i32);
        draw_marks(&drawn.marks, &region, size);
        gs_projection_pop();
        gs_viewport_pop();
    }
}

unsafe fn draw_marks(m: &Marks, region: &Region, canvas: Size) {
    unsafe {
        let solid = obs_get_base_effect(3);
        let colour = gs_effect_get_param_by_name(solid, c"color".as_ptr());
        let fill = |x: f64, y: f64, w: f64, h: f64, c: u32| {
            if w < 1. || h < 1. {
                return;
            }
            gs_effect_set_color(colour, c);
            gs_matrix_push();
            gs_matrix_translate3f(x as f32, y as f32, 0.);
            while gs_effect_loop(solid, c"Solid".as_ptr()) {
                gs_draw_sprite(null_mut(), 0, w as u32, h as u32);
            }
            gs_matrix_pop();
        };
        let at = |x: f64, y: f64| ((x / region.per_px + region.x).round(), (y / region.per_px + region.y).round());
        let frame = |(x, y): (f64, f64), (x2, y2): (f64, f64), t: f64, c: u32| {
            fill(x, y, x2 - x, t, c);
            fill(x, y2 - t, x2 - x, t, c);
            fill(x, y + t, t, y2 - y - 2. * t, c);
            fill(x2 - t, y + t, t, y2 - y - 2. * t, c);
        };
        gs_matrix_push();
        gs_matrix_identity();
        gs_blend_state_push();
        gs_blend_function(4, 5); // GS_BLEND_SRCALPHA, GS_BLEND_INVSRCALPHA
        let ((left, top), (right, bottom)) = (at(0., 0.), at(canvas.width, canvas.height));
        if let Some(x) = m.guides.0 {
            fill(at(x, 0.).0, top, 1., bottom - top, GUIDE);
        }
        if let Some(y) = m.guides.1 {
            fill(left, at(0., y).1, right - left, 1., GUIDE);
        }
        for (r, c, thick) in &m.outlines {
            frame(at(r.x, r.y), at(r.x + r.width, r.y + r.height), f64::from(*thick), *c);
        }
        for (x, y) in &m.handles {
            let (x, y) = at(*x, *y);
            fill(x - 4., y - 4., 8., 8., WHITE);
            frame((x - 4., y - 4.), (x + 4., y + 4.), 1., ACCENT);
        }
        gs_blend_state_pop();
        gs_matrix_pop();
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        unsafe {
            obs_display_remove_draw_callback(self.handle, on_draw, Arc::as_ptr(&self.drawn) as P);
            obs_display_destroy(self.handle);
        }
        self.point_at(null_mut());
    }
}

impl Display {
    fn point_at(&self, source: P) {
        let mut drawn = self.drawn.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            // Its own count: it stays whole while it is drawn, and its videos play though it isn't on.
            if !source.is_null() {
                obs_source_get_ref(source);
                obs_source_inc_showing(source);
            }
            if !drawn.source.is_null() {
                obs_source_dec_showing(drawn.source);
                obs_source_release(drawn.source);
            }
        }
        drawn.source = source;
    }
    pub fn resize(&self, w: u32, h: u32) {
        unsafe { obs_display_resize(self.handle, w, h) };
    }
    /// Hidden, it costs nothing.
    pub fn set_enabled(&self, on: bool) {
        unsafe { obs_display_set_enabled(self.handle, on) };
    }
    pub fn mark(&self, marks: Marks) {
        self.drawn.lock().unwrap_or_else(|e| e.into_inner()).marks = marks;
    }
}

/// The picture of what goes out: rows of BGRA.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Engine {
    /// To be dropped before the engine, and before the window.
    pub fn display(&self, window: Target, (w, h): (u32, u32), shows: Shows) -> Option<Display> {
        let init = InitData { window, cx: w, cy: h, backbuffers: 0, format: 5, zs: 0, adapter: 0 };
        let handle = unsafe { obs_display_create(&init, AROUND) };
        if handle.is_null() {
            return None;
        }
        let drawn = Arc::new(Mutex::new(Drawn { source: null_mut(), size: self.canvas, marks: Marks::default() }));
        let mut display = Display { handle, drawn, shows: Shows::Program };
        self.point(&mut display, shows);
        unsafe { obs_display_add_draw_callback(handle, on_draw, Arc::as_ptr(&display.drawn) as P) };
        Some(display)
    }
    /// False when what it should show isn't there.
    pub fn point(&self, display: &mut Display, shows: Shows) -> bool {
        let source = match &shows {
            Shows::Program => null_mut(),
            Shows::Only(id) => match self.scenes.get(id).map(|s| s.source()).or_else(|| self.sources.get(id).map(|s| s.handle.get())) {
                Some(p) => p,
                None => return false,
            },
        };
        if display.shows != shows {
            display.point_at(source);
            display.shows = shows;
        }
        true
    }

    /// What goes out right now, that wide.
    pub fn picture(&self, width: u32) -> Option<Picture> {
        let height = (f64::from(width) * self.canvas.height / self.canvas.width).round() as u32;
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        unsafe {
            obs_enter_graphics();
            let (to, copy) = (gs_texrender_create(5, 0), gs_stagesurface_create(width, height, 5));
            if gs_texrender_begin(to, width, height) {
                gs_ortho(0., self.canvas.width as f32, 0., self.canvas.height as f32, -100., 100.);
                gs_blend_state_push();
                gs_blend_function(1, 0); // GS_BLEND_ONE, GS_BLEND_ZERO
                obs_render_main_texture();
                gs_blend_state_pop();
                gs_texrender_end(to);
                gs_stage_texture(copy, gs_texrender_get_texture(to));
                let (mut rows, mut line) = (null_mut(), 0);
                if gs_stagesurface_map(copy, &mut rows, &mut line) {
                    for y in 0..height as usize {
                        bgra.extend_from_slice(std::slice::from_raw_parts(rows.add(y * line as usize), width as usize * 4));
                    }
                    gs_stagesurface_unmap(copy);
                }
            }
            gs_stagesurface_destroy(copy);
            gs_texrender_destroy(to);
            obs_leave_graphics();
        }
        (!bgra.is_empty()).then_some(Picture { width, height, bgra })
    }
    /// A PNG of it at its full size.
    pub fn screenshot(&self, file: &std::path::Path) -> Result<(), String> {
        let p = self.picture(self.canvas.width as u32).ok_or("no picture")?;
        let rgb: Vec<u8> = p.bgra.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0]]).collect();
        image::save_buffer(file, &rgb, p.width, p.height, image::ColorType::Rgb8).map_err(|e| e.to_string())
    }
}
