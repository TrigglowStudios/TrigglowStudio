//! "Fix it for me": OBS's own settings, changed only while OBS is closed (it reads them at startup and rewrites them on
//! exit).
use crate::ini::Ini;
use crate::obs_detect::{command, is_obs_running, websocket_config_path};
use base64::Engine as _;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

fn beside(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Replaces an OBS config file in one step: written next to it and renamed over it, so OBS (or a crash) never sees half
/// a file. The previous one is kept as `.trigglow-bak`. If the file is locked, it stays as it was.
pub fn write_atomic(file: &Path, data: &str) -> io::Result<()> {
    let tmp = beside(file, ".trigglow-tmp");
    let write = || {
        fs::write(&tmp, data)?;
        if file.exists() {
            let _ = fs::copy(file, beside(file, ".trigglow-bak")); // the backup is a convenience
        }
        fs::rename(&tmp, file)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn random_password() -> String {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// obs-websocket's config with its server on. Other settings stay; a missing file becomes a secure default
/// (authentication on, random password: we read it back ourselves, the user never sees it).
pub fn with_server_enabled(raw: Option<&str>, password: impl FnOnce() -> String) -> String {
    let mut cfg: Map<String, Value> = raw.and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
    cfg.insert("server_enabled".into(), true.into());
    if !cfg.get("server_port").is_some_and(Value::is_number) {
        cfg.insert("server_port".into(), 4455.into());
    }
    let auth = cfg.entry("auth_required").or_insert(true.into()) == &Value::Bool(true);
    if auth && !cfg.get("server_password").and_then(Value::as_str).is_some_and(|p| !p.is_empty()) {
        cfg.insert("server_password".into(), password().into());
    }
    cfg.entry("first_load").or_insert(false.into());
    serde_json::to_string_pretty(&cfg).unwrap_or_default()
}

pub fn enable_server(config_dir: &Path) -> io::Result<()> {
    let file = websocket_config_path(config_dir);
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    write_atomic(&file, &with_server_enabled(fs::read_to_string(&file).ok().as_deref(), random_password))
}

/// Replay buffer allowed per second of clip (~24 Mbps). OBS caps it by memory too, which would silently shorten clips.
const REPLAY_MB_PER_SECOND: u32 = 3;

/// The section of the output mode OBS is using.
fn output_section(ini: &Ini) -> &'static str {
    let advanced = ini.get("Output", "Mode").is_some_and(|m| m.eq_ignore_ascii_case("advanced"));
    if advanced { "AdvOut" } else { "SimpleOutput" }
}

fn set_replay_seconds(ini: &mut Ini, seconds: u32) {
    let section = output_section(ini);
    ini.set(section, "RecRBTime", &seconds.to_string());
    let need = seconds * REPLAY_MB_PER_SECOND;
    let cap = ini.get(section, "RecRBSize").map_or(Some(512.0), |v| v.parse::<f64>().ok());
    if cap.is_none_or(|c| c < f64::from(need)) {
        ini.set(section, "RecRBSize", &need.to_string());
    }
}

/// A profile's basic.ini with the Replay Buffer length set, raising OBS's memory cap when it wouldn't fit (never lowers it).
pub fn with_replay_seconds(raw: Option<&str>, seconds: u32) -> String {
    let mut ini = Ini::parse(raw);
    set_replay_seconds(&mut ini, seconds);
    ini.to_string()
}

/// The Replay Buffer length saved in a basic.ini, in seconds.
pub fn replay_seconds(raw: &str) -> Option<f64> {
    let ini = Ini::parse(Some(raw));
    ini.get(output_section(&ini), "RecRBTime")?.parse().ok().filter(|v: &f64| v.is_finite() && *v > 0.0)
}

/// A profile's basic.ini with the Replay Buffer on. `seconds`: the length the user chose in Trigglow; None keeps OBS's
/// own (30 s if it never had one).
pub fn with_replay_buffer(raw: Option<&str>, seconds: Option<u32>) -> String {
    let mut ini = Ini::parse(raw);
    let section = output_section(&ini);
    ini.set(section, "RecRB", "true");
    match seconds {
        Some(s) => set_replay_seconds(&mut ini, s),
        None if ini.get(section, "RecRBTime").is_none() => ini.set(section, "RecRBTime", "30"),
        None => {}
    }
    ini.to_string()
}

/// The basic.ini of the profile OBS is using. OBS 31+ keeps which one in user.ini, older versions in global.ini.
pub fn active_profile(config_dir: &Path) -> Option<PathBuf> {
    let saved = ["user.ini", "global.ini"].iter().find_map(|f| {
        let raw = fs::read_to_string(config_dir.join(f)).ok()?;
        Ini::parse(Some(&raw)).get("Basic", "ProfileDir").filter(|d| !d.is_empty()).map(str::to_owned)
    });
    let profiles = config_dir.join("basic/profiles");
    let dir = match saved {
        Some(d) => profiles.join(d),
        None => fs::read_dir(&profiles).ok()?.flatten().map(|e| e.path()).min()?,
    };
    dir.is_dir().then(|| dir.join("basic.ini"))
}

/// Rewrites the active profile; false when there is none or it can't be written (it is left as it was).
pub fn edit_active_profile(config_dir: &Path, change: impl FnOnce(Option<&str>) -> String) -> bool {
    active_profile(config_dir).is_some_and(|file| write_atomic(&file, &change(fs::read_to_string(&file).ok().as_deref())).is_ok())
}

/// OBS 31+ keeps window settings (docks) in user.ini; before that they lived in global.ini.
pub fn window_ini(config_dir: &Path) -> PathBuf {
    let (user, global) = (config_dir.join("user.ini"), config_dir.join("global.ini"));
    if !user.exists() && global.exists() { global } else { user }
}

const FLATPAK_OBS: &str = "com.obsproject.Studio";

/// How to start OBS on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObsLauncher {
    Program(PathBuf),
    Flatpak,
}

fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Linux: `obs` on the PATH, else the Flatpak, else the Snap. Windows: the running one (covers custom folders), else
/// the installer's registry entry, else the usual folders. Blocks: call it off the UI thread.
pub fn find_obs() -> Option<ObsLauncher> {
    if !cfg!(windows) {
        if output_of("which", &["obs"]).is_some_and(|p| !p.is_empty()) {
            return Some(ObsLauncher::Program("obs".into()));
        }
        if output_of("flatpak", &["info", FLATPAK_OBS]).is_some() {
            return Some(ObsLauncher::Flatpak);
        }
        return Some(PathBuf::from("/snap/bin/obs-studio")).filter(|p| p.exists()).map(ObsLauncher::Program);
    }
    let live = output_of("powershell", &["-NoProfile", "-Command", "(Get-Process obs64 -ErrorAction SilentlyContinue | Select-Object -First 1).Path"]);
    let installed = output_of("reg", &["query", r"HKLM\SOFTWARE\OBS Studio", "/ve"]).and_then(|r| r.split_once("REG_SZ").map(|(_, dir)| PathBuf::from(dir.trim())));
    let usual = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).map(|p| PathBuf::from(p).join("obs-studio"));
    let mut found = live.filter(|p| !p.is_empty()).map(PathBuf::from).into_iter().chain(installed.into_iter().chain(usual).map(|d| d.join("bin/64bit/obs64.exe")));
    found.find(|p| p.is_file()).map(ObsLauncher::Program)
}

pub fn launch_obs(obs: &ObsLauncher, args: &[&str]) -> io::Result<()> {
    let mut c = match obs {
        ObsLauncher::Flatpak => {
            let mut c = command("flatpak");
            c.args(["run", FLATPAK_OBS]);
            c
        }
        ObsLauncher::Program(exe) => {
            let mut c = std::process::Command::new(exe);
            if let Some(dir) = exe.parent().filter(|_| cfg!(windows)) {
                c.current_dir(dir); // OBS must start from its own folder
            }
            c
        }
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0); // it outlives us
    let null = std::process::Stdio::null;
    let mut child = c.args(args).stdin(null()).stdout(null()).stderr(null()).spawn()?;
    thread::spawn(move || child.wait());
    Ok(())
}

/// Asks OBS to quit like the user would (it may still ask if it is streaming) and waits for it to go. Blocks.
pub fn close_obs(timeout: Duration) -> bool {
    let (program, args): (_, &[&str]) = if cfg!(windows) { ("taskkill", &["/IM", "obs64.exe"]) } else { ("pkill", &["-TERM", "-x", "obs"]) };
    let _ = command(program).args(args).output();
    let start = Instant::now();
    while start.elapsed() < timeout {
        if is_obs_running() == Some(false) {
            thread::sleep(Duration::from_millis(800)); // let it finish writing its config
            return true;
        }
        thread::sleep(Duration::from_millis(500));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn server(raw: Option<&str>) -> Value {
        serde_json::from_str(&with_server_enabled(raw, || "generated".into())).unwrap()
    }

    #[test]
    fn turns_the_server_on_and_keeps_everything_else() {
        let raw = json!({ "server_enabled": false, "server_port": 4466, "auth_required": true, "server_password": "keep", "alerts_enabled": true }).to_string();
        assert_eq!(
            server(Some(&raw)),
            json!({ "server_enabled": true, "server_port": 4466, "auth_required": true, "server_password": "keep", "alerts_enabled": true, "first_load": false })
        );
        let secure = json!({ "server_enabled": true, "server_port": 4455, "auth_required": true, "server_password": "generated", "first_load": false });
        assert_eq!(server(None), secure);
        assert_eq!(server(Some("{oops")), secure);
        assert_eq!(server(Some(r#"{"auth_required":true}"#))["server_password"], "generated");
        assert_eq!(server(Some(r#"{"auth_required":false}"#)).get("server_password"), None);
        assert_eq!(random_password().len(), 16);
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("trigglow-{name}-{}", random_password()));
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn writes_through_a_temporary_file_and_keeps_a_backup() {
        let dir = Dir::new("atomic");
        let file = dir.0.join("user.ini");
        write_atomic(&file, "old").unwrap();
        assert!(!beside(&file, ".trigglow-bak").exists());
        write_atomic(&file, "new").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(fs::read_to_string(beside(&file, ".trigglow-bak")).unwrap(), "old");
        assert!(!beside(&file, ".trigglow-tmp").exists());
        // The rename is refused (here, a folder is in the way): nothing changes and nothing is left behind.
        let blocked = dir.0.join("blocked");
        fs::create_dir_all(blocked.join("x")).unwrap();
        assert!(write_atomic(&blocked, "new").is_err());
        assert!(blocked.join("x").exists() && !beside(&blocked, ".trigglow-tmp").exists());
    }

    #[test]
    fn turns_the_replay_buffer_on_in_the_mode_obs_uses() {
        assert_eq!(with_replay_buffer(None, None), "[SimpleOutput]\nRecRB=true\nRecRBTime=30\n");
        assert_eq!(
            with_replay_buffer(Some("[General]\nName=Untitled\n\n[Video]\nBaseCX=1920\n"), None),
            "[General]\nName=Untitled\n\n[Video]\nBaseCX=1920\n\n[SimpleOutput]\nRecRB=true\nRecRBTime=30\n"
        );
        assert_eq!(
            with_replay_buffer(Some("[SimpleOutput]\nRecRB=false\nRecRBTime=12\nFilePath=C:\\Videos\n\n[Video]\nFPS=60\n"), None),
            "[SimpleOutput]\nRecRB=true\nRecRBTime=12\nFilePath=C:\\Videos\n\n[Video]\nFPS=60\n"
        );
        assert_eq!(
            with_replay_buffer(Some("[Output]\nMode=Advanced\n\n[AdvOut]\nTrackIndex=1\n"), None),
            "[Output]\nMode=Advanced\n\n[AdvOut]\nTrackIndex=1\nRecRB=true\nRecRBTime=30\n"
        );
        assert_eq!(with_replay_buffer(Some("[Output]\r\nMode=Simple\r\n"), None), "[Output]\r\nMode=Simple\r\n\r\n[SimpleOutput]\r\nRecRB=true\r\nRecRBTime=30\r\n");
        assert_eq!(with_replay_buffer(Some("[SimpleOutput]\nRecRBTime=15\n"), Some(120)), "[SimpleOutput]\nRecRBTime=120\nRecRB=true\n");
    }

    #[test]
    fn sets_the_length_and_raises_the_memory_cap_but_never_lowers_it() {
        let out = with_replay_seconds(Some("[SimpleOutput]\nRecRBTime=20\nFilePath=C:\\V\n"), 90);
        assert_eq!(out, "[SimpleOutput]\nRecRBTime=90\nFilePath=C:\\V\n");
        assert_eq!(replay_seconds(&out), Some(90.0));
        // 300 s need ~900 MB; OBS's default cap is 512.
        assert!(with_replay_seconds(Some("[SimpleOutput]\nRecRBTime=20\n"), 300).contains("RecRBSize=900\n"));
        assert!(with_replay_seconds(Some("[SimpleOutput]\nRecRBSize=4096\n"), 300).contains("RecRBSize=4096\n"));
        assert_eq!(replay_seconds("[Output]\nMode=Advanced\n[AdvOut]\nRecRBTime=45\n[SimpleOutput]\nRecRBTime=10\n"), Some(45.0));
        assert_eq!(replay_seconds("[SimpleOutput]\nRecRBTime=10\n"), Some(10.0));
        assert_eq!(replay_seconds("[General]\nName=x\n"), None);
    }

    #[test]
    fn edits_the_profile_obs_is_using() {
        let dir = Dir::new("profile");
        for p in ["Untitled", "Juegos"] {
            fs::create_dir_all(dir.0.join("basic/profiles").join(p)).unwrap();
        }
        fs::write(dir.0.join("global.ini"), "[Basic]\nProfileDir=Untitled\n").unwrap();
        assert!(active_profile(&dir.0).unwrap().ends_with("Untitled/basic.ini"));
        fs::write(dir.0.join("user.ini"), "[Basic]\nProfile=Juegos\nProfileDir=Juegos\n").unwrap();
        assert!(edit_active_profile(&dir.0, |raw| with_replay_buffer(raw, None)));
        assert!(dir.0.join("basic/profiles/Juegos/basic.ini").exists());
        assert!(!dir.0.join("basic/profiles/Untitled/basic.ini").exists());
        assert!(!edit_active_profile(&dir.0.join("nope"), |_| String::new()));
        assert!(window_ini(&dir.0).ends_with("user.ini"));
    }
}
