//! Where OBS and Streamlabs Desktop keep their collections on this PC. Only read.
use crate::ini::{Ini, unescape};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Obs,
    Streamlabs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub app: App,
    pub name: String,
    pub file: PathBuf,
    /// Milliseconds since 1970.
    pub modified: u64,
}

/// The folders of both: `obs_config_dir()`, and `slobs-client` where Windows keeps the apps' data.
pub struct Places {
    pub obs: PathBuf,
    pub streamlabs: PathBuf,
}

fn read_text(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    Some(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}
pub fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&read_text(file)?).ok()
}

fn modified(file: &Path) -> u64 {
    let time = std::fs::metadata(file).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Places {
    pub fn here() -> Places {
        let apps = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
        Places { obs: crate::obs_detect::obs_config_dir(), streamlabs: apps.join("slobs-client") }
    }

    fn ini(&self, name: &str) -> Ini {
        Ini::parse(read_text(&self.obs.join(name)).as_deref())
    }
    /// The one of the window (OBS 31), or the one before it.
    fn setting(&self, section: &str, key: &str) -> Option<String> {
        ["user.ini", "global.ini"].iter().find_map(|f| self.ini(f).get(section, key).map(str::to_owned)).filter(|v| !v.is_empty())
    }
    /// `basic/<what>`, unless OBS was told to keep it somewhere else.
    fn basic(&self, what: &str, moved: &str) -> PathBuf {
        let global = self.ini("global.ini");
        let base = global.get("Locations", moved).filter(|p| !p.is_empty()).map(|p| Path::new(&p.replace("\\\\", "\\")).join("obs-studio"));
        base.unwrap_or_else(|| self.obs.clone()).join("basic").join(what)
    }

    /// Every collection of both, the latest first.
    pub fn collections(&self) -> Vec<Found> {
        let mut out = Vec::new();
        let scenes = std::fs::read_dir(self.basic("scenes", "SceneCollections")).into_iter().flatten().flatten().map(|e| e.path());
        // Never its .bak copies.
        for file in scenes.filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))) {
            let Some(raw) = read_json(&file) else { continue };
            let from_file = file.file_stem().unwrap_or_default().to_string_lossy().replace('_', " ");
            let name = raw["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map_or(from_file, str::to_owned);
            out.push(Found { app: App::Obs, name, modified: modified(&file), file });
        }
        let dir = self.streamlabs.join("SceneCollections");
        let manifest = read_json(&dir.join("manifest.json")).unwrap_or_default();
        for c in super::list(&manifest["collections"]) {
            let id = c["id"].as_str().filter(|id| (1..=80).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
            let Some(id) = id.filter(|_| c["deleted"] != true) else { continue };
            let file = dir.join(format!("{id}.json"));
            if file.exists() {
                let name = c["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id).to_owned();
                out.push(Found { app: App::Streamlabs, name, modified: c["modified"].as_u64().unwrap_or_else(|| modified(&file)), file });
            }
        }
        out.sort_by_key(|c| std::cmp::Reverse(c.modified));
        out
    }

    /// OBS's own docks with a web page, as it saves them.
    pub fn docks(&self) -> Option<String> {
        self.setting("BasicWindow", "ExtraBrowserDocks").map(|d| unescape(&d))
    }

    /// OBS's profile in use: its settings and its destination (Null if none is saved).
    pub fn profile(&self) -> Option<(Ini, Value)> {
        let dir = self.setting("Basic", "ProfileDir").or_else(|| self.setting("Basic", "Profile"))?;
        if dir.contains(['/', '\\']) || dir.contains("..") {
            return None;
        }
        let folder = self.basic("profiles", "Profiles").join(dir);
        let ini = Ini::parse(Some(&read_text(&folder.join("basic.ini"))?));
        Some((ini, read_json(&folder.join("service.json")).unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    #[test]
    fn finds_what_both_keep() {
        let dir = std::env::temp_dir().join(format!("trigglow-import-{}", std::process::id()));
        let places = Places { obs: dir.join("obs-studio"), streamlabs: dir.join("slobs-client") };
        assert!(places.collections().is_empty() && places.profile().is_none() && places.docks().is_none());
        let (scenes, profile, slobs) = (dir.join("obs-studio/basic/scenes"), dir.join("moved/obs-studio/basic/profiles/Mine"), dir.join("slobs-client/SceneCollections"));
        for dir in [&scenes, &profile, &slobs] {
            create_dir_all(dir).unwrap();
        }
        write(scenes.join("My_scenes.json"), "\u{feff}{}").unwrap();
        write(scenes.join("Broken.json"), "{").unwrap();
        write(scenes.join("My_scenes.json.bak"), "{}").unwrap();
        write(slobs.join("abc.json"), "{}").unwrap();
        write(
            slobs.join("manifest.json"),
            r#"{ "collections": [{ "id": "abc", "name": "Live", "modified": 5 }, { "id": "../x" }, { "id": "gone" }, { "id": "abc", "deleted": true }] }"#,
        )
        .unwrap();
        write(dir.join("obs-studio/global.ini"), format!("[Locations]\nProfiles={}\n", dir.join("moved").display().to_string().replace('\\', "\\\\"))).unwrap();
        write(dir.join("obs-studio/user.ini"), "[Basic]\nProfileDir=Mine\n[BasicWindow]\nExtraBrowserDocks=[{\"title\":\"a \\\\\"b\\\\\"\"}]\n").unwrap();
        write(profile.join("basic.ini"), "[Video]\nBaseCX=1920\n").unwrap();
        let found = places.collections();
        assert_eq!(found.iter().map(|f| (f.app, f.name.as_str())).collect::<Vec<_>>(), [(App::Obs, "My scenes"), (App::Streamlabs, "Live")]);
        assert_eq!(places.docks().as_deref(), Some(r#"[{"title":"a \"b\""}]"#));
        let (ini, service) = places.profile().unwrap();
        assert_eq!((ini.get("Video", "BaseCX"), service), (Some("1920"), Value::Null));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
