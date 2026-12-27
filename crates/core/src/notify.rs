//! Notifications the server sends to the desktop.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub kind: String,
    pub title: String,
    pub body: String,
    /// Where a click goes; always inside /app.
    pub url: Option<String>,
}

fn is_app_path(url: &str) -> bool {
    url.strip_prefix("/app").is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
}

impl Notification {
    /// Checks again what the server sends: text only, bounded, and a click target that stays inside /app.
    pub fn parse(raw: &Value) -> Option<Notification> {
        let text = |key: &str, max: usize| raw.get(key)?.as_str().filter(|s| crate::len16(s) <= max).map(str::to_owned);
        Some(Notification {
            kind: text("kind", 40).filter(|s| !s.is_empty())?,
            title: text("title", 120).filter(|s| !s.is_empty())?,
            body: text("body", 400)?,
            url: text("url", 200).filter(|u| is_app_path(u)),
        })
    }
}

/// A raid or a burst of subs must not bury the desktop: the first `max` notifications inside the window are shown, the
/// rest are counted and summed up once with [`Burst::flush`].
pub struct Burst {
    max: usize,
    window_ms: u64,
    stamps: Vec<u64>,
    held: usize,
}

impl Default for Burst {
    fn default() -> Self {
        Burst::new(4, 10_000)
    }
}

impl Burst {
    pub fn new(max: usize, window_ms: u64) -> Burst {
        Burst { max, window_ms, stamps: Vec::new(), held: 0 }
    }

    /// true: show it now; false: held for the summary.
    pub fn take(&mut self, now: u64) -> bool {
        self.stamps.retain(|t| now.saturating_sub(*t) < self.window_ms);
        let show = self.stamps.len() < self.max;
        if show {
            self.stamps.push(now);
        } else {
            self.held += 1;
        }
        show
    }

    pub fn flush(&mut self) -> usize {
        std::mem::take(&mut self.held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_well_formed_ones_and_only_in_app_targets() {
        let n = Notification::parse(&json!({ "kind": "donation", "title": "New donation", "body": "Ana donated 5 €", "url": "/app/activity" })).unwrap();
        assert_eq!((n.kind.as_str(), n.title.as_str(), n.body.as_str(), n.url.as_deref()), ("donation", "New donation", "Ana donated 5 €", Some("/app/activity")));
        let url = |url: &str| Notification::parse(&json!({ "kind": "sub", "title": "t", "body": "", "url": url })).unwrap().url;
        assert_eq!(url("https://evil.example"), None);
        assert_eq!(url("/application"), None);
        assert_eq!(url("/app").as_deref(), Some("/app"));
    }

    #[test]
    fn rejects_junk_and_oversized_text() {
        for bad in [
            json!(null),
            json!("x"),
            json!({}),
            json!({ "kind": "a", "title": "t" }),
            json!({ "kind": "a", "title": "x".repeat(200), "body": "b" }),
            json!({ "kind": "a", "title": "t", "body": 5 }),
        ] {
            assert_eq!(Notification::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn bursts_show_the_first_few_and_sum_up_once() {
        let mut b = Burst::new(3, 1000);
        assert_eq!([0, 1, 2, 3, 4].map(|t| b.take(t)), [true, true, true, false, false]);
        assert_eq!(b.flush(), 2);
        assert_eq!(b.flush(), 0);
        assert!(b.take(2000)); // window elapsed
    }
}
