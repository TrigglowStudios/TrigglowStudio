//! Just enough of libobs (C API) to compose a scene and draw it in a window of ours.
use libloading::Library;
use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;
use std::sync::OnceLock;

#[repr(C)]
struct VideoInfo {
    module: *const c_char,
    fps_num: u32,
    fps_den: u32,
    base_w: u32,
    base_h: u32,
    out_w: u32,
    out_h: u32,
    format: i32,
    adapter: u32,
    gpu: bool,
    space: i32,
    range: i32,
    scale: i32,
}
#[repr(C)]
struct AudioInfo {
    rate: u32,
    speakers: i32,
}
#[cfg(windows)]
#[repr(C)]
struct GsWindow {
    hwnd: P,
}
#[cfg(target_os = "linux")]
#[repr(C)]
struct GsWindow {
    id: u32,
    display: P,
}
#[repr(C)]
struct InitData {
    window: GsWindow,
    cx: u32,
    cy: u32,
    backbuffers: u32,
    format: i32,
    zs: i32,
    adapter: u32,
}
#[repr(C)]
struct Vec2 {
    x: f32,
    y: f32,
}
type P = *mut c_void;
type Draw = extern "C" fn(P, u32, u32);
/// The engine is loaded at run time: on Windows it is the official OBS build in `TRIGGLOW_OBS_DIR`, on Linux the system's.
static LIB: OnceLock<Library> = OnceLock::new();
fn lib() -> &'static Library {
    LIB.get_or_init(|| {
        unsafe {
            Library::new(if cfg!(windows) {
                "obs.dll"
            } else {
                "libobs.so.0"
            })
        }
        .expect("libobs")
    })
}
macro_rules! engine {
    ($($(#[$m:meta])* fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {$(
        $(#[$m])*
        unsafe fn $name($($a: $t),*) $(-> $r)? {
            static F: OnceLock<unsafe extern "C" fn($($t),*) $(-> $r)?> = OnceLock::new();
            unsafe { F.get_or_init(|| *lib().get(concat!(stringify!($name), "\0").as_bytes()).expect(stringify!($name)))($($a),*) }
        }
    )*};
}
engine! {
    fn obs_startup(locale: *const c_char, dir: *const c_char, store: P) -> bool;
    fn obs_get_version_string() -> *const c_char;
    fn obs_reset_video(v: *mut VideoInfo) -> i32;
    fn obs_reset_audio(a: *const AudioInfo) -> bool;
    fn obs_open_module(m: *mut P, path: *const c_char, data: *const c_char) -> i32;
    fn obs_init_module(m: P) -> bool;
    fn obs_post_load_modules();
    fn obs_data_create_from_json(j: *const c_char) -> P;
    fn obs_data_release(d: P);
    fn obs_source_create(id: *const c_char, name: *const c_char, settings: P, hotkeys: P) -> P;
    fn obs_scene_create(name: *const c_char) -> P;
    fn obs_scene_add(scene: P, source: P) -> P;
    fn obs_scene_get_source(scene: P) -> P;
    fn obs_sceneitem_set_pos(i: P, p: *const Vec2);
    fn obs_sceneitem_set_rot(i: P, r: f32);
    fn obs_set_output_source(ch: u32, s: P);
    fn obs_display_create(d: *const InitData, bg: u32) -> P;
    fn obs_display_resize(d: P, w: u32, h: u32);
    fn obs_display_add_draw_callback(d: P, f: Draw, p: P);
    fn obs_render_main_texture();
    fn obs_get_active_fps() -> f64;
    fn obs_get_total_frames() -> u32;
    fn obs_get_lagged_frames() -> u32;
    fn gs_viewport_push();
    fn gs_viewport_pop();
    fn gs_projection_push();
    fn gs_projection_pop();
    fn gs_ortho(l: f32, r: f32, t: f32, b: f32, n: f32, f: f32);
    fn gs_set_viewport(x: i32, y: i32, w: i32, h: i32);
    fn obs_add_data_path(p: *const c_char);
    #[cfg(target_os = "linux")]
    fn obs_set_nix_platform(p: i32);
    #[cfg(target_os = "linux")]
    fn obs_set_nix_platform_display(d: P);
}
const W: u32 = 1920;
const H: u32 = 1080;

extern "C" fn draw(_: P, cx: u32, cy: u32) {
    let k = (cx as f32 / W as f32).min(cy as f32 / H as f32);
    let (w, h) = ((W as f32 * k) as i32, (H as f32 * k) as i32);
    unsafe {
        gs_viewport_push();
        gs_projection_push();
        gs_ortho(0., W as f32, 0., H as f32, -100., 100.);
        gs_set_viewport((cx as i32 - w) / 2, (cy as i32 - h) / 2, w, h);
        obs_render_main_texture();
        gs_projection_pop();
        gs_viewport_pop();
    }
}

pub struct Engine {
    display: P,
    spinner: P,
    angle: f32,
}
fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

impl Engine {
    pub fn start(native: P, overlay: &str) -> Engine {
        unsafe {
            #[cfg(target_os = "linux")]
            {
                obs_set_nix_platform(1);
                obs_set_nix_platform_display(native);
            }
            #[cfg(windows)]
            let _ = native;
            let root = std::env::var("TRIGGLOW_OBS_DIR")
                .unwrap_or_default()
                .replace('\\', "/");
            if cfg!(windows) {
                obs_add_data_path(c(&format!("{root}/data/libobs/")).as_ptr());
            }
            assert!(
                obs_startup(c("en-US").as_ptr(), null_mut(), null_mut()),
                "obs_startup"
            );
            let module = c(if cfg!(windows) {
                "libobs-d3d11"
            } else {
                "libobs-opengl"
            });
            let mut v = VideoInfo {
                module: module.as_ptr(),
                fps_num: 30,
                fps_den: 1,
                base_w: W,
                base_h: H,
                out_w: 1280,
                out_h: 720,
                format: 2,
                adapter: 0,
                gpu: true,
                space: 2,
                range: 1,
                scale: 2,
            };
            let r = obs_reset_video(&mut v);
            assert_eq!(r, 0, "obs_reset_video");
            assert!(
                obs_reset_audio(&AudioInfo {
                    rate: 48000,
                    speakers: 2
                }),
                "obs_reset_audio"
            );
            for m in [
                "image-source",
                "text-freetype2",
                "obs-filters",
                "obs-browser",
            ] {
                let (bin, data) = if cfg!(windows) {
                    (
                        format!("{root}/obs-plugins/64bit/{m}.dll"),
                        format!("{root}/data/obs-plugins/{m}"),
                    )
                } else {
                    (
                        format!("/usr/lib/x86_64-linux-gnu/obs-plugins/{m}.so"),
                        format!("/usr/share/obs/obs-plugins/{m}"),
                    )
                };
                let mut p = null_mut();
                let r = obs_open_module(&mut p, c(&bin).as_ptr(), c(&data).as_ptr());
                eprintln!("module {m}: open={r} init={}", r == 0 && obs_init_module(p));
            }
            obs_post_load_modules();
            let scene = obs_scene_create(c("Escena").as_ptr());
            let add = |id: &str, json: &str, x: f32, y: f32| {
                let d = obs_data_create_from_json(c(json).as_ptr());
                let s = obs_source_create(
                    c(id).as_ptr(),
                    c(&format!("{id}{x}")).as_ptr(),
                    d,
                    null_mut(),
                );
                obs_data_release(d);
                assert!(!s.is_null(), "source {id}");
                let i = obs_scene_add(scene, s);
                obs_sceneitem_set_pos(i, &Vec2 { x, y });
                i
            };
            add(
                "color_source_v3",
                r#"{"color":4281811473,"width":1920,"height":1080}"#,
                0.,
                0.,
            );
            let spinner = add(
                "color_source_v3",
                r#"{"color":4287295296,"width":420,"height":420}"#,
                960.,
                540.,
            );
            add(
                "color_source_v3",
                r#"{"color":2164260863,"width":1100,"height":220}"#,
                410.,
                430.,
            ); // half-transparent
            add(
                "text_ft2_source_v2",
                r#"{"text":"libobs","font":{"face":"DejaVu Sans","size":140},"color1":4294967295,"color2":4294967295}"#,
                720.,
                450.,
            );
            // A page with a transparent background, like the overlays (only where OBS brings its browser).
            add(
                "browser_source",
                &format!(r#"{{"url":"{overlay}","width":900,"height":300}}"#),
                510.,
                700.,
            );
            obs_set_output_source(0, obs_scene_get_source(scene));
            eprintln!(
                "libobs {}",
                std::ffi::CStr::from_ptr(obs_get_version_string()).to_string_lossy()
            );
            Engine {
                display: null_mut(),
                spinner,
                angle: 0.,
            }
        }
    }
    pub fn show_in(&mut self, window: u64, native: P, w: u32, h: u32) {
        unsafe {
            if self.display.is_null() {
                #[cfg(target_os = "linux")]
                let target = GsWindow {
                    id: window as u32,
                    display: native,
                };
                #[cfg(windows)]
                let target = {
                    let _ = native;
                    GsWindow { hwnd: window as P }
                };
                let d = InitData {
                    window: target,
                    cx: w,
                    cy: h,
                    backbuffers: 0,
                    format: 5,
                    zs: 0,
                    adapter: 0,
                };
                self.display = obs_display_create(&d, 0);
                assert!(!self.display.is_null(), "obs_display_create");
                obs_display_add_draw_callback(self.display, draw, null_mut());
            } else {
                obs_display_resize(self.display, w, h);
            }
        }
    }
    pub fn tick(&mut self) {
        self.angle += 1.5;
        unsafe { obs_sceneitem_set_rot(self.spinner, self.angle) }
    }
    pub fn stats(&self) -> String {
        unsafe {
            format!(
                "{:.0} fps · {} fotogramas · {} perdidos",
                obs_get_active_fps(),
                obs_get_total_frames(),
                obs_get_lagged_frames()
            )
        }
    }
}
