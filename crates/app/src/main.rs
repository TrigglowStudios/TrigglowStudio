//! Trigglow Studio.
#![allow(clippy::too_many_arguments)] // the pieces of a screen take what they show
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod desk;
mod field;
mod frames;
mod hotkeys;
mod import_card;
mod native;
mod obs_card;
mod onboarding;
mod server_pick;
mod settings;
mod settings_studio;
mod shell;
mod signin;
mod system;
mod titlebar;
mod tray;
mod ui;
mod web;
mod widgets;

use gpui::*;
use std::path::PathBuf;
use studio_core::pack_open::pack_files;
use studio_core::trust::Trust;
use studio_services::app::{Options, Studio};
use studio_services::autostart::{autostarts, set_autostart};
use studio_services::from_electron;
use studio_services::instance::only_one;
use studio_services::updater::HowInstalled;

/// The production site, or the develop one with `--dev`; development builds can also name any other.
struct Site {
    web: String,
    api: String,
    trust: Trust,
    folder: &'static str,
    /// Where the Electron app kept its things.
    old: &'static str,
}

/// Said when opening it, or for good: with a file next to the program, or chosen in the settings.
fn on_dev() -> bool {
    let beside = || std::env::current_exe().is_ok_and(|exe| exe.with_file_name("dev").is_file());
    std::env::args().any(|a| a == "--dev") || beside() || server_pick::picked_dev()
}

fn site() -> Site {
    let dev = on_dev();
    let (web, api, folder, old) = if dev {
        ("https://dev.trigglow.com", "https://apidev.trigglow.com", "Trigglow Studio Dev", "@trigglow/desktop-dev")
    } else {
        ("https://trigglow.com", "https://api.trigglow.com", "Trigglow Studio", "@trigglow/desktop")
    };
    let named = |name: &str, default: &str| std::env::var(name).ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| default.to_owned());
    Site { web: named("TRIGGLOW_WEB_URL", web), api: named("TRIGGLOW_API_URL", api), trust: Trust { dev, localhost: cfg!(debug_assertions) }, folder, old }
}

fn config_dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) { var("APPDATA") } else { var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config"))) }.unwrap_or_default()
}

/// What comes with the app: next to the program when installed, in the repository while developing.
fn bundled(path: &str) -> PathBuf {
    let installed = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(path))).filter(|p| p.exists());
    installed.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path))
}

fn main() {
    if desk::discord::stood_in() {
        return;
    }
    let site = site();
    if !site.trust.trusts(&site.web) || !site.trust.trusts(&site.api) {
        eprintln!("[studio] not one of ours: {} {}", site.web, site.api);
        std::process::exit(1);
    }
    // The page is a window inside ours, which only X11 allows (XWayland on a Wayland desktop).
    #[cfg(target_os = "linux")]
    unsafe {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("GDK_BACKEND", "x11");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio");
    let _inside = runtime.enter(); // so the window can start work there
    let data_dir = config_dir().join(site.folder);
    let packs = pack_files(std::env::args().skip(1), |p| p.exists());
    let named: Vec<String> = packs.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let Some(launches) = runtime.block_on(only_one(&data_dir, &named)) else { return };
    if cfg!(target_os = "linux") && autostarts() {
        set_autostart(true); // an update gives the AppImage another name
    }
    let host = site.api.rsplit("//").next().unwrap_or_default();
    from_electron::take_over(&config_dir().join(site.old), &data_dir, host);
    let ffmpeg = bundled(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    let options = Options {
        data_dir: data_dir.clone(),
        assets: bundled("assets"),
        ffmpeg: if ffmpeg.exists() { ffmpeg } else { "ffmpeg".into() },
        api: site.api.clone(),
        web: site.web.clone(),
        trust: site.trust,
        os_locale: sys_locale::get_locale(),
        installed: HowInstalled::find(),
        engine: studio_engine::is_there(&desk::engine_dir()),
    };
    let (studio, events) = runtime.block_on(Studio::start(options));
    studio.open_packs(packs);
    let frames = frames::Frames { studio: studio.clone(), assets: bundled("assets"), panel: site.web.clone(), key: studio_core::random_hex(32) };
    let place = web::Place {
        web: site.web,
        api: site.api,
        trust: site.trust,
        profile: web::Profile::new(data_dir.join("web")),
        strangers: web::Profile::new(data_dir.join("web-docks")),
        frames: frames.into(),
    };

    gpui_platform::application().with_assets(ui::Assets).run(move |cx: &mut App| {
        cx.set_app_identity("com.trigglow.desktop", "Trigglow Studio");
        cx.text_system().add_fonts(ui::fonts()).expect("fonts");
        field::bind(cx);
        shell::bind(cx);
        shell::open(studio, events, launches, place, cx);
    });
}
