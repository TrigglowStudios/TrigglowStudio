//! What the app was before, in Electron, kept in a folder of its own: the first time this one opens, it takes the
//! settings, the scenes, the clips still to upload and the session. The old folder stays as it was.
use std::io;
use std::path::Path;

/// Only when there is nothing yet in `to`. `old`: the folder of the Electron app; `api_host`: whose session it is.
pub fn take_over(old: &Path, to: &Path, api_host: &str) {
    if to.join("config.json").exists() || !old.join("config.json").exists() {
        return;
    }
    if let Err(e) = copy(old, to, api_host) {
        eprintln!("[from the old app] {e}");
    }
}

fn copy(old: &Path, to: &Path, api_host: &str) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    // The addresses that OBS and the games already have carry these.
    for name in ["local-dock-token", "cs2-gsi-token"] {
        let (from, to) = (old.join(name), to.join(name));
        if from.exists() && !to.exists() {
            std::fs::copy(from, to)?;
        }
    }
    for folder in ["studio", "clip-queue"] {
        copy_folder(&old.join(folder), &to.join(folder))?;
    }
    let config = std::fs::read_to_string(old.join("config.json"))?;
    #[cfg(windows)]
    let config = {
        let key = chromium::key(old);
        if let Some(token) = key.as_ref().and_then(|key| chromium::session(old, to, api_host, key))
            && let Err(e) = crate::secret::write_file(&to.join("session"), &token)
        {
            eprintln!("[from the old app] the session: {e}");
        }
        reseal(&config, |s| chromium::open(s, key.as_ref()?))
    };
    // Elsewhere what sealed them is the system's keyring: they are asked for again.
    #[cfg(not(windows))]
    let _ = api_host;
    // The last one: without it, everything is tried again.
    std::fs::write(to.join("config.json"), config)
}

/// What the old engine wrote there for itself stays behind.
fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let (entry, kind) = entry.and_then(|e| e.file_type().map(|k| (e, k)))?;
        let at = to.join(entry.file_name());
        if kind.is_dir() && entry.file_name() != "node-obs" {
            copy_folder(&entry.path(), &at)?;
        } else if kind.is_file() && !at.exists() {
            std::fs::copy(entry.path(), at)?;
        }
    }
    Ok(())
}

/// The secrets of the settings, as this app keeps them.
#[cfg(any(windows, test))]
fn reseal(config: &str, open: impl Fn(&str) -> Option<String>) -> String {
    use serde_json::Value;
    let Ok(mut all) = serde_json::from_str::<Value>(config) else { return config.into() };
    let change = |holder: &mut Value, name: &str| {
        if holder["encrypted"] != true {
            return;
        }
        let new = holder[name].as_str().and_then(&open).and_then(|text| crate::secret::seal(&text));
        if let Some(new) = new {
            holder[name] = new.stored.into();
            holder["encrypted"] = new.encrypted.into();
        }
    };
    if let Some(obs) = all.get_mut("obs").filter(|o| o.is_object()) {
        change(obs, "password");
    }
    if let Some(keys) = all.get_mut("studioKeys").and_then(Value::as_array_mut) {
        keys.iter_mut().filter(|k| k.is_object()).for_each(|k| change(k, "key"));
    }
    all.to_string()
}

/// How Chromium keeps secrets on Windows: with a key of its own, which only this Windows user can open.
#[cfg(any(windows, test))]
mod chromium {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Nonce};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use rusqlite::{Connection, OpenFlags};
    use sha2::{Digest, Sha256};
    use std::path::Path;

    #[cfg(windows)]
    pub fn key(old: &Path) -> Option<Vec<u8>> {
        let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(old.join("Local State")).ok()?).ok()?;
        let sealed = STANDARD.decode(state["os_crypt"]["encrypted_key"].as_str()?).ok()?;
        crate::secret::unprotect(sealed.strip_prefix(b"DPAPI")?)
    }

    fn open_bytes(sealed: &[u8], key: &[u8]) -> Option<Vec<u8>> {
        let (nonce, text) = sealed.strip_prefix(b"v10")?.split_at_checked(12)?;
        Aes256Gcm::new_from_slice(key).ok()?.decrypt(Nonce::from_slice(nonce), text).ok()
    }
    /// One in the settings.
    pub fn open(sealed: &str, key: &[u8]) -> Option<String> {
        String::from_utf8(open_bytes(&STANDARD.decode(sealed).ok()?, key)?).ok()
    }

    /// The session's token, from its cookie. `work`: where to leave a copy of them for a moment.
    pub fn session(old: &Path, work: &Path, host: &str, key: &[u8]) -> Option<String> {
        let copy = work.join("old-cookies");
        std::fs::copy(["Network/Cookies", "Cookies"].map(|p| old.join(p)).into_iter().find(|p| p.exists())?, &copy).ok()?;
        let found = cookie(&copy, host, key);
        let _ = std::fs::remove_file(copy);
        found
    }
    fn cookie(file: &Path, host: &str, key: &[u8]) -> Option<String> {
        let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let find = "SELECT value, encrypted_value FROM cookies WHERE name = 'trigglow_session' AND host_key = ?1";
        let (plain, sealed): (String, Vec<u8>) = db.query_row(find, [host], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
        let value = if sealed.is_empty() {
            plain
        } else {
            let value = open_bytes(&sealed, key)?;
            // Newer ones begin with whose it is.
            String::from_utf8(value.strip_prefix(Sha256::digest(host).as_slice()).unwrap_or(&value).to_vec()).ok()?
        };
        // It was written as in an address.
        let token = url::form_urlencoded::parse(format!("t={}", value.replace('+', "%2B")).as_bytes()).next()?.1.into_owned();
        Some(token).filter(|t| !t.is_empty())
    }

    #[cfg(test)]
    pub fn seal(text: &[u8], key: &[u8]) -> Vec<u8> {
        let nonce = [7; 12];
        [b"v10", &nonce[..], &Aes256Gcm::new_from_slice(key).unwrap().encrypt(Nonce::from_slice(&nonce), text).unwrap()].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::json;
    use sha2::{Digest, Sha256};

    const KEY: [u8; 32] = [3; 32];

    #[test]
    fn takes_everything_once() {
        let dir = std::env::temp_dir().join(format!("trigglow-electron-{}", std::process::id()));
        let (old, new) = (dir.join("old"), dir.join("new"));
        std::fs::create_dir_all(old.join("studio/node-obs/logs")).unwrap();
        std::fs::create_dir_all(old.join("clip-queue")).unwrap();
        for (file, text) in [
            ("config.json", r#"{"onboarded":true}"#),
            ("local-dock-token", "abc"),
            ("studio/scenes.json", "{}"),
            ("studio/node-obs/logs/a.txt", "log"),
            ("clip-queue/a.mp4", "clip"),
        ] {
            std::fs::write(old.join(file), text).unwrap();
        }
        take_over(&old, &new, "api.trigglow.com");
        let read = |file: &str| std::fs::read_to_string(new.join(file)).unwrap_or_default();
        assert_eq!([read("config.json"), read("local-dock-token"), read("studio/scenes.json"), read("clip-queue/a.mp4")], [r#"{"onboarded":true}"#, "abc", "{}", "clip"]);
        assert!(!new.join("studio/node-obs").exists());
        // From then on they are this app's.
        std::fs::write(old.join("config.json"), "{}").unwrap();
        take_over(&old, &new, "api.trigglow.com");
        assert_eq!(read("config.json"), r#"{"onboarded":true}"#);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn opens_the_secrets_of_the_old_app() {
        let sealed = |text: &str| STANDARD.encode(chromium::seal(text.as_bytes(), &KEY));
        let config = json!({
            "obs": { "mode": "manual", "password": sealed("clave"), "encrypted": true },
            "studioKeys": [{ "id": "a", "key": sealed("live_1"), "encrypted": true }, { "id": "b", "key": "typed", "encrypted": false }, { "id": "c", "key": "djEw", "encrypted": true }],
        });
        let new: serde_json::Value = serde_json::from_str(&reseal(&config.to_string(), |s| chromium::open(s, &KEY))).unwrap();
        let open =
            |v: &serde_json::Value, name: &str| crate::secret::open(&studio_core::config::Secret { stored: v[name].as_str().unwrap().into(), encrypted: v["encrypted"] == true });
        assert_eq!(open(&new["obs"], "password").as_deref(), Some("clave"));
        let keys = [0, 1, 2].map(|i| open(&new["studioKeys"][i], "key"));
        assert_eq!(keys, [Some("live_1".into()), Some("typed".into()), None]);
    }

    #[test]
    fn finds_the_session_among_the_cookies() {
        let dir = std::env::temp_dir().join(format!("trigglow-cookies-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Network")).unwrap();
        let db = rusqlite::Connection::open(dir.join("Network/Cookies")).unwrap();
        db.execute("CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB)", []).unwrap();
        let add = |host: &str, name: &str, value: &[u8]| {
            db.execute("INSERT INTO cookies VALUES (?1, ?2, '', ?3)", rusqlite::params![host, name, chromium::seal(value, &KEY)]).unwrap();
        };
        add("api.trigglow.com", "other", b"no");
        add("api.trigglow.com", "trigglow_session", &[Sha256::digest("api.trigglow.com").as_slice(), b"a.b%2B%3D"].concat());
        add("apidev.trigglow.com", "trigglow_session", b"older+1");
        drop(db);
        let of = |host: &str, key: &[u8]| chromium::session(&dir, &dir, host, key);
        assert_eq!(of("api.trigglow.com", &KEY).as_deref(), Some("a.b+="));
        assert_eq!(of("apidev.trigglow.com", &KEY).as_deref(), Some("older+1"));
        assert_eq!((of("trigglow.com", &KEY), of("api.trigglow.com", &[1; 32])), (None, None));
        assert!(!dir.join("old-cookies").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
