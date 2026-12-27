//! Finding the OBS installed on this computer and why we are (not) connected to it.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// obs-websocket's own settings. The password is only there when OBS requires one; it is never saved or logged.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WebsocketConfig {
    /// None when its config file doesn't exist yet or can't be read.
    pub enabled: Option<bool>,
    pub port: Option<u16>,
    pub password: Option<String>,
}

impl std::fmt::Debug for WebsocketConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "WebsocketConfig {{ enabled: {:?}, port: {:?}, password: {} }}", self.enabled, self.port, if self.password.is_some() { "set" } else { "none" })
    }
}

impl WebsocketConfig {
    /// `plugin_config/obs-websocket/config.json`.
    pub fn parse(raw: &str) -> WebsocketConfig {
        let Ok(j) = serde_json::from_str::<Value>(raw) else { return WebsocketConfig::default() };
        WebsocketConfig {
            enabled: j["server_enabled"].as_bool(),
            port: j["server_port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0),
            password: j["server_password"].as_str().filter(|p| j["auth_required"] == true && !p.is_empty()).map(str::to_owned),
        }
    }
}

pub fn websocket_config_path(config_dir: &Path) -> PathBuf {
    config_dir.join("plugin_config/obs-websocket/config.json")
}

/// Where OBS keeps its settings. On Linux: the native install first, then the Flatpak and the Snap.
pub fn obs_config_dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
        return var("APPDATA").unwrap_or_default().join("obs-studio");
    }
    let home = var("HOME").unwrap_or_default();
    let native = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("obs-studio");
    let dirs = [native, home.join(".var/app/com.obsproject.Studio/config/obs-studio"), home.join("snap/obs-studio/current/.config/obs-studio")];
    dirs.iter().find(|d| d.exists()).unwrap_or(&dirs[0]).clone()
}

/// A console program that never flashes a window on Windows.
pub(crate) fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// None when we couldn't tell. Blocks for a moment: call it off the UI thread.
pub fn is_obs_running() -> Option<bool> {
    if cfg!(windows) {
        let out = command("tasklist").args(["/FI", "IMAGENAME eq obs64.exe", "/NH"]).output().ok()?;
        return Some(String::from_utf8_lossy(&out.stdout).to_lowercase().contains("obs64.exe"));
    }
    Some(command("pgrep").args(["-x", "obs"]).output().ok()?.status.success())
}

#[derive(Clone, Debug)]
pub struct ObsDetect {
    /// OBS has a config folder here (it has run at least once).
    pub installed: bool,
    pub running: Option<bool>,
    pub websocket: WebsocketConfig,
}

pub fn detect_obs() -> ObsDetect {
    let dir = obs_config_dir();
    let websocket = std::fs::read_to_string(websocket_config_path(&dir)).map(|raw| WebsocketConfig::parse(&raw)).unwrap_or_default();
    ObsDetect { installed: dir.exists(), running: is_obs_running(), websocket }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    Connected,
    Connecting,
    Disconnected,
    Error,
}

/// Why we are (not) connected, as one concrete next step for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObsHint {
    Connected,
    Checking,
    NotRunning,
    ServerDisabled,
    AuthFailed,
    Unreachable,
}

pub fn obs_hint(state: LinkState, running: Option<bool>, server_enabled: Option<bool>, error: Option<&str>) -> ObsHint {
    match (state, running, server_enabled) {
        (LinkState::Connected, ..) => ObsHint::Connected,
        _ if error.is_some_and(|e| e.to_lowercase().contains("authentication")) => ObsHint::AuthFailed,
        (_, Some(false), _) => ObsHint::NotRunning,
        (.., Some(false)) => ObsHint::ServerDisabled,
        (LinkState::Connecting, ..) if error.is_none() => ObsHint::Checking,
        _ => ObsHint::Unreachable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_websocket_config() {
        let on = WebsocketConfig::parse(r#"{"server_enabled":true,"server_port":4466,"auth_required":true,"server_password":"abc123"}"#);
        assert_eq!((on.enabled, on.port, on.password.as_deref()), (Some(true), Some(4466), Some("abc123")));
        assert!(!format!("{on:?}").contains("abc123"));
        // No password unless authentication is required.
        assert_eq!(WebsocketConfig::parse(r#"{"server_enabled":true,"auth_required":false,"server_password":"leftover"}"#).password, None);
        assert_eq!(WebsocketConfig::parse(r#"{"server_enabled":false}"#).enabled, Some(false));
        assert_eq!(WebsocketConfig::parse("not json"), WebsocketConfig::default());
        assert_eq!(WebsocketConfig::parse(r#"{"server_port":99999}"#).port, None);
    }

    #[test]
    fn hint_picks_the_most_actionable_next_step() {
        let refused = Some("connect ECONNREFUSED");
        assert_eq!(obs_hint(LinkState::Connected, None, None, None), ObsHint::Connected);
        assert_eq!(obs_hint(LinkState::Error, Some(false), Some(true), refused), ObsHint::NotRunning);
        assert_eq!(obs_hint(LinkState::Error, Some(true), Some(false), refused), ObsHint::ServerDisabled);
        assert_eq!(obs_hint(LinkState::Error, Some(true), Some(true), Some("Authentication failed.")), ObsHint::AuthFailed);
        assert_eq!(obs_hint(LinkState::Error, Some(true), None, refused), ObsHint::Unreachable);
        assert_eq!(obs_hint(LinkState::Connecting, None, None, None), ObsHint::Checking);
    }
}
