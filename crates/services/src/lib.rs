pub mod api;
pub mod app;
pub mod autostart;
pub mod broadcast;
pub mod clips;
pub mod frames;
pub mod from_electron;
pub mod games;
pub mod highlights;
pub mod imports;
pub mod instance;
pub mod link;
pub mod local_server;
pub mod now_playing;
pub mod obs;
pub mod own;
pub mod secret;
pub mod signin;
pub mod updater;
mod ws;

/// Milliseconds since the app started: for "how long since", never a date.
pub(crate) fn now_ms() -> u64 {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed().as_millis() as u64
}
