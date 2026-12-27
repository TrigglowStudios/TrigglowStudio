//! Signing in with the browser: the user signs in there however they like and confirms a code, and the app, which
//! never sees a password, receives a session of its own (`/auth/plugin/*`).
use serde::Deserialize;
use std::time::Duration;
use studio_core::trust::Trust;
use tokio::time::{Instant, sleep};

const POLL: Duration = Duration::from_secs(2);
const DEADLINE: Duration = Duration::from_secs(10 * 60);

/// Asks for a code, hands over the address to open in the browser, and waits for the session token. The error is a
/// name (`rate_limited`, `expired`…). To cancel, drop it.
pub async fn sign_in(api: &str, trust: Trust, open: impl FnOnce(&str)) -> Result<String, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Start {
        device_code: String,
        verification_url: String,
    }
    #[derive(Deserialize)]
    struct Poll {
        status: String,
        token: Option<String>,
    }
    let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let res = http.post(format!("{api}/auth/plugin/start?app=desktop")).send().await.map_err(|_| "offline")?;
    match res.status().as_u16() {
        200..=299 => {}
        429 => return Err("rate_limited".into()),
        status => return Err(format!("start_failed_{status}")),
    }
    let start: Start = res.json().await.map_err(|_| "bad_answer")?;
    if !trust.trusts(&start.verification_url) {
        return Err("untrusted_verification_url".into());
    }
    open(&start.verification_url);

    let until = Instant::now() + DEADLINE;
    while Instant::now() < until {
        sleep(POLL).await;
        // A network blip just means asking again: the code stays valid until the deadline.
        let Ok(res) = http.get(format!("{api}/auth/plugin/poll")).query(&[("code", &start.device_code)]).send().await else { continue };
        if res.status() == 404 {
            break;
        }
        if let Ok(Poll { status, token: Some(token) }) = res.json().await
            && status == "approved"
        {
            return Ok(token);
        }
    }
    Err("expired".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::Query, http::StatusCode, routing::get, routing::post};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU32, Ordering};

    async fn serve(verification_url: &'static str) -> String {
        static POLLS: AtomicU32 = AtomicU32::new(0);
        let start = async move || Json(json!({ "deviceCode": "d&1", "verificationUrl": verification_url }));
        let poll = async |Query(q): Query<HashMap<String, String>>| {
            assert_eq!(q["code"], "d&1");
            match POLLS.fetch_add(1, Ordering::Relaxed) {
                0 => (StatusCode::BAD_GATEWAY, Json(json!(null))),
                1 => (StatusCode::OK, Json(json!({ "status": "pending" }))),
                2 => (StatusCode::OK, Json(json!({ "status": "approved", "token": "t" }))),
                _ => (StatusCode::NOT_FOUND, Json(json!(null))),
            }
        };
        let app = Router::new().route("/auth/plugin/start", post(start)).route("/auth/plugin/poll", get(poll));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        api
    }

    #[tokio::test]
    async fn waits_for_the_browser_and_only_opens_our_site() {
        let api = serve("https://www.trigglow.com/link?code=AB").await;
        let mut opened = String::new();
        assert_eq!(sign_in(&api, Trust::default(), |u| opened = u.to_owned()).await, Ok("t".into()));
        assert_eq!(opened, "https://www.trigglow.com/link?code=AB");
        assert_eq!(sign_in(&api, Trust::default(), |_| {}).await, Err("expired".into()));

        let api = serve("https://evil.example/link").await;
        assert_eq!(sign_in(&api, Trust::default(), |_| panic!("opened")).await, Err("untrusted_verification_url".into()));
    }
}
