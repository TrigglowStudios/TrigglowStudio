//! What to do with a navigation from the app window.
use crate::trust::Trust;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    /// Stay in the window (only /app/** on a trusted origin).
    Allow,
    /// An account-link start (API /auth/<provider>/start): finish it in the system browser with a one-use ticket.
    /// Provider pages never load in the app.
    Link,
    /// The web wants its login or home page (in any language): show the app's own sign-in screen instead.
    SignIn,
    /// Hand it to the system browser.
    External,
    /// Not http(s): drop it.
    Ignore,
}

/// The web's home page in another language: English is at `/`, the rest under a language prefix (plus `/en`).
/// The dashboard and the login page never get one.
const LOCALE_HOMES: [&str; 16] = ["en", "es", "pt-br", "zh", "fr", "it", "de", "ru", "ko", "ja", "hi", "ca", "ca-valencia", "uk", "eu", "gl"];

fn is_home(path: &str) -> bool {
    let first = path[1..].strip_suffix('/').unwrap_or(&path[1..]);
    path == "/" || LOCALE_HOMES.iter().any(|l| first.eq_ignore_ascii_case(l))
}

fn is_link_start(path: &str) -> bool {
    path.strip_prefix("/auth/").and_then(|p| p.strip_suffix("/start")).is_some_and(|p| matches!(p, "kick" | "twitch" | "youtube" | "discord" | "spotify"))
}

pub fn classify(raw: &str, trust: Trust) -> Nav {
    let Ok(u) = Url::parse(raw) else { return Nav::Ignore };
    if !matches!(u.scheme(), "https" | "http") {
        return Nav::Ignore;
    }
    if trust.trusts_url(&u) {
        let p = u.path();
        if p == "/app" || p.starts_with("/app/") {
            return Nav::Allow;
        }
        if is_home(p) || p == "/login" || p.starts_with("/login/") {
            return Nav::SignIn;
        }
        if is_link_start(p) {
            return Nav::Link;
        }
    }
    Nav::External
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROD: Trust = Trust { dev: false, localhost: false };

    fn all(trust: Trust, cases: &[(&str, Nav)]) {
        for (url, want) in cases {
            assert_eq!(classify(url, trust), *want, "{url}");
        }
    }

    #[test]
    fn keeps_the_app_on_app() {
        all(
            PROD,
            &[
                ("https://trigglow.com/app/automations?x=1", Nav::Allow),
                ("https://trigglow.com/app", Nav::Allow),
                ("https://trigglow.com/login", Nav::SignIn),
                ("https://trigglow.com/", Nav::SignIn),
                // The home page in another language is the same page; other public pages go to the browser.
                ("https://trigglow.com/es", Nav::SignIn),
                ("https://trigglow.com/pt-br/", Nav::SignIn),
                ("https://trigglow.com/ca-valencia", Nav::SignIn),
                ("https://trigglow.com/es/precios", Nav::External),
                ("https://trigglow.com/esports", Nav::External),
                ("https://trigglow.com/es/app", Nav::External),
                ("https://trigglow.com/docs", Nav::External),
                ("https://trigglow.com/admin", Nav::External),
                ("https://trigglow.com/application", Nav::External),
                ("https://trigglow.com.evil.io/app", Nav::External),
                ("javascript:alert(1)", Nav::Ignore),
                ("file:///etc/passwd", Nav::Ignore),
            ],
        );
    }

    #[test]
    fn account_links_go_to_the_browser_and_provider_pages_never_load() {
        all(
            PROD,
            &[
                ("https://api.trigglow.com/auth/discord/start", Nav::Link),
                ("https://api.trigglow.com/auth/twitch/start?intent=link&next=%2Fapp", Nav::Link),
                ("https://api.trigglow.com/auth/youtube/start?intent=multistream", Nav::Link),
                ("https://api.trigglow.com/auth/spotify/start", Nav::Link),
                ("https://api.trigglow.com/auth/kick/start?intent=link", Nav::Link),
                ("https://api.trigglow.com/auth/kick/callback?code=x", Nav::External),
                ("https://evil.io/auth/twitch/start", Nav::External),
                ("https://discord.com/oauth2/authorize", Nav::External),
                ("https://id.twitch.tv/oauth2/authorize", Nav::External),
            ],
        );
    }

    #[test]
    fn localhost_and_develop_only_for_builds_pointed_at_them() {
        all(
            PROD,
            &[
                ("http://localhost:5173/app", Nav::External),
                ("http://localhost:5173/auth/twitch/start?intent=link", Nav::External),
                ("https://dev.trigglow.com/app", Nav::External),
            ],
        );
        all(Trust { dev: false, localhost: true }, &[("http://localhost:5173/app", Nav::Allow), ("http://localhost:5173/auth/twitch/start?intent=link", Nav::Link)]);
        all(Trust { dev: true, localhost: false }, &[("https://dev.trigglow.com/app", Nav::Allow)]);
    }
}
