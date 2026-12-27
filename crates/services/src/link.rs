//! The link with the Trigglow API: Socket.IO v5 over a WebSocket, signed in with the streamer's own session.
//! https://github.com/socketio/socket.io-protocol · https://github.com/socketio/engine.io-protocol
use crate::ws::{self, Incoming};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use studio_core::desktop_action::DesktopAction;
use studio_core::notify::Notification;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

/// What the server tells the app.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// Signed in (again): the moment to say what this app can do.
    Online,
    Offline,
    Notify(Notification),
    /// Something the app mirrors may have changed (latest follower, a goal's progress…).
    Data,
    /// A replay clip was asked for from a Stream Deck; `announce`: also say it in chat.
    Clip {
        announce: bool,
    },
    /// The music overlay wants to know what plays on this PC.
    NowPlaying(bool),
    /// Song requests in "Spotify app" mode: the track to open in the local Spotify.
    SpotifyPlay(String),
    Action(DesktopAction),
}

fn parse_event(name: &str, data: &Value) -> Option<LinkEvent> {
    Some(match name {
        "desktop:notify" => LinkEvent::Notify(Notification::parse(data)?),
        "desktop:data" => LinkEvent::Data,
        "desktop:clip" => LinkEvent::Clip { announce: data["announce"] == true },
        "desktop:now-playing-config" => LinkEvent::NowPlaying(data["enabled"] == true),
        "desktop:spotify-play" => {
            let id = data["trackId"].as_str().filter(|id| id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()))?;
            LinkEvent::SpotifyPlay(id.to_owned())
        }
        "desktop:action" => match DesktopAction::parse(data)? {
            DesktopAction::ClipReplay => LinkEvent::Clip { announce: false },
            action => LinkEvent::Action(action),
        },
        _ => return None,
    })
}

/// A plain track address only shows it in Spotify; with a position, Spotify starts playing.
pub fn spotify_uri(track: &str) -> String {
    format!("spotify:track:{track}#0:01")
}

/// `42["name",data]` or `42<id>["name",data]` → name and data.
fn parse_packet(packet: &str) -> Option<(String, Value)> {
    let body = packet.strip_prefix("42")?.trim_start_matches(|c: char| c.is_ascii_digit());
    let mut parts: Vec<Value> = serde_json::from_str(body).ok()?;
    let data = if parts.len() > 1 { parts.swap_remove(1) } else { Value::Null };
    Some((parts.first()?.as_str()?.to_owned(), data))
}

fn socket_url(api: &str) -> Option<String> {
    let mut url = url::Url::parse(api).ok()?.join("/socket.io/?EIO=4&transport=websocket").ok()?;
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme).ok()?;
    Some(url.into())
}

const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// The server said no (or is still starting): ask again after this.
const REFUSED_RETRY: Duration = Duration::from_secs(15);

/// Cheap to clone.
#[derive(Clone, Default)]
pub struct ApiLink {
    /// Where to write while signed in.
    out: Arc<Mutex<Option<UnboundedSender<String>>>>,
}

impl ApiLink {
    /// Stays connected while there is a session token; a new token connects again with it.
    pub fn start(api: &str, token: watch::Receiver<Option<String>>) -> (ApiLink, UnboundedReceiver<LinkEvent>) {
        let link = ApiLink::default();
        let (events, inbox) = unbounded_channel();
        if let Some(url) = socket_url(api) {
            tokio::spawn(link.clone().run(url, token, events));
        }
        (link, inbox)
    }

    /// Dropped while offline: what it says is only worth something now.
    fn emit(&self, event: &str, data: impl serde::Serialize) {
        if let Some(out) = self.out.lock().unwrap().as_ref() {
            let _ = out.send(format!("42{}", json!([event, data])));
        }
    }

    pub fn is_online(&self) -> bool {
        self.out.lock().unwrap().is_some()
    }
    /// What this app can do right now (the server sends the Stream Deck's clip keys by it).
    pub fn send_caps(&self, replay_clip: bool) {
        self.emit("desktop:caps", json!({ "replayClip": replay_clip }));
    }
    pub fn send_obs_event(&self, event: &studio_core::obs_events::ObsEvent) {
        self.emit("desktop:event", event);
    }
    pub fn send_now_playing(&self, playing: Option<&studio_core::now_playing::NowPlaying>) {
        self.emit("desktop:now-playing", playing);
    }
    pub fn send_lol_moment(&self, m: &studio_core::lol::Moment) {
        let mut moment = json!({ "kind": "game", "game": "lol", "detail": m.code, "ageMs": m.age_ms });
        if let Some(stats) = &m.stats {
            moment["stats"] = json!(stats);
        }
        self.emit("desktop:moment", moment);
    }
    /// The highlight detector heard or saw something.
    pub fn send_reaction(&self) {
        self.emit("desktop:moment", json!({ "kind": "reaction", "ageMs": 0 }));
    }
    pub fn send_lol_live(&self, line: &studio_core::lol::LiveLine) {
        self.emit("desktop:lol-live", line);
    }
    pub fn send_cs2_live(&self, line: &studio_core::cs2::Line) {
        self.emit("desktop:cs2-live", line);
    }

    async fn run(self, url: String, mut token: watch::Receiver<Option<String>>, events: UnboundedSender<LinkEvent>) {
        let mut wait = 2;
        while !events.is_closed() {
            let Some(session) = token.borrow_and_update().clone() else {
                if token.changed().await.is_err() {
                    return;
                }
                continue;
            };
            let (was_online, refused) = tokio::select! {
                ended = self.connected(&url, &session, &events) => ended,
                _ = token.changed() => (true, false), // signed in or out: start over with it
            };
            if self.out.lock().unwrap().take().is_some() {
                let _ = events.send(LinkEvent::Offline);
            }
            wait = if was_online { 2 } else { (wait * 2).min(30) };
            tokio::select! {
                () = sleep(if refused { REFUSED_RETRY } else { Duration::from_secs(wait) }) => {}
                _ = token.changed() => token.mark_changed(),
                () = events.closed() => {}
            }
        }
    }

    /// One connection, until it ends: whether it got to sign in, and whether the server refused.
    async fn connected(&self, url: &str, token: &str, events: &UnboundedSender<LinkEvent>) -> (bool, bool) {
        let Ok((out, mut inbox)) = ws::open(url).await else { return (false, false) };
        // Until the server says how often it pings.
        let mut silence = Duration::from_secs(20);
        let mut online = false;
        let auth_deadline = sleep(AUTH_TIMEOUT);
        tokio::pin!(auth_deadline);
        loop {
            let packet = tokio::select! {
                msg = timeout(silence, inbox.recv()) => match msg {
                    Ok(Some(Incoming::Text(packet))) => packet,
                    _ => return (online, false), // closed, or silent for too long
                },
                () = &mut auth_deadline, if !online => return (false, true),
            };
            let sent = match packet.as_bytes() {
                [b'0', ..] => {
                    let open: Value = serde_json::from_str(&packet[1..]).unwrap_or_default();
                    let ms = |key: &str| open[key].as_u64().unwrap_or(20_000);
                    silence = Duration::from_millis(ms("pingInterval") + ms("pingTimeout"));
                    out.send(format!("40{}", json!({ "token": token })))
                }
                [b'2', ..] => out.send("3".into()),
                [b'4', b'0', ..] => out.send(r#"420["desktop:auth",{}]"#.into()),
                // The answer to that: [true] or [false].
                b"430[true]" => {
                    online = true;
                    *self.out.lock().unwrap() = Some(out.clone());
                    let _ = events.send(LinkEvent::Online);
                    Ok(())
                }
                [b'4', b'3', ..] | [b'4', b'4', ..] => return (false, true),
                [b'1', ..] | [b'4', b'1', ..] => return (online, false),
                _ => {
                    if let Some(event) = parse_packet(&packet).and_then(|(name, data)| parse_event(&name, &data)) {
                        let _ = events.send(event);
                    }
                    Ok(())
                }
            };
            if sent.is_err() {
                return (online, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    #[test]
    fn reads_packets_and_ignores_what_it_does_not_know() {
        assert_eq!(parse_packet(r#"42["desktop:data"]"#), Some(("desktop:data".into(), Value::Null)));
        assert_eq!(parse_packet(r#"4217["a",{"b":1}]"#), Some(("a".into(), json!({ "b": 1 }))));
        assert_eq!(parse_packet("42nope"), None);
        assert_eq!(parse_event("desktop:spotify-play", &json!({ "trackId": "4uLU6hMCjMI75M1A2tKUQC" })), Some(LinkEvent::SpotifyPlay("4uLU6hMCjMI75M1A2tKUQC".into())));
        assert_eq!(parse_event("desktop:spotify-play", &json!({ "trackId": "x&calc.exe" })), None);
        assert_eq!(parse_event("desktop:action", &json!({ "type": "clip_replay" })), Some(LinkEvent::Clip { announce: false }));
        assert_eq!(parse_event("desktop:whatever", &Value::Null), None);
        assert_eq!(socket_url("https://api.example.com").as_deref(), Some("wss://api.example.com/socket.io/?EIO=4&transport=websocket"));
    }

    #[tokio::test]
    async fn signs_in_answers_pings_and_comes_back_with_a_new_session() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for expected in ["one", "two"] {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                let mut say = async |text: &str, hear: &str| {
                    ws.send(Message::text(text)).await.unwrap();
                    if !hear.is_empty() {
                        assert_eq!(ws.next().await.unwrap().unwrap().into_text().unwrap(), hear);
                    }
                };
                say(r#"0{"sid":"a","pingInterval":25000,"pingTimeout":20000}"#, &format!(r#"40{{"token":"{expected}"}}"#)).await;
                say(r#"40{"sid":"b"}"#, r#"420["desktop:auth",{}]"#).await;
                say("2", "3").await;
                say("430[true]", r#"42["desktop:caps",{"replayClip":true}]"#).await;
                say(r#"42["desktop:clip",{"announce":true}]"#, "").await;
                while let Some(Ok(_)) = ws.next().await {}
            }
        });
        let (token, watch) = watch::channel(Some("one".to_owned()));
        let (link, mut events) = ApiLink::start(&api, watch);
        assert!(!link.is_online());
        for again in ["two", ""] {
            assert_eq!(events.recv().await, Some(LinkEvent::Online));
            link.send_caps(true);
            assert_eq!(events.recv().await, Some(LinkEvent::Clip { announce: true }));
            token.send_replace((!again.is_empty()).then(|| again.to_owned()));
            assert_eq!(events.recv().await, Some(LinkEvent::Offline));
        }
        timeout(Duration::from_secs(10), server).await.unwrap().unwrap();
    }
}
