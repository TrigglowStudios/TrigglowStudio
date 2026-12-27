//! Following the games on this PC.
use crate::now_ms;
use serde_json::Value;
use std::time::Duration;
use studio_core::lol::{LiveLine, Moment, Tracker};
use tokio::sync::{mpsc::UnboundedSender, watch};
use tokio::time::sleep;

#[derive(Clone, Debug, PartialEq)]
pub enum LolEvent {
    Moment(Moment),
    Live(LiveLine),
}

/// Follows League of Legends matches while `live`.
pub async fn follow_lol(mut live: watch::Receiver<bool>, out: UnboundedSender<LolEvent>) {
    // Riot signs this local API with its own certificate, for a name that isn't this address, so it can't be checked;
    // this client only ever talks to 127.0.0.1.
    let http = reqwest::Client::builder().danger_accept_invalid_certs(true).no_proxy().timeout(Duration::from_millis(1500));
    let http = http.build().expect("TLS");
    let snapshot = async || http.get("https://127.0.0.1:2999/liveclientdata/allgamedata").send().await?.error_for_status()?.json::<Value>().await;
    let mut tracker = Tracker::default();
    loop {
        if live.wait_for(|l| *l).await.is_err() {
            return;
        }
        let data = snapshot().await.ok();
        let (moments, line) = tracker.step(data.as_ref(), now_ms());
        for event in moments.into_iter().map(LolEvent::Moment).chain(line.map(LolEvent::Live)) {
            if out.send(event).is_err() {
                return;
            }
        }
        sleep(Duration::from_secs(if data.is_some() { 2 } else { 10 })).await;
    }
}

/// Where Steam is installed.
#[cfg(windows)]
pub fn steam_path() -> Option<std::path::PathBuf> {
    let path = windows_registry::CURRENT_USER.open(r"Software\Valve\Steam").ok()?.get_string("SteamPath").ok()?;
    Some(path.replace('/', "\\").into())
}

/// Where Steam is installed.
#[cfg(not(windows))]
pub fn steam_path() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    [".steam/steam", ".local/share/Steam"].iter().map(|p| home.join(p)).find(|p| p.is_dir())
}
