//! Trigglow's docks inside OBS: `ExtraBrowserDocks` in OBS's user.ini. Only while OBS is closed (it rewrites the file
//! on exit), and never over a list we can't read: that would delete the streamer's own docks.
use crate::ini::{Ini, escape, unescape};
use crate::trust::DockKind;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

/// OBS's list of docks could not be understood; nothing must be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnreadableDocks;

fn title(dock: &Value) -> Option<&str> {
    dock.get("title")?.as_str()
}
fn url_of(dock: &Value) -> &str {
    dock.get("url").and_then(Value::as_str).unwrap_or_default()
}

fn read(ini: &Ini) -> Result<Vec<Value>, UnreadableDocks> {
    let saved = match ini.get("BasicWindow", "ExtraBrowserDocks") {
        None | Some("") => return Ok(Vec::new()),
        Some(s) => s,
    };
    // The second try: written unescaped by an older version of the app.
    serde_json::from_str(&unescape(saved)).or_else(|_| serde_json::from_str(saved)).map_err(|_| UnreadableDocks)
}

fn write(ini: &mut Ini, docks: Vec<Value>) {
    ini.set("BasicWindow", "ExtraBrowserDocks", &escape(&Value::Array(docks).to_string()));
}

fn put(ini: &mut Ini, name: &str, url: &str) -> Result<(), UnreadableDocks> {
    let mut docks = read(ini)?;
    let dock = json!({ "title": name, "url": url });
    match docks.iter_mut().find(|d| title(d).is_some_and(|t| t.to_lowercase() == name.to_lowercase())) {
        Some(old) => *old = dock,
        None => docks.push(dock),
    }
    write(ini, docks);
    Ok(())
}

/// user.ini with a custom browser dock added, or updated if one has that title.
pub fn with_browser_dock(raw: Option<&str>, name: &str, url: &str) -> Result<String, UnreadableDocks> {
    let mut ini = Ini::parse(raw);
    put(&mut ini, name, url)?;
    Ok(ini.to_string())
}

/// sha256 of a dock credential: what the server keeps as the dock's token_hash.
pub fn dock_credential_hash(credential: &str) -> String {
    Sha256::digest(credential).iter().map(|b| format!("{b:02x}")).collect()
}

/// The credential of an old secret-URL dock of this kind (`https://dock.trigglow.com/<kind>#k=tgdr_…`, as 0.7.x
/// installed it). That host is gone; it is only recognised so those docks can be found and replaced.
fn legacy_credential(url: &str, kind: DockKind) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let path = if kind == DockKind::Chat { "/chat" } else { "/activity" };
    let credential = u.fragment()?.strip_prefix("k=")?;
    let secure = u.scheme() == "https" || is_old_local(&u);
    (secure && is_old_host(&u) && u.path() == path && crate::is_token(credential, "tgdr_", 43)).then(|| credential.to_owned())
}

fn is_old_local(u: &Url) -> bool {
    u.host_str() == Some("dock.localhost") && u.port() == Some(5173)
}
fn is_old_host(u: &Url) -> bool {
    u.host_str() == Some("dock.trigglow.com") || is_old_local(u)
}

/// Puts `url` in place of the old secret-URL dock whose credential hashes to `hash`, keeping that dock's title. Nothing
/// is guessed: false when no dock has that credential (another channel's, another account's).
fn replace_legacy(ini: &mut Ini, url: &str, kind: DockKind, hash: &str) -> Result<bool, UnreadableDocks> {
    let mut docks = read(ini)?;
    let old = docks.iter_mut().find(|d| title(d).is_some() && legacy_credential(url_of(d), kind).is_some_and(|c| dock_credential_hash(&c) == hash));
    let Some(old) = old else { return Ok(false) };
    old["url"] = url.into();
    write(ini, docks);
    Ok(true)
}

/// "Change the URL in OBS": swaps the matching old dock, or adds the new one. The bool: whether it was swapped.
pub fn with_legacy_dock_replaced(raw: Option<&str>, name: &str, url: &str, kind: DockKind, hash: Option<&str>) -> Result<(String, bool), UnreadableDocks> {
    let mut ini = Ini::parse(raw);
    let replaced = match hash {
        Some(h) => replace_legacy(&mut ini, url, kind, h)?,
        None => false,
    };
    if !replaced {
        put(&mut ini, name, url)?;
    }
    Ok((ini.to_string(), replaced))
}

/// The kind of a Trigglow dock already in OBS, and whether it is an old secret-URL one.
pub fn trigglow_dock_in(url: &str) -> Option<(DockKind, bool)> {
    let u = Url::parse(url).ok()?;
    let path = u.path().to_lowercase();
    let current = matches!(u.host_str(), Some("www.trigglow.com" | "trigglow.com" | "dev.trigglow.com" | "localhost" | "127.0.0.1"));
    match path.trim_end_matches('/') {
        "/dock/activity" if current => Some((DockKind::Activity, false)),
        "/dock/chat" if current => Some((DockKind::Chat, false)),
        "/activity" if is_old_host(&u) => Some((DockKind::Activity, true)),
        "/chat" if is_old_host(&u) => Some((DockKind::Chat, true)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DockPresence {
    /// A code-linked Trigglow dock.
    pub linked: bool,
    /// An old secret-URL one.
    pub legacy: bool,
}

/// What OBS already has: (activity, chat).
pub fn trigglow_docks_in(raw: Option<&str>) -> (DockPresence, DockPresence) {
    let mut out = (DockPresence::default(), DockPresence::default());
    for dock in read(&Ini::parse(raw)).unwrap_or_default() {
        let Some((kind, legacy)) = trigglow_dock_in(url_of(&dock)) else { continue };
        let p = if kind == DockKind::Chat { &mut out.1 } else { &mut out.0 };
        *(if legacy { &mut p.legacy } else { &mut p.linked }) = true;
    }
    out
}

pub struct DockToWrite {
    pub kind: DockKind,
    pub title: String,
    pub url: String,
    /// sha256 of the credential of the old dock this one replaces.
    pub replaces: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockAction {
    Added,
    Replaced,
    /// OBS already has a code-linked one of this kind: they all share one credential, so a second adds nothing.
    Kept,
}

/// Writes the Trigglow docks, never twice, and never over a dock that only shares the name.
pub fn with_trigglow_docks(raw: Option<&str>, docks: &[DockToWrite]) -> Result<(String, Vec<(DockKind, DockAction)>), UnreadableDocks> {
    let mut ini = Ini::parse(raw);
    let mut actions = Vec::new();
    for d in docks {
        let action = if let Some(hash) = &d.replaces
            && replace_legacy(&mut ini, &d.url, d.kind, hash)?
        {
            DockAction::Replaced
        } else {
            let current = read(&ini)?;
            if current.iter().any(|x| trigglow_dock_in(url_of(x)) == Some((d.kind, false))) {
                DockAction::Kept
            } else {
                let taken: Vec<String> = current.iter().filter_map(title).map(str::to_lowercase).collect();
                let names = std::iter::once(d.title.clone()).chain((2..).map(|n| format!("{} {n}", d.title)));
                let name = names.into_iter().find(|n| !taken.contains(&n.to_lowercase())).unwrap_or_default();
                put(&mut ini, &name, &d.url)?;
                DockAction::Added
            }
        };
        actions.push((d.kind, action));
    }
    let changed = actions.iter().any(|(_, a)| *a != DockAction::Kept);
    Ok((if changed { ini.to_string() } else { raw.unwrap_or_default().to_owned() }, actions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use DockKind::{Activity, Chat};

    fn token(prefix: &str, c: &str) -> String {
        format!("{prefix}_{}", c.repeat(43))
    }
    fn ini_with(docks: &[(&str, &str)]) -> String {
        let docks: Vec<Value> = docks.iter().map(|(t, u)| json!({ "title": t, "url": u })).collect();
        format!("[General]\nFirstRun=true\n\n[BasicWindow]\nExtraBrowserDocks={}\n", escape(&Value::Array(docks).to_string()))
    }
    fn docks_of(ini: &str) -> Vec<(String, String)> {
        read(&Ini::parse(Some(ini))).unwrap().iter().map(|d| (title(d).unwrap().to_owned(), url_of(d).to_owned())).collect()
    }
    fn pairs(docks: &[(&str, &str)]) -> Vec<(String, String)> {
        docks.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    }
    fn dock(kind: DockKind, title: &str, url: &str, replaces: Option<String>) -> DockToWrite {
        DockToWrite { kind, title: title.into(), url: url.into(), replaces }
    }

    #[test]
    fn adds_a_dock_and_updates_it_without_duplicating() {
        let out = with_browser_dock(Some("[BasicWindow]\nExtraBrowserDocks=[]\n"), "Trigglow Chat", "https://old.url").unwrap();
        assert_eq!(out, "[BasicWindow]\nExtraBrowserDocks=[{\"title\":\"Trigglow Chat\",\"url\":\"https://old.url\"}]\n");
        let out = with_browser_dock(Some(&out), "trigglow chat", "https://new.url").unwrap();
        assert_eq!(docks_of(&out), pairs(&[("trigglow chat", "https://new.url")]));
    }

    #[test]
    fn keeps_the_other_docks_when_a_title_has_quotes() {
        // As OBS 30 saves it.
        let raw = r#"[BasicWindow]
ExtraBrowserDocks=[{"title": "Mi \\"chat\\"", "url": "https://example.com"}, {"title": "Otro", "url": "https://example.org"}]
"#;
        let out = with_browser_dock(Some(raw), "Trigglow Chat", "https://new.url").unwrap();
        assert_eq!(docks_of(&out), pairs(&[("Mi \"chat\"", "https://example.com"), ("Otro", "https://example.org"), ("Trigglow Chat", "https://new.url")]));
        assert!(out.contains(r#"Mi \\"chat\\""#));
        assert_eq!(with_browser_dock(Some(&out), "Trigglow Chat", "https://new.url").unwrap(), out);
    }

    #[test]
    fn never_writes_over_a_list_it_cannot_read() {
        for bad in ["[{\"title\":", "{}"] {
            assert_eq!(with_browser_dock(Some(&format!("[BasicWindow]\nExtraBrowserDocks={bad}\n")), "x", "https://new.url"), Err(UnreadableDocks));
        }
    }

    #[test]
    fn change_the_url_swaps_only_the_dock_with_that_credential_and_keeps_its_title() {
        let (mine, other) = (token("tgdr", "B"), token("tgdr", "D"));
        let next = format!("https://www.trigglow.com/dock/activity#e={}", token("tgde", "C"));
        let theirs = format!("https://dock.trigglow.com/activity#k={other}");
        let chat = format!("https://dock.trigglow.com/chat#k={mine}");
        let ini =
            ini_with(&[("Otro canal", &theirs), ("Mi actividad", &format!("https://dock.trigglow.com/activity#k={mine}")), ("Chat", &chat), ("Otra cosa", "https://example.com")]);
        let (out, replaced) = with_legacy_dock_replaced(Some(&ini), "Trigglow OBS", &next, Activity, Some(&dock_credential_hash(&mine))).unwrap();
        assert!(replaced);
        assert_eq!(docks_of(&out), pairs(&[("Otro canal", &theirs), ("Mi actividad", &next), ("Chat", &chat), ("Otra cosa", "https://example.com")]));
    }

    #[test]
    fn change_the_url_never_guesses() {
        let next = format!("https://www.trigglow.com/dock/activity#e={}", token("tgde", "C"));
        let ini = ini_with(&[("Trigglow OBS", &format!("https://dock.trigglow.com/activity#k={}", token("tgdr", "B")))]);
        for hash in [None, Some(dock_credential_hash(&token("tgdr", "Z"))), Some("not-a-hash".into())] {
            let (out, replaced) = with_legacy_dock_replaced(Some(&ini), "Trigglow OBS 2", &next, Activity, hash.as_deref()).unwrap();
            assert!(!replaced);
            assert_eq!(out, with_browser_dock(Some(&ini), "Trigglow OBS 2", &next).unwrap());
        }
    }

    #[test]
    fn recognises_trigglow_docks_already_in_obs() {
        let linked = format!("https://www.trigglow.com/dock/activity#e={}", token("tgde", "A"));
        let old = format!("https://dock.trigglow.com/chat#k={}", token("tgdr", "B"));
        assert_eq!(trigglow_dock_in(&linked), Some((Activity, false)));
        assert_eq!(trigglow_dock_in("https://trigglow.com/dock/chat"), Some((Chat, false)));
        assert_eq!(trigglow_dock_in(&old), Some((Chat, true)));
        for no in ["https://evil.io/dock/activity", "https://www.trigglow.com/app/docks", "42"] {
            assert_eq!(trigglow_dock_in(no), None);
        }
        let ini = ini_with(&[("Mi actividad", &linked), ("Chat viejo", &old), ("Otra", "https://example.com")]);
        assert_eq!(trigglow_docks_in(Some(&ini)), (DockPresence { linked: true, legacy: false }, DockPresence { linked: false, legacy: true }));
        assert_eq!(trigglow_docks_in(None), Default::default());
    }

    #[test]
    fn sets_up_both_docks_once() {
        let url = |kind: &str, c: &str| format!("https://www.trigglow.com/dock/{kind}#e={}", token("tgde", c));
        let both = |c: &str| [dock(Activity, "Trigglow Activity", &url("activity", c), None), dock(Chat, "Trigglow Chat", &url("chat", c), None)];
        let ini = ini_with(&[("Otra", "https://example.com")]);
        let (out, actions) = with_trigglow_docks(Some(&ini), &both("A")).unwrap();
        assert_eq!(actions, [(Activity, DockAction::Added), (Chat, DockAction::Added)]);
        assert_eq!(docks_of(&out), pairs(&[("Otra", "https://example.com"), ("Trigglow Activity", &url("activity", "A")), ("Trigglow Chat", &url("chat", "A"))]));
        assert!(out.starts_with("[General]\nFirstRun=true"));
        let (again, actions) = with_trigglow_docks(Some(&out), &both("X")).unwrap();
        assert_eq!(actions, [(Activity, DockAction::Kept), (Chat, DockAction::Kept)]);
        assert_eq!(again, out);
    }

    #[test]
    fn swaps_only_the_matching_old_dock_and_never_reuses_a_name() {
        let (mine, other) = (token("tgdr", "B"), token("tgdr", "D"));
        let activity = format!("https://www.trigglow.com/dock/activity#e={}", token("tgde", "A"));
        let chat = format!("https://www.trigglow.com/dock/chat#e={}", token("tgde", "C"));
        let (old, theirs) = (format!("https://dock.trigglow.com/chat#k={mine}"), format!("https://dock.trigglow.com/chat#k={other}"));
        let ini = ini_with(&[("Actividad", &activity), ("Chat de antes", &old), ("Chat de otro canal", &theirs), ("Trigglow Chat", "https://example.com/not-ours")]);
        let docks = [dock(Activity, "Trigglow Activity", &activity, None), dock(Chat, "Trigglow Chat", &chat, Some(dock_credential_hash(&mine)))];
        let (out, actions) = with_trigglow_docks(Some(&ini), &docks).unwrap();
        assert_eq!(actions, [(Activity, DockAction::Kept), (Chat, DockAction::Replaced)]);
        assert_eq!(
            docks_of(&out),
            pairs(&[("Actividad", &activity), ("Chat de antes", &chat), ("Chat de otro canal", &theirs), ("Trigglow Chat", "https://example.com/not-ours")])
        );
        // No match: added under a free name, the foreign "Trigglow Chat" stays.
        let (out, actions) = with_trigglow_docks(Some(&ini), &[dock(Chat, "Trigglow Chat", &chat, Some(dock_credential_hash(&token("tgdr", "Z"))))]).unwrap();
        assert_eq!(actions, [(Chat, DockAction::Added)]);
        let all = docks_of(&out);
        assert_eq!(all.len(), 5);
        assert_eq!(all[3], ("Trigglow Chat".to_owned(), "https://example.com/not-ours".to_owned()));
        assert_eq!(all[4], ("Trigglow Chat 2".to_owned(), chat));
    }
}
