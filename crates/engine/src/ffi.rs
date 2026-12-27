//! The part of libobs's C API that is used (obs.h, obs-properties.h, graphics.h), found when the library is loaded.
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::sync::OnceLock;

/// Everything of its is behind a pointer to something only it knows.
pub type P = *mut c_void;
pub type S = *const c_char;

#[repr(C)]
pub struct VideoInfo {
    pub module: S,
    pub fps_num: u32,
    pub fps_den: u32,
    pub base_w: u32,
    pub base_h: u32,
    pub out_w: u32,
    pub out_h: u32,
    pub format: i32,
    pub adapter: u32,
    pub gpu: bool,
    pub space: i32,
    pub range: i32,
    pub scale: i32,
}
#[repr(C)]
pub struct AudioInfo {
    pub rate: u32,
    pub speakers: i32,
}
/// A window of the system: its HWND, or its X11 id and display.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Target {
    #[cfg(windows)]
    pub hwnd: P,
    #[cfg(not(windows))]
    pub id: u32,
    #[cfg(not(windows))]
    pub display: P,
}
impl Target {
    /// Its HWND, or its X11 id.
    pub fn new(window: u64) -> Target {
        #[cfg(windows)]
        return Target { hwnd: window as P };
        #[cfg(not(windows))]
        Target { id: window as u32, display: x_display().unwrap_or(std::ptr::null_mut()) }
    }
}
/// A connection to X11, only for the engine.
#[cfg(not(windows))]
pub fn x_display() -> Result<P, String> {
    static DISPLAY: OnceLock<usize> = OnceLock::new();
    let open = || unsafe {
        let x = Library::new("libX11.so.6").ok()?;
        x.get::<unsafe extern "C" fn() -> i32>(b"XInitThreads\0").ok()?();
        let display = x.get::<unsafe extern "C" fn(S) -> P>(b"XOpenDisplay\0").ok()?(std::ptr::null());
        std::mem::forget(x);
        Some(display as usize)
    };
    match *DISPLAY.get_or_init(|| open().unwrap_or(0)) {
        0 => Err("no X11".into()),
        display => Ok(display as P),
    }
}
#[repr(C)]
pub struct InitData {
    pub window: Target,
    pub cx: u32,
    pub cy: u32,
    pub backbuffers: u32,
    pub format: i32,
    pub zs: i32,
    pub adapter: u32,
}
#[repr(C)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}
#[repr(C)]
pub struct ItemCrop {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
#[repr(C)]
pub struct CallData {
    pub stack: *mut u8,
    pub size: usize,
    pub capacity: usize,
    pub fixed: bool,
}
#[repr(C)]
pub struct DStr {
    pub array: *mut c_char,
    pub len: usize,
    pub capacity: usize,
}

pub type OnDraw = extern "C" fn(P, u32, u32);
pub type OnSignal = extern "C" fn(P, *const CallData);
pub type OnLevel = extern "C" fn(P, *const f32, *const f32, *const f32);
pub type OnLog = extern "C" fn(i32, S, P, P);
pub type OnDevice = extern "C" fn(P, S, S) -> bool;

static LIB: OnceLock<Library> = OnceLock::new();

/// `dir`: an OBS as its Windows build comes (`bin/64bit`, `data`, `obs-plugins`). Elsewhere it is the system's.
pub fn load(dir: &Path) -> Result<(), String> {
    if LIB.get().is_none() {
        // Its plugins and its helpers, which are next to our program, find the libraries they share.
        #[cfg(windows)]
        {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let all = [dir.join("bin/64bit")].into_iter().chain(std::env::split_paths(&path));
            if let Ok(all) = std::env::join_paths(all) {
                unsafe { std::env::set_var("PATH", all) };
            }
        }
        let name = if cfg!(windows) { dir.join("bin/64bit/obs.dll") } else { "libobs.so.0".into() };
        let lib = unsafe { Library::new(&name) }.or_else(|e| unsafe { Library::new(if cfg!(windows) { "obs.dll" } else { "libobs.so" }) }.map_err(|_| e));
        let _ = LIB.set(lib.map_err(|e| e.to_string())?);
    }
    Ok(())
}

/// Whether this computer has one to load.
pub fn is_there(dir: &Path) -> bool {
    if cfg!(windows) { dir.join("bin/64bit/obs.dll").exists() } else { load(dir).is_ok() }
}

macro_rules! engine {
    ($($(#[$m:meta])* fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {$(
        $(#[$m])*
        pub unsafe fn $name($($a: $t),*) $(-> $r)? {
            static F: OnceLock<unsafe extern "C" fn($($t),*) $(-> $r)?> = OnceLock::new();
            let find = || unsafe { *LIB.get().expect("loaded").get(concat!(stringify!($name), "\0").as_bytes()).expect(stringify!($name)) };
            unsafe { F.get_or_init(find)($($a),*) }
        }
    )*};
}
engine! {
    fn base_set_log_handler(f: OnLog, param: P);
    fn dstr_vprintf(to: *mut DStr, format: S, args: P);
    fn bfree(p: P);
    fn obs_startup(locale: S, dir: S, store: P) -> bool;
    fn obs_shutdown();
    fn obs_add_data_path(p: S);
    fn obs_reset_video(v: *mut VideoInfo) -> i32;
    fn obs_reset_audio(a: *const AudioInfo) -> bool;
    fn obs_get_video() -> P;
    fn obs_get_audio() -> P;
    fn obs_open_module(m: *mut P, path: S, data: S) -> i32;
    fn obs_init_module(m: P) -> bool;
    fn obs_post_load_modules();
    #[cfg(target_os = "linux")]
    fn obs_set_nix_platform(p: i32);
    #[cfg(target_os = "linux")]
    fn obs_set_nix_platform_display(d: P);

    fn obs_data_create_from_json(j: S) -> P;
    fn obs_data_get_json(d: P) -> S;
    fn obs_data_release(d: P);
    fn obs_data_get_string(d: P, k: S) -> S;
    fn obs_data_get_int(d: P, k: S) -> i64;
    fn obs_data_get_double(d: P, k: S) -> f64;
    fn obs_data_get_bool(d: P, k: S) -> bool;
    fn obs_data_get_obj(d: P, k: S) -> P;

    fn obs_enum_input_types(i: usize, id: *mut S) -> bool;
    fn obs_enum_encoder_types(i: usize, id: *mut S) -> bool;
    fn obs_source_create(id: S, name: S, settings: P, hotkeys: P) -> P;
    fn obs_source_create_private(id: S, name: S, settings: P) -> P;
    fn obs_source_get_ref(s: P) -> P;
    fn obs_source_release(s: P);
    fn obs_source_remove(s: P);
    fn obs_source_update(s: P, d: P);
    fn obs_source_reset_settings(s: P, d: P);
    fn obs_source_get_settings(s: P) -> P;
    fn obs_source_get_width(s: P) -> u32;
    fn obs_source_get_height(s: P) -> u32;
    fn obs_source_set_volume(s: P, v: f32);
    fn obs_source_set_muted(s: P, on: bool);
    fn obs_source_set_flags(s: P, f: u32);
    fn obs_source_set_audio_mixers(s: P, m: u32);
    fn obs_source_set_sync_offset(s: P, ns: i64);
    fn obs_source_set_monitoring_type(s: P, t: i32);
    fn obs_source_set_enabled(s: P, on: bool);
    fn obs_source_filter_add(s: P, f: P);
    fn obs_source_filter_remove(s: P, f: P);
    fn obs_source_filter_set_index(s: P, f: P, i: usize);
    fn obs_source_inc_showing(s: P);
    fn obs_source_dec_showing(s: P);
    fn obs_source_video_render(s: P);
    fn obs_set_output_source(ch: u32, s: P);
    fn obs_get_output_source(ch: u32) -> P;
    fn obs_get_source_by_name(name: S) -> P;
    fn obs_source_get_name(s: P) -> S;

    fn obs_scene_create(name: S) -> P;
    fn obs_scene_release(scene: P);
    fn obs_scene_get_source(scene: P) -> P;
    fn obs_scene_add(scene: P, source: P) -> P;
    fn obs_sceneitem_remove(i: P);
    fn obs_sceneitem_defer_update_begin(i: P);
    fn obs_sceneitem_defer_update_end(i: P);
    fn obs_sceneitem_set_visible(i: P, on: bool) -> bool;
    fn obs_sceneitem_set_pos(i: P, p: *const Vec2);
    fn obs_sceneitem_set_rot(i: P, r: f32);
    fn obs_sceneitem_set_scale(i: P, p: *const Vec2);
    fn obs_sceneitem_set_bounds_type(i: P, t: i32);
    fn obs_sceneitem_set_bounds(i: P, p: *const Vec2);
    fn obs_sceneitem_set_crop(i: P, c: *const ItemCrop);
    fn obs_sceneitem_set_order_position(i: P, at: i32);

    fn obs_transition_set(t: P, s: P);
    fn obs_transition_get_active_source(t: P) -> P;
    fn obs_transition_start(t: P, mode: i32, ms: u32, to: P) -> bool;

    fn obs_volmeter_create(t: i32) -> P;
    fn obs_volmeter_destroy(m: P);
    fn obs_volmeter_attach_source(m: P, s: P) -> bool;
    fn obs_volmeter_add_callback(m: P, f: OnLevel, p: P);
    fn obs_volmeter_remove_callback(m: P, f: OnLevel, p: P);
    fn obs_set_audio_monitoring_device(name: S, id: S) -> bool;
    fn obs_enum_audio_monitoring_devices(f: OnDevice, p: P);

    fn obs_get_source_properties(id: S) -> P;
    fn obs_source_properties(s: P) -> P;
    fn obs_source_get_display_name(id: S) -> S;
    fn obs_get_encoder_properties(id: S) -> P;
    fn obs_get_output_properties(id: S) -> P;
    fn obs_encoder_defaults(id: S) -> P;
    fn obs_data_apply(to: P, from: P);
    fn obs_properties_apply_settings(p: P, d: P);
    fn obs_properties_destroy(p: P);
    fn obs_properties_first(p: P) -> P;
    fn obs_properties_get(p: P, name: S) -> P;
    fn obs_property_next(p: *mut P) -> bool;
    fn obs_property_name(p: P) -> S;
    fn obs_property_description(p: P) -> S;
    fn obs_property_long_description(p: P) -> S;
    fn obs_property_get_type(p: P) -> u32;
    fn obs_property_enabled(p: P) -> bool;
    fn obs_property_visible(p: P) -> bool;
    fn obs_property_int_min(p: P) -> i32;
    fn obs_property_int_max(p: P) -> i32;
    fn obs_property_int_step(p: P) -> i32;
    fn obs_property_int_type(p: P) -> u32;
    fn obs_property_float_min(p: P) -> f64;
    fn obs_property_float_max(p: P) -> f64;
    fn obs_property_float_step(p: P) -> f64;
    fn obs_property_float_type(p: P) -> u32;
    fn obs_property_text_type(p: P) -> u32;
    fn obs_property_path_type(p: P) -> u32;
    fn obs_property_path_filter(p: P) -> S;
    fn obs_property_editable_list_filter(p: P) -> S;
    fn obs_property_list_format(p: P) -> u32;
    fn obs_property_list_item_count(p: P) -> usize;
    fn obs_property_list_item_name(p: P, i: usize) -> S;
    fn obs_property_list_item_string(p: P, i: usize) -> S;
    fn obs_property_list_item_int(p: P, i: usize) -> i64;
    fn obs_property_list_item_float(p: P, i: usize) -> f64;
    fn obs_property_group_content(p: P) -> P;
    fn obs_property_button_clicked(p: P, of: P) -> bool;

    fn obs_video_encoder_create(id: S, name: S, settings: P, hotkeys: P) -> P;
    fn obs_audio_encoder_create(id: S, name: S, settings: P, track: usize, hotkeys: P) -> P;
    fn obs_encoder_set_scaled_size(e: P, w: u32, h: u32);
    fn obs_encoder_set_video(e: P, v: P);
    fn obs_encoder_set_audio(e: P, a: P);
    fn obs_encoder_release(e: P);
    fn obs_service_create(id: S, name: S, settings: P, hotkeys: P) -> P;
    fn obs_service_release(s: P);
    fn obs_output_create(id: S, name: S, settings: P, hotkeys: P) -> P;
    fn obs_output_release(o: P);
    fn obs_output_set_service(o: P, s: P);
    fn obs_output_set_media(o: P, v: P, a: P);
    fn obs_output_set_mixers(o: P, m: usize);
    fn obs_output_set_video_encoder(o: P, e: P);
    fn obs_output_set_audio_encoder(o: P, e: P, i: usize);
    fn obs_output_set_delay(o: P, seconds: u32, flags: u32);
    fn obs_output_set_reconnect_settings(o: P, retries: i32, seconds: i32);
    fn obs_output_start(o: P) -> bool;
    fn obs_output_stop(o: P);
    fn obs_output_force_stop(o: P);
    fn obs_output_active(o: P) -> bool;
    fn obs_output_get_last_error(o: P) -> S;
    fn obs_output_get_total_bytes(o: P) -> u64;
    fn obs_output_get_frames_dropped(o: P) -> i32;
    fn obs_output_get_total_frames(o: P) -> i32;
    fn obs_output_get_signal_handler(o: P) -> P;
    fn obs_output_get_proc_handler(o: P) -> P;
    fn signal_handler_connect(h: P, signal: S, f: OnSignal, p: P);
    fn signal_handler_disconnect(h: P, signal: S, f: OnSignal, p: P);
    fn proc_handler_call(h: P, name: S, d: *mut CallData) -> bool;
    fn calldata_get_data(d: *const CallData, name: S, out: P, size: usize) -> bool;
    fn calldata_get_string(d: *const CallData, name: S, out: *mut S) -> bool;
    fn media_remux_job_create(job: *mut P, from: S, to: S) -> bool;
    fn media_remux_job_process(job: P, f: Option<extern "C" fn(P, f32) -> bool>, p: P) -> bool;
    fn media_remux_job_destroy(job: P);
    fn os_generate_formatted_filename(ending: S, spaces: bool, format: S) -> *mut c_char;

    fn obs_get_active_fps() -> f64;
    fn obs_get_average_frame_time_ns() -> u64;
    fn obs_get_total_frames() -> u32;
    fn obs_get_lagged_frames() -> u32;
    fn video_output_get_skipped_frames(v: P) -> u32;
    fn video_output_get_total_frames(v: P) -> u32;
    fn os_cpu_usage_info_start() -> P;
    fn os_cpu_usage_info_query(i: P) -> f64;
    fn os_cpu_usage_info_destroy(i: P);
    fn obs_enum_scenes(each: unsafe extern "C" fn(P, P) -> bool, param: P);
    fn obs_get_module(name: S) -> P;
    fn obs_get_module_lib(module: P) -> P;
    fn os_dlsym(library: P, name: S) -> P;
    fn os_get_proc_resident_size() -> u64;
    fn os_get_free_disk_space(dir: S) -> u64;

    fn obs_enter_graphics();
    fn obs_leave_graphics();
    fn obs_display_create(d: *const InitData, bg: u32) -> P;
    fn obs_display_destroy(d: P);
    fn obs_display_resize(d: P, w: u32, h: u32);
    fn obs_display_set_enabled(d: P, on: bool);
    fn obs_display_add_draw_callback(d: P, f: OnDraw, p: P);
    fn obs_display_remove_draw_callback(d: P, f: OnDraw, p: P);
    fn obs_render_main_texture();
    fn obs_get_base_effect(e: i32) -> P;
    fn gs_effect_get_param_by_name(e: P, name: S) -> P;
    fn gs_effect_set_color(p: P, argb: u32);
    fn gs_effect_loop(e: P, technique: S) -> bool;
    fn gs_draw_sprite(t: P, flip: u32, w: u32, h: u32);
    fn gs_matrix_push();
    fn gs_matrix_pop();
    fn gs_matrix_identity();
    fn gs_matrix_translate3f(x: f32, y: f32, z: f32);
    fn gs_blend_state_push();
    fn gs_blend_state_pop();
    fn gs_blend_function(from: i32, to: i32);
    fn gs_viewport_push();
    fn gs_viewport_pop();
    fn gs_projection_push();
    fn gs_projection_pop();
    fn gs_ortho(l: f32, r: f32, t: f32, b: f32, n: f32, f: f32);
    fn gs_set_viewport(x: i32, y: i32, w: i32, h: i32);
    fn gs_texrender_create(format: i32, zs: i32) -> P;
    fn gs_texrender_destroy(t: P);
    fn gs_texrender_begin(t: P, w: u32, h: u32) -> bool;
    fn gs_texrender_end(t: P);
    fn gs_texrender_get_texture(t: P) -> P;
    fn gs_stagesurface_create(w: u32, h: u32, format: i32) -> P;
    fn gs_stagesurface_destroy(s: P);
    fn gs_stage_texture(to: P, from: P);
    fn gs_stagesurface_map(s: P, data: *mut *mut u8, line: *mut u32) -> bool;
    fn gs_stagesurface_unmap(s: P);
}

pub fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).expect("no zeros left")
}
/// "" for none.
pub fn text(s: S) -> String {
    if s.is_null() { String::new() } else { unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned() }
}

/// Something of libobs's that is given back when dropped.
pub struct Owned(P, unsafe fn(P));
impl Owned {
    pub fn new(p: P, free: unsafe fn(P)) -> Option<Owned> {
        (!p.is_null()).then_some(Owned(p, free))
    }
    pub fn get(&self) -> P {
        self.0
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { self.1(self.0) }
    }
}

/// Settings, as libobs keeps them.
pub fn data(json: &serde_json::Value) -> Owned {
    Owned::new(unsafe { obs_data_create_from_json(c(&json.to_string()).as_ptr()) }, obs_data_release).expect("it is JSON")
}
pub fn read_data(d: P) -> serde_json::Map<String, serde_json::Value> {
    serde_json::from_str(&text(unsafe { obs_data_get_json(d) })).unwrap_or_default()
}
