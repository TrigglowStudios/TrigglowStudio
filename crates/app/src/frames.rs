//! The app's own pages framed in the panel, served from `assets/`, and what they ask (`Studio::frame_ask`).
//!
//! The panel frames others too (videos, platforms), and any of them could call here. So each request carries a key that
//! is written in our pages, where the browser lets no other site read it.
use std::path::PathBuf;
use std::sync::Arc;
use studio_core::trust::origins_of;
use studio_services::app::Studio;
use wry::RequestAsyncResponder;
use wry::http::{Request, Response};

pub const SCHEME: &str = "trigglow-app";
/// Where the pages are for the panel. Windows has no schemes of one's own: there they are a site that doesn't exist.
pub const ORIGIN: &str = if cfg!(windows) { "https://trigglow-app.app" } else { "trigglow-app://app" };

pub struct Frames {
    pub studio: Studio,
    pub assets: PathBuf,
    /// The panel's origin: who may frame them.
    pub panel: String,
    pub key: String,
}

fn answer(status: u16, kind: &str, body: impl Into<Vec<u8>>) -> Response<Vec<u8>> {
    // An update may change any of them: never one kept from before.
    Response::builder().status(status).header("content-type", kind).header("cache-control", "no-store").body(body.into()).expect("response")
}

/// The files of `assets/`, by their name: nothing with a way up.
fn is_file_name(path: &str) -> bool {
    !path.is_empty() && path.split('/').all(|part| !part.starts_with('.') && !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
}

fn kind_of(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

impl Frames {
    pub fn serve(self: &Arc<Self>, req: Request<Vec<u8>>, responder: RequestAsyncResponder) {
        let this = self.clone();
        self.studio.runtime().spawn(async move { responder.respond(this.get(&req.uri().to_string()).await) });
    }

    async fn get(&self, uri: &str) -> Response<Vec<u8>> {
        let Ok(url) = url::Url::parse(uri) else { return answer(400, "text/plain", "") };
        if url.path() == "/ask" {
            return self.ask(&url).await;
        }
        let path = match url.path().trim_start_matches('/') {
            // Screens of the app: their frames are only the room for them.
            "settings.html" => "app-settings.html",
            "studio.html" => "app-studio.html",
            path => path,
        };
        let file = if is_file_name(path) { tokio::fs::read(self.assets.join(path)).await.ok() } else { None };
        match file {
            None => answer(404, "text/plain", ""),
            Some(html) if path.ends_with(".html") => answer(200, kind_of(path), self.with_bridge(&String::from_utf8_lossy(&html))),
            Some(file) => answer(200, kind_of(path), file),
        }
    }

    fn with_bridge(&self, html: &str) -> String {
        let bridge = format!(r#"<script src="bridge.js" data-key="{}" data-panel="{}"></script>"#, self.key, origins_of(&self.panel).join(" "));
        html.replacen("default-src 'none';", "default-src 'none'; connect-src 'self';", 1).replacen("<script", &format!("{bridge}\n  <script"), 1)
    }

    async fn ask(&self, url: &url::Url) -> Response<Vec<u8>> {
        let sent = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).unwrap_or_default();
        if sent("key") != self.key {
            return answer(403, "text/plain", "");
        }
        match self.studio.frame_ask(&sent("op"), serde_json::from_str(&sent("arg")).unwrap_or_default()).await {
            Ok(done) => answer(200, "application/json", done.to_string()),
            Err(why) => answer(400, "text/plain; charset=utf-8", why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_file_name;

    #[test]
    fn only_files_of_ours_are_served() {
        assert!(is_file_name("clip.html") && is_file_name("fonts/Figtree-Regular.ttf"));
        for bad in ["", "../config.json", "fonts/../../x", "/etc/passwd", "a//b", ".env", "a%2e", "c:\\x"] {
            assert!(!is_file_name(bad), "{bad}");
        }
    }
}
