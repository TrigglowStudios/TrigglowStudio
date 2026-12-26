//! What broadcasting needs from outside: the scenes on disk and, when going live, where to.
use crate::api::Api;
use crate::app::Studio;
use crate::secret;
use reqwest::Method;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs;
use std::io;
use std::path::PathBuf;
use studio_core::obs_fix::write_atomic;
use studio_core::studio::scenes::{Collection, clean_name, read_collection, unique_name};
use studio_core::studio::settings::{ACCOUNTS, Broadcast, MULTISTREAM, StreamKey, valid_server};
use studio_core::{random_hex, studio::scenes::Size, studio::scenes::rescale_collection};

/// A collection of scenes on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: String,
    pub name: String,
}

/// The first collection is `scenes.json`, the others `collections/<id>.json`; `collections.json` names them all and says
/// which is open. The files of the Electron app.
pub struct Files {
    dir: PathBuf,
    pub list: Vec<Saved>,
    pub open: String,
}

const FIRST: &str = "main";
pub const MAX_COLLECTIONS: usize = 50;

fn is_collection(id: &str) -> bool {
    id == FIRST || id.strip_prefix("col-").is_some_and(|h| h.len() == 12 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

impl Files {
    /// `first`: what the first collection is called.
    pub fn new(dir: PathBuf, first: &str) -> Files {
        let index: Value = fs::read_to_string(dir.join("collections.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let one = |c: &Value| {
            let id = c["id"].as_str().filter(|id| is_collection(id))?;
            Some(Saved { id: id.into(), name: clean_name(c["name"].as_str()?).unwrap_or_else(|| id.into()) })
        };
        let mut list: Vec<Saved> = index["list"].as_array().into_iter().flatten().filter_map(one).collect();
        if list.is_empty() {
            list.push(Saved { id: FIRST.into(), name: first.into() });
        }
        let open = index["current"].as_str().filter(|id| list.iter().any(|c| c.id == **id)).unwrap_or(&list[0].id).to_owned();
        Files { dir, list, open }
    }
    fn file(&self, id: &str) -> PathBuf {
        if id == FIRST { self.dir.join("scenes.json") } else { self.dir.join("collections").join(format!("{id}.json")) }
    }
    fn write_index(&self) -> io::Result<()> {
        let list: Vec<Value> = self.list.iter().map(|c| json!({ "id": c.id, "name": c.name })).collect();
        write_atomic(&self.dir.join("collections.json"), &json!({ "current": self.open, "list": list }).to_string())
    }

    /// The one that is open, fitted to that canvas. None: new, or it can't be read; then its file is kept aside.
    pub fn read(&self, canvas: Size) -> Option<Collection> {
        let file = self.file(&self.open);
        let raw = fs::read_to_string(&file).ok()?;
        let read = serde_json::from_str(&raw).ok().and_then(|v| read_collection(&v));
        if read.is_none() {
            let _ = fs::copy(&file, file.with_extension("broken.json"));
        }
        read.map(|c| rescale_collection(c, canvas))
    }
    pub fn save(&self, c: &Collection) -> io::Result<()> {
        let file = self.file(&self.open);
        fs::create_dir_all(file.parent().expect("it has one"))?;
        write_atomic(&file, &serde_json::to_string_pretty(c)?)
    }

    /// Opens another one; the one that was open has to be saved before.
    pub fn switch(&mut self, id: &str) -> io::Result<()> {
        if self.list.iter().any(|c| c.id == id) {
            self.open = id.to_owned();
        }
        self.write_index()
    }
    /// And opens it: empty, or with `copy` in it.
    pub fn add(&mut self, wanted: &str, copy: Option<&Collection>) -> io::Result<()> {
        if self.list.len() >= MAX_COLLECTIONS {
            return Ok(());
        }
        let Some(name) = clean_name(wanted) else { return Ok(()) };
        let name = unique_name(&name, self.list.iter().map(|c| c.name.as_str()));
        let id = format!("col-{}", random_hex(6));
        self.list.push(Saved { id: id.clone(), name });
        self.open = id;
        if let Some(c) = copy {
            self.save(c)?;
        }
        self.write_index()
    }
    pub fn rename(&mut self, id: &str, wanted: &str) -> io::Result<()> {
        let Some(name) = clean_name(wanted) else { return Ok(()) };
        let name = unique_name(&name, self.list.iter().filter(|c| c.id != id).map(|c| c.name.as_str()));
        if let Some(c) = self.list.iter_mut().find(|c| c.id == id) {
            c.name = name;
        }
        self.write_index()
    }
    /// Never the one that is open.
    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        if id == self.open || !self.list.iter().any(|c| c.id == id) {
            return Ok(());
        }
        self.list.retain(|c| c.id != id);
        self.write_index()?;
        if id != FIRST {
            let _ = fs::remove_file(self.file(id));
        }
        Ok(())
    }

    fn backup(&self) -> PathBuf {
        self.dir.join("scenes.backup.json")
    }
    /// Before an import takes its place.
    pub fn keep_backup(&self, c: &Collection) -> io::Result<()> {
        write_atomic(&self.backup(), &serde_json::to_string_pretty(c)?)
    }
    pub fn read_backup(&self, canvas: Size) -> Option<Collection> {
        let raw = serde_json::from_str(&fs::read_to_string(self.backup()).ok()?).ok()?;
        read_collection(&raw).map(|c| rescale_collection(c, canvas))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Credentials {
    server_url: String,
    stream_key: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Multistream {
    ingest_url: String,
    stream_key: Option<String>,
}

/// `Err`: the status, 0 when there was no answer.
async fn ask<T: DeserializeOwned>(api: &Api, method: Method, path: &str) -> Result<T, u16> {
    let res = api.request(method, path).send().await.map_err(|_| 0u16)?;
    let status = res.status();
    if status.is_success() { res.json().await.map_err(|_| status.as_u16()) } else { Err(status.as_u16()) }
}

/// The server and the key, asked for right before going live. The error is one of the texts `studio.err.*`.
pub async fn resolve(api: &Api, target: &str, keys: &[StreamKey]) -> Result<(String, String), &'static str> {
    let given = |c: Credentials, or| valid_server(&c.server_url).map(|s| (s.to_owned(), c.stream_key)).ok_or(or);
    if let Some(id) = target.strip_prefix("key:") {
        return keys.iter().find(|k| k.id == id).map(|k| (k.server.clone(), k.key.clone())).ok_or("key_missing");
    }
    if ACCOUNTS.contains(&target) {
        return match ask(api, Method::GET, &format!("/api/studio/accounts/{}/credentials", &target["account:".len()..])).await {
            Ok(c) => given(c, "account_unavailable"),
            Err(409) => Err("needs_scope"),
            Err(0) => Err("offline"),
            Err(_) => Err("account_unavailable"),
        };
    }
    if target == MULTISTREAM {
        let m: Multistream = match ask(api, Method::GET, "/api/multistream").await {
            Ok(m) => m,
            Err(0) => return Err("offline"),
            Err(_) => return Err("multistream_unavailable"),
        };
        let key = match m.stream_key {
            Some(key) => key,
            // The first time makes it.
            None => {
                let made: Value = ask(api, Method::POST, "/api/multistream/key").await.map_err(|_| "no_ingest")?;
                made["streamKey"].as_str().unwrap_or_default().to_owned()
            }
        };
        return valid_server(&m.ingest_url).filter(|_| !key.is_empty()).map(|s| (s.to_owned(), key)).ok_or("no_ingest");
    }
    // One of its channels: `is_target` has seen that it is an id.
    match ask(api, Method::GET, &format!("/api/multistream/destinations/{target}/credentials")).await {
        Ok(c) => given(c, "target_unavailable"),
        Err(0) => Err("offline"),
        Err(_) => Err("target_unavailable"),
    }
}

fn videos() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    Some(home.join("Videos")).filter(|v| v.is_dir()).unwrap_or(home)
}

impl Studio {
    pub fn broadcast(&self) -> Broadcast {
        let mut b = Broadcast::new(&videos().to_string_lossy());
        b.update(&self.saved("studio"));
        b
    }
    pub fn save_broadcast(&self, b: &Broadcast) {
        self.keep("studio", json!(b));
    }

    /// The docks: whether all of them are put away, and which ones are.
    pub fn docks_away(&self) -> (bool, Vec<String>) {
        let kept = self.saved("studioDocks");
        let closed = kept["closed"].as_array().map(|all| all.iter().filter_map(|k| Some(k.as_str()?.to_owned())).collect());
        (kept["hidden"] == true, closed.unwrap_or_default())
    }
    pub fn keep_docks_away(&self, hidden: bool, closed: &[String]) {
        self.keep("studioDocks", json!({ "hidden": hidden, "closed": closed }));
    }

    /// Those that can still be read on this PC.
    pub fn stream_keys(&self) -> Vec<StreamKey> {
        let one = |k: &Value| {
            let text = |name: &str| k[name].as_str().unwrap_or_default();
            let key = secret::open(&studio_core::config::Secret { stored: text("key").into(), encrypted: k["encrypted"] == true })?;
            StreamKey::new(text("id"), text("platform"), text("label"), text("server"), &key)
        };
        self.saved("studioKeys").as_array().into_iter().flatten().filter_map(one).collect()
    }

    /// Where the settings say the stream goes.
    pub async fn stream_target(&self) -> Result<(String, String), &'static str> {
        resolve(self.api(), &self.broadcast().target, &self.stream_keys()).await
    }

    /// Where the streamer's overlays are, up to what each one adds.
    pub fn overlay_base(&self) -> Option<String> {
        self.overlays().into_iter().find(|o| o.id == "alerts").map(|o| o.url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use axum::{Json, Router, http::StatusCode};
    use studio_core::studio::scenes::{DefaultNames, HERE, default_collection};
    use tokio::sync::watch;

    #[test]
    fn keeps_the_collections() {
        let dir = std::env::temp_dir().join(format!("trigglow-scenes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let canvas = Size::new(1920., 1080.);
        let names = DefaultNames { scene: "S", display: "D", game: "G", desktop: "A", mic: "M" };
        let c = default_collection(&names, &HERE, canvas);
        let mut f = Files::new(dir.clone(), "Mine");
        assert_eq!((f.list.len(), f.list[0].name.as_str(), f.read(canvas).is_none()), (1, "Mine", true));
        f.save(&c).unwrap();
        assert_eq!(f.read(canvas).unwrap().scenes[0].name, "S");

        f.add("Mine", Some(&c)).unwrap();
        assert_eq!((f.list[1].name.as_str(), f.open == f.list[1].id), ("Mine 2", true));
        assert!(f.read(Size::new(1280., 720.)).is_some_and(|c| c.canvas.width == 1280.));
        f.add("Empty", None).unwrap();
        assert!(f.read(canvas).is_none());
        let copy = f.list[1].id.clone();
        f.rename(&copy, "  Copy ").unwrap();
        f.remove(&f.open.clone()).unwrap(); // it is open
        assert_eq!(f.list.len(), 3);
        f.switch(&copy).unwrap();

        let mut again = Files::new(dir.clone(), "x");
        assert_eq!((again.open == copy, again.list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>()), (true, vec!["Mine", "Copy", "Empty"]));
        again.switch(FIRST).unwrap();
        again.remove(&copy).unwrap();
        assert!(!dir.join(format!("collections/{copy}.json")).exists());
        // What can't be read isn't lost.
        fs::write(dir.join("scenes.json"), "{ half").unwrap();
        assert!(again.read(canvas).is_none() && fs::read_to_string(dir.join("scenes.broken.json")).unwrap() == "{ half");
        assert!(again.read_backup(canvas).is_none());
        again.keep_backup(&c).unwrap();
        assert!(again.read_backup(canvas).is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn finds_where_to_stream() {
        let app = Router::new()
            .route("/api/multistream", get(async || Json(json!({ "ingestUrl": "rtmp://in.example/live", "streamKey": null, "destinations": [] }))))
            .route("/api/multistream/key", post(async || Json(json!({ "streamKey": "made" }))))
            .route("/api/studio/accounts/youtube/credentials", get(async || Json(json!({ "serverUrl": "rtmps://yt.example/x", "streamKey": "y" }))))
            .route("/api/studio/accounts/twitch/credentials", get(async || StatusCode::CONFLICT));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let (_keep, token) = watch::channel(Some("s".to_owned()));
        let api = Api::new(&origin, token.clone());
        let keys = [StreamKey::new("ab12cd34", "twitch", "", "", "live_1").unwrap()];
        let to = async |target| resolve(&api, target, &keys).await;
        let is = |server: &str, key: &str| Ok((server.to_owned(), key.to_owned()));
        assert_eq!(to("multistream").await, is("rtmp://in.example/live", "made"));
        assert_eq!(to("account:youtube").await, is("rtmps://yt.example/x", "y"));
        assert_eq!(to("account:twitch").await, Err("needs_scope"));
        assert_eq!(to("key:ab12cd34").await, is("rtmp://live.twitch.tv/app", "live_1"));
        assert_eq!(to("key:00000000").await, Err("key_missing"));
        assert_eq!(to("3f2b8c1e-9d4a-4c7e-8b1f-0a2d3e4f5a6b").await, Err("target_unavailable"));
        assert_eq!(resolve(&Api::new("http://127.0.0.1:9", token), "multistream", &[]).await, Err("offline"));
    }
}
