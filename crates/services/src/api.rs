//! The Trigglow API with the streamer's own session, as the panel uses it.
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use studio_core::locale::Locale;
use studio_core::money::format_money;
use studio_core::text_sources::{BindingId, TextData, Widget, anonymous};
use tokio::sync::watch;

const SESSION_COOKIE: &str = "trigglow_session";

#[derive(Clone)]
pub struct Api {
    http: reqwest::Client,
    pub origin: String,
    token: watch::Receiver<Option<String>>,
}

impl Api {
    pub fn new(origin: &str, token: watch::Receiver<Option<String>>) -> Api {
        // No redirects: the session never travels to another address.
        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).redirect(reqwest::redirect::Policy::none());
        Api { http: http.build().expect("TLS"), origin: origin.trim_end_matches('/').to_owned(), token }
    }

    pub fn signed_in(&self) -> bool {
        self.token.borrow().is_some()
    }

    /// A request to `/path` of the API, signed in.
    pub fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let req = self.http.request(method, format!("{}{path}", self.origin));
        match self.token.borrow().as_deref() {
            Some(token) => {
                let value: String = url::form_urlencoded::byte_serialize(token.as_bytes()).collect();
                req.header("cookie", format!("{SESSION_COOKIE}={value}"))
            }
            None => req,
        }
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> reqwest::Result<T> {
        self.request(reqwest::Method::GET, path).send().await?.error_for_status()?.json().await
    }

    async fn latest(&self, kind: Option<&str>) -> reqwest::Result<Option<Activity>> {
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            items: Vec<Activity>,
        }
        let Some(kind) = kind else { return Ok(None) };
        Ok(self.get::<Page>(&format!("/api/activity?kind={kind}&limit=1&days=90")).await?.items.into_iter().next())
    }

    /// What the OBS text sources mirror, asking only for what the bindings use.
    pub async fn text_data(&self, overlay_id: Option<&str>, needs: &[BindingId], locale: Locale) -> reqwest::Result<TextData> {
        #[derive(Deserialize)]
        struct Widgets {
            #[serde(default)]
            widgets: Vec<Value>,
            currency: Option<String>,
        }
        let Some(id) = overlay_id else { return Ok(TextData::default()) };
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let kind = |of: BindingId, kind| needs.contains(&of).then_some(kind);
        let widgets = format!("/api/overlay/{id}/widgets");
        let (follower, sub, donation, snapshot) = tokio::try_join!(
            self.latest(kind(BindingId::LatestFollower, "follow")),
            self.latest(kind(BindingId::LatestSub, "sub")),
            self.latest(kind(BindingId::LatestDonation, "payment")),
            self.get::<Widgets>(&widgets),
        )?;
        let currency = snapshot.currency;
        let named = |a: Option<Activity>| a.and_then(|a| a.viewer_name).filter(|n| !n.is_empty());
        let donation = donation.map(|d| {
            let amount = d.amount.as_ref().and_then(|a| a.as_f64().or_else(|| a.as_str()?.parse().ok()));
            let written = amount.map(|a| format_money(a, d.currency.as_deref().or(currency.as_deref()).unwrap_or("eur"), locale));
            (named(Some(d)).unwrap_or_else(|| anonymous(locale).to_owned()), written.unwrap_or_default())
        });
        let widgets = snapshot.widgets.into_iter().filter(|w| w["kind"] == "quest" || w["kind"] == "goal");
        let widgets = widgets.filter_map(|w| serde_json::from_value::<Widget>(w).ok());
        let widgets = widgets.map(|w| Widget { currency: w.currency.or_else(|| currency.clone()), ..w }).collect();
        Ok(TextData { follower: named(follower), sub: named(sub), donation, widgets })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Activity {
    viewer_name: Option<String>,
    /// In the currency's main unit; the API sends it as text.
    amount: Option<Value>,
    currency: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::Query, http::HeaderMap, routing::get};
    use serde_json::json;
    use std::collections::HashMap;

    #[tokio::test]
    async fn reads_the_latest_values_and_goals_with_the_session() {
        let activity = async |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| {
            assert_eq!(headers["cookie"], "trigglow_session=s%2F1");
            Json(match q["kind"].as_str() {
                "follow" => json!({ "items": [{ "viewerName": "Ana" }] }),
                "payment" => json!({ "items": [{ "viewerName": null, "amount": "12.50", "currency": "usd" }] }),
                _ => panic!("nobody asked for subs"),
            })
        };
        let widgets = async || {
            Json(
                json!({ "currency": "eur", "widgets": [{ "kind": "goal", "widgetId": "g", "title": "T", "current": 1, "target": 2, "ratio": 0.5, "metric": "donations" }, { "kind": "poll" }] }),
            )
        };
        let app = Router::new().route("/api/activity", get(activity)).route("/api/overlay/ov/widgets", get(widgets));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let (_keep, token) = watch::channel(Some("s/1".to_owned()));
        let api = Api::new(&origin, token);
        let data = api.text_data(Some("ov"), &[BindingId::LatestFollower, BindingId::LatestDonation], Locale::Es).await.unwrap();
        assert_eq!((data.follower.as_deref(), data.sub), (Some("Ana"), None));
        assert_eq!(data.donation, Some(("Anónimo".into(), "12,50\u{a0}US$".into())));
        assert_eq!((data.widgets.len(), data.widgets[0].currency.as_deref()), (1, Some("eur")));
        assert_eq!(api.text_data(None, &[], Locale::Es).await.unwrap(), TextData::default());
    }
}
