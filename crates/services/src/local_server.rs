//! The app's own little server, only on this PC (127.0.0.1): the clip toast that OBS shows as a browser source, and
//! where Counter-Strike 2 posts its state.
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use studio_core::locale::Locale;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc::UnboundedSender};
use tokio_stream::{StreamExt, wrappers::BroadcastStream};

pub const PORT: u16 = 45455;
const GSI_MAX_BYTES: usize = 256 * 1024;

/// Where the old local chat dock lived (OBS docks pasted before /app/docks): where to get the new one.
fn dock_moved(locale: Locale) -> &'static str {
    match locale {
        Locale::En => "This chat dock has moved. Create a new one at trigglow.com/app/docks and add it to OBS from there.",
        Locale::Es => "Este panel de chat se ha movido. Crea uno nuevo en trigglow.com/app/docks y añádelo a OBS desde ahí.",
        Locale::PtBr => "Este dock de chat mudou. Crie um novo em trigglow.com/app/docks e adicione ao OBS por lá.",
        Locale::Fr => "Ce dock de chat a déménagé. Crée-en un nouveau sur trigglow.com/app/docks et ajoute-le à OBS depuis là.",
        Locale::It => "Questo dock della chat si è spostato. Creane uno nuovo su trigglow.com/app/docks e aggiungilo a OBS da lì.",
        Locale::De => "Dieses Chat-Dock ist umgezogen. Erstelle ein neues unter trigglow.com/app/docks und füge es dort zu OBS hinzu.",
        Locale::Ru => "Этот чат-док переехал. Создайте новый на trigglow.com/app/docks и добавьте его в OBS оттуда.",
        Locale::Ko => "이 채팅 독은 이동했어요. trigglow.com/app/docks에서 새로 만들고 거기서 OBS에 추가해 주세요.",
        Locale::Ja => "このチャットドックは移動しました。trigglow.com/app/docks で新しく作成し、そこから OBS に追加してください。",
        Locale::Hi => "यह चैट डॉक अब यहाँ से हट गया है। trigglow.com/app/docks पर नया बनाएँ और वहीं से उसे OBS में जोड़ें।",
        Locale::Ca => "Aquest dock de xat s’ha mogut. Crea’n un de nou a trigglow.com/app/docks i afegeix-lo a l’OBS des d’allà.",
        Locale::CaValencia => "Este dock de xat s’ha mogut. Crea’n un de nou a trigglow.com/app/docks i afig-lo a l’OBS des d’allà.",
        Locale::Eu => "Txat dock hau lekuz aldatu da. Sortu berri bat trigglow.com/app/docks helbidean eta gehitu OBS-ra handik.",
        Locale::Gl => "Este dock de chat moveuse. Crea un novo en trigglow.com/app/docks e engádeo a OBS desde alí.",
        Locale::Uk => "Цей чат-док переїхав. Створіть новий на trigglow.com/app/docks і додайте його в OBS звідти.",
        Locale::Zh => "此聊天停靠窗口已迁移。请在 trigglow.com/app/docks 创建新的停靠窗口，并从那里添加到 OBS。",
    }
}

fn is_token(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The token kept in `file` (only its owner can read it), so the address pasted into OBS keeps working. A new one when
/// it is missing or broken.
pub fn load_or_create_token(file: &Path) -> String {
    if let Some(token) = std::fs::read_to_string(file).ok().map(|t| t.trim().to_owned()).filter(|t| is_token(t)) {
        return token;
    }
    let token = studio_core::random_hex(32);
    let save = || -> io::Result<()> {
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        io::Write::write_all(&mut options.open(file)?, token.as_bytes())
    };
    if let Err(e) = save() {
        eprintln!("[local-server] the token could not be saved, it lasts until the app closes: {e}");
    }
    token
}

/// Comparing the hashes takes the same time however much of the token is right.
fn same(a: &str, b: &str) -> bool {
    Sha256::digest(a) == Sha256::digest(b)
}

pub struct Options {
    /// Where clip-toast.html and what it needs live.
    pub assets: PathBuf,
    pub token: String,
    /// First port to try; 0 = any.
    pub port: u16,
    pub locale: Locale,
    pub cs2_token: String,
    /// What CS2 posts, already checked.
    pub cs2: UnboundedSender<Value>,
}

struct Shared {
    assets: PathBuf,
    token: String,
    port: u16,
    locale: Mutex<Locale>,
    news: broadcast::Sender<String>,
    cs2_token: String,
    cs2: UnboundedSender<Value>,
}

#[derive(Clone)]
pub struct LocalServer(Arc<Shared>);

/// A few ports from `first` up, then any free one (Windows can keep some for itself).
async fn listen(first: u16) -> io::Result<TcpListener> {
    if first != 0 {
        for port in first..first.saturating_add(20) {
            match TcpListener::bind(("127.0.0.1", port)).await {
                Err(e) if e.kind() == io::ErrorKind::AddrInUse => {}
                Err(_) => break,
                ok => return ok,
            }
        }
    }
    TcpListener::bind("127.0.0.1:0").await
}

impl LocalServer {
    pub async fn start(o: Options) -> io::Result<LocalServer> {
        let listener = listen(o.port).await?;
        let port = listener.local_addr()?.port();
        let news = broadcast::Sender::new(32);
        let shared = Arc::new(Shared { assets: o.assets, token: o.token, port, locale: o.locale.into(), news, cs2_token: o.cs2_token, cs2: o.cs2 });
        let app = Router::new()
            .route("/api/stream", get(stream))
            .route("/api/locale", get(locale))
            .route("/cs2-gsi", post(cs2_gsi).layer(DefaultBodyLimit::max(GSI_MAX_BYTES)))
            .route("/", get(moved))
            .route("/chat", get(moved))
            .route("/dock", get(moved))
            .fallback(get(asset))
            .layer(middleware::from_fn_with_state(shared.clone(), only_us))
            .with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Ok(LocalServer(shared))
    }

    pub fn port(&self) -> u16 {
        self.0.port
    }

    /// The clip toast's address, for a browser source in OBS.
    pub fn clip_toast_url(&self) -> String {
        format!("http://127.0.0.1:{}/clip-toast.html?token={}", self.0.port, self.0.token)
    }

    /// Open toasts change language right away.
    pub fn set_locale(&self, locale: Locale) {
        *self.0.locale.lock().unwrap() = locale;
        let _ = self.0.news.send(json!({ "type": "locale", "locale": locale.tag() }).to_string());
    }

    /// Saving → uploading → done / failed.
    pub fn show_clip(&self, phase: &str, title: Option<&str>) {
        let mut clip = json!({ "type": "clip", "phase": phase });
        if let Some(title) = title {
            clip["title"] = title.into();
        }
        let _ = self.0.news.send(clip.to_string());
    }
}

fn deny(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

fn text(req: &Request, name: header::HeaderName) -> Option<String> {
    req.headers().get(name).map(|v| v.to_str().unwrap_or("?").to_lowercase())
}

/// Nobody but this PC's OBS and games. No CORS headers at all: only our own pages may read the answers.
async fn only_us(State(s): State<Arc<Shared>>, req: Request, next: Next) -> Response {
    let (host, origin) = (text(&req, header::HOST).unwrap_or_default(), text(&req, header::ORIGIN));
    let mut res = if host != format!("127.0.0.1:{}", s.port) && host != format!("localhost:{}", s.port) {
        // A hostile page whose name points at 127.0.0.1 still sends its own Host.
        deny(StatusCode::FORBIDDEN, "forbidden_host")
    } else if origin.is_some_and(|o| o != format!("http://{host}")) {
        deny(StatusCode::FORBIDDEN, "forbidden_origin")
    } else {
        next.run(req).await
    };
    // The address carries the token: it must not leak through Referer.
    res.headers_mut().insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    res.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    res
}

fn bearer(s: &Shared, headers: &HeaderMap) -> Option<bool> {
    let token = headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")?;
    Some(same(token.trim(), &s.token))
}

/// What the clip toast listens to. Its EventSource can't send headers, so here the token may come in the address.
async fn stream(State(s): State<Arc<Shared>>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    if !bearer(&s, &headers).unwrap_or_else(|| q.get("token").is_some_and(|t| same(t, &s.token))) {
        return deny(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let news = BroadcastStream::new(s.news.subscribe()).filter_map(Result::ok);
    let hello = tokio_stream::once(json!({ "type": "init" }).to_string());
    Sse::new(hello.chain(news).map(|data| Ok::<_, std::convert::Infallible>(Event::default().data(data)))).into_response()
}

async fn locale(State(s): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    if bearer(&s, &headers) != Some(true) {
        return deny(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let tag = s.locale.lock().unwrap().tag();
    ([(header::CACHE_CONTROL, "no-store")], Json(json!({ "locale": tag }))).into_response()
}

async fn moved(State(s): State<Arc<Shared>>) -> Html<String> {
    let text = dock_moved(*s.locale.lock().unwrap());
    let style = "margin:0;padding:16px;background:#161318;color:#efe9e1;font:14px/1.5 Figtree,system-ui,sans-serif";
    Html(format!(r#"<!doctype html><meta charset="utf-8"><body style="{style}">{text}</body>"#))
}

/// CS2 posts here what `cs2::gsi_cfg` asks for; its token comes in the body.
async fn cs2_gsi(State(s): State<Arc<Shared>>, body: axum::body::Bytes) -> Response {
    let Ok(body) = serde_json::from_slice::<Value>(&body) else { return deny(StatusCode::BAD_REQUEST, "bad_json") };
    if !body["auth"]["token"].as_str().is_some_and(|t| same(t, &s.cs2_token)) {
        return deny(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let _ = s.cs2.send(body);
    StatusCode::OK.into_response()
}

async fn asset(State(s): State<Arc<Shared>>, req: Request) -> Response {
    let path = Path::new(req.uri().path().trim_start_matches('/'));
    let kind = match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    // Only plain names: nothing leads out of the folder.
    if !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(s.assets.join(path)).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, kind)], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    const GOOD: &str = "Authorization: Bearer aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n";

    async fn server() -> (LocalServer, UnboundedReceiver<Value>) {
        let (cs2, posts) = unbounded_channel();
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let o = Options { assets, token: "a".repeat(64), port: 0, locale: Locale::PtBr, cs2_token: "gsi".into(), cs2 };
        (LocalServer::start(o).await.unwrap(), posts)
    }

    /// By hand, so that any header can be forged. Reads until the connection closes or `until` shows up.
    async fn ask(s: &LocalServer, first: &str, headers: &str, body: &str, until: &str) -> String {
        let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", s.port())).await.unwrap();
        let host = if headers.contains("Host:") { String::new() } else { format!("Host: 127.0.0.1:{}\r\n", s.port()) };
        let req = format!("{first} HTTP/1.1\r\n{host}{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        tcp.write_all(req.as_bytes()).await.unwrap();
        let mut got = Vec::new();
        while tcp.read_buf(&mut got).await.unwrap_or(0) > 0 {
            if !until.is_empty() && String::from_utf8_lossy(&got).contains(until) {
                break;
            }
        }
        String::from_utf8_lossy(&got).into_owned()
    }
    async fn status(s: &LocalServer, first: &str, headers: &str) -> u16 {
        ask(s, first, headers, "", "\r\n\r\n").await.split(' ').nth(1).unwrap().parse().unwrap()
    }

    #[tokio::test]
    async fn serves_the_clip_toast_and_nothing_outside_its_folder() {
        let (s, _posts) = server().await;
        assert_eq!(s.clip_toast_url(), format!("http://127.0.0.1:{}/clip-toast.html?token={}", s.port(), "a".repeat(64)));
        let page = ask(&s, "GET /clip-toast.html?token=x", "", "", "").await;
        assert!(page.contains("200 OK") && page.contains("content-type: text/html") && page.contains("referrer-policy: no-referrer"), "{page}");
        for path in ["/../package.json", "/../Cargo.toml", "/%2e%2e/src/main.js", "/fonts/../../package.json", "//etc/passwd", "/nope.html"] {
            assert_eq!(status(&s, &format!("GET {path}"), "").await, 404, "{path}");
        }
        let moved = ask(&s, "GET /", "", "", "").await;
        assert!(moved.contains("trigglow.com/app/docks") && moved.contains("Crie um novo"));
    }

    #[tokio::test]
    async fn needs_the_token() {
        let (s, _posts) = server().await;
        let (good, bad) = ("a".repeat(64), "b".repeat(64));
        assert_eq!(status(&s, "GET /api/locale", GOOD).await, 200);
        assert!(ask(&s, "GET /api/locale", GOOD, "", "").await.ends_with(r#"{"locale":"pt-BR"}"#));
        assert_eq!(status(&s, "GET /api/locale", "").await, 401);
        assert_eq!(status(&s, "GET /api/locale", &format!("Authorization: Bearer {bad}\r\n")).await, 401);
        assert_eq!(status(&s, &format!("GET /api/locale?token={good}"), "").await, 401); // only the stream takes it there
        assert_eq!(status(&s, &format!("GET /api/stream?token={good}"), "").await, 200);
        assert_eq!(status(&s, &format!("GET /api/stream?token={bad}"), "").await, 401);
        assert_eq!(status(&s, "GET /api/stream", "").await, 401);
        assert_eq!(status(&s, "GET /api/status", GOOD).await, 404);
    }

    #[tokio::test]
    async fn answers_only_this_pc_and_its_own_pages() {
        let (s, _posts) = server().await;
        let with = |more: String| format!("{GOOD}{more}\r\n");
        for (extra, want) in [
            (format!("Host: evil.example:{}", s.port()), 403),
            ("Host: 127.0.0.1:1".into(), 403),
            (format!("Host: localhost:{}", s.port()), 200),
            ("Origin: https://evil.example".into(), 403),
            ("Origin: null".into(), 403),
            (format!("Origin: http://127.0.0.1:{}", s.port()), 200),
        ] {
            assert_eq!(status(&s, "GET /api/locale", &with(extra.clone())).await, want, "{extra}");
        }
        let preflight = ask(&s, "OPTIONS /api/locale", "Access-Control-Request-Method: GET\r\n", "", "").await;
        assert!(!preflight.to_lowercase().contains("access-control-allow"));
    }

    #[tokio::test]
    async fn tells_open_toasts_the_clip_and_the_language() {
        let (s, _posts) = server().await;
        let watch = s.clone();
        let path = format!("GET /api/stream?token={}", "a".repeat(64));
        let toast = tokio::spawn(async move { ask(&watch, &path, "", "", "\"fr\"").await });
        while s.0.news.receiver_count() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        s.show_clip("done", Some("Nice"));
        s.set_locale(Locale::Fr);
        let got = toast.await.unwrap();
        for line in [r#"data: {"type":"init"}"#, r#""phase":"done""#, r#""title":"Nice""#, r#""locale":"fr""#] {
            assert!(got.contains(line), "{line} in {got}");
        }
    }

    #[tokio::test]
    async fn takes_only_cs2_posts_with_its_token() {
        let (s, mut posts) = server().await;
        let code = async |body: &str, headers: &str| ask(&s, "POST /cs2-gsi", headers, body, "").await.split(' ').nth(1).unwrap().to_owned();
        assert_eq!(code(r#"{"auth":{"token":"nope"}}"#, "").await, "401");
        assert_eq!(code("{not json", "").await, "400");
        assert_eq!(code(r#"{"auth":{"token":"gsi"}}"#, "Origin: https://evil.example\r\n").await, "403");
        assert_eq!(code(&" ".repeat(GSI_MAX_BYTES + 1), "").await, "413");
        assert!(posts.try_recv().is_err());
        assert_eq!(code(r#"{"auth":{"token":"gsi"},"map":{"name":"de_dust2"}}"#, "").await, "200");
        assert_eq!(posts.recv().await.unwrap()["map"]["name"], "de_dust2");
    }

    #[test]
    fn keeps_its_token() {
        let dir = std::env::temp_dir().join(format!("trigglow-token-{}", std::process::id()));
        let file = dir.join("tok");
        let first = load_or_create_token(&file);
        assert!(is_token(&first));
        assert_eq!(load_or_create_token(&file), first);
        std::fs::write(&file, "garbage").unwrap();
        assert_ne!(load_or_create_token(&file), "garbage");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
