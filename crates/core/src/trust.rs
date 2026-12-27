//! Which addresses the app trusts.
use url::Url;

const TRUSTED_HOSTS: [&str; 3] = ["trigglow.com", "www.trigglow.com", "api.trigglow.com"];
/// The web origins the docks are served from (the dock lives under /dock/ of the web app).
const DOCK_HOSTS: [&str; 2] = ["www.trigglow.com", "trigglow.com"];
/// The develop stack: its web and its API.
const DEV_HOST: &str = "dev.trigglow.com";
const DEV_API_HOST: &str = "apidev.trigglow.com";

/// What this build may talk to besides production. Decided once at startup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trust {
    /// The develop stack: only builds pointed at it, never a production install.
    pub dev: bool,
    /// A web/API on this computer: only development builds.
    pub localhost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockKind {
    Activity,
    Chat,
}

fn is_localhost(u: &Url) -> bool {
    u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1"))
}

impl Trust {
    /// Only these origins may receive the session cookie or be loaded inside the app window.
    pub fn trusts(self, raw: &str) -> bool {
        Url::parse(raw).is_ok_and(|u| self.trusts_url(&u))
    }

    pub(crate) fn trusts_url(self, u: &Url) -> bool {
        let host = u.host_str().unwrap_or_default();
        if u.scheme() == "https" {
            return TRUSTED_HOSTS.contains(&host) || (self.dev && (host == DEV_HOST || host == DEV_API_HOST));
        }
        self.localhost && is_localhost(u)
    }

    /// The only outside URLs the OBS dock installer accepts: `<web origin>/dock/activity` or `/dock/chat`, either
    /// public (no fragment: the dock shows a code) or with a one-use desktop ticket (`#e=tgde_…`). The old secret URLs
    /// (`#k=tgdr_…`) are refused, and so is the old `dock.trigglow.com` host, which never served the dock.
    pub fn is_dock_url(self, raw: &str) -> bool {
        let Ok(u) = Url::parse(raw) else { return false };
        let host = u.host_str().unwrap_or_default();
        let trusted = if u.scheme() == "https" { u.port().is_none() && (DOCK_HOSTS.contains(&host) || (self.dev && host == DEV_HOST)) } else { self.localhost && is_localhost(&u) };
        trusted
            && dock_kind(&u).is_some()
            && u.query().is_none_or(str::is_empty)
            && u.username().is_empty()
            && u.password().is_none_or(str::is_empty)
            && u.fragment().is_none_or(|f| f.is_empty() || crate::is_token(f, "e=tgde_", 43))
    }
}

/// Where the site at that origin is seen: production sends `trigglow.com` to `www.trigglow.com`.
pub fn origins_of(web: &str) -> Vec<&str> {
    const PRODUCTION: [&str; 2] = ["https://trigglow.com", "https://www.trigglow.com"];
    if PRODUCTION.contains(&web) { PRODUCTION.to_vec() } else { vec![web] }
}

fn dock_kind(u: &Url) -> Option<DockKind> {
    match u.path() {
        "/dock/activity" => Some(DockKind::Activity),
        "/dock/chat" => Some(DockKind::Chat),
        _ => None,
    }
}

/// The kind of a dock URL already accepted by [`Trust::is_dock_url`].
pub fn dock_kind_of(raw: &str) -> Option<DockKind> {
    dock_kind(&Url::parse(raw).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_installer_takes_public_urls_and_desktop_tickets_never_secrets() {
        let prod = Trust::default();
        let e = format!("tgde_{}", "A".repeat(43));
        let k = format!("tgdr_{}", "A".repeat(43));
        for origin in ["https://www.trigglow.com", "https://trigglow.com"] {
            for ok in ["/dock/activity".into(), "/dock/chat".into(), format!("/dock/activity#e={e}"), format!("/dock/chat#e={e}")] {
                assert!(prod.is_dock_url(&format!("{origin}{ok}")), "{origin}{ok}");
            }
        }
        for bad in [
            // The secret URLs of before 0.8.0.
            format!("https://www.trigglow.com/dock/activity#k={k}"),
            format!("https://www.trigglow.com/dock/chat#k={k}"),
            // The old dock host never served the dock, not even with a valid ticket.
            "https://dock.trigglow.com/activity".into(),
            format!("https://dock.trigglow.com/activity#e={e}"),
            format!("https://www.trigglow.com/activity#e={e}"),
            // Wrong ticket shapes, paths, hosts, schemes, ports and query strings.
            "https://www.trigglow.com/dock/chat#e=tgde_short".into(),
            format!("https://www.trigglow.com/dock/chat#e={e}&k={k}"),
            format!("https://www.trigglow.com/dock/chat#x={e}"),
            format!("https://www.trigglow.com/dock/other#e={e}"),
            "https://www.trigglow.com/dock/chat/".into(),
            "https://www.trigglow.com/dock/".into(),
            "https://www.trigglow.com/app/docks".into(),
            "https://www.trigglow.com.evil.io/dock/chat".into(),
            "https://evil.io/www.trigglow.com/dock/chat".into(),
            "https://api.trigglow.com/dock/chat".into(),
            "https://user@www.trigglow.com/dock/chat".into(),
            "https://www.trigglow.com:8443/dock/chat".into(),
            "http://www.trigglow.com/dock/chat".into(),
            "https://www.trigglow.com/dock/chat?x=1".into(),
            "javascript:alert(1)".into(),
            // The develop stack and localhost only for builds pointed at them.
            "https://dev.trigglow.com/dock/chat".into(),
            "http://localhost:5173/dock/chat".into(),
        ] {
            assert!(!prod.is_dock_url(&bad), "{bad}");
        }
        assert!(Trust { dev: true, localhost: false }.is_dock_url(&format!("https://dev.trigglow.com/dock/activity#e={e}")));
        let local = Trust { dev: false, localhost: true };
        assert!(local.is_dock_url("http://localhost:5173/dock/chat"));
        assert!(local.is_dock_url(&format!("http://127.0.0.1:5174/dock/activity#e={e}")));
        assert!(!local.is_dock_url(&format!("http://localhost:5173/dock/activity#k={k}")));
        assert!(!local.is_dock_url("http://dock.localhost:5173/chat"));
        assert_eq!(dock_kind_of("https://www.trigglow.com/dock/chat"), Some(DockKind::Chat));
        assert_eq!(dock_kind_of(&format!("https://www.trigglow.com/dock/activity#e={e}")), Some(DockKind::Activity));
        assert_eq!(dock_kind_of("https://dock.trigglow.com/chat"), None);
    }
}
