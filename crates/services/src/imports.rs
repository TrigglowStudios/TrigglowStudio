//! The scene collections of OBS Studio and Streamlabs Desktop on this computer, to bring into the editor. Their folders
//! are only read.
use crate::app::Studio;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use studio_core::ini::Ini;
use studio_core::obs_detect::obs_config_dir;
use studio_core::studio::import::{About, Note, browser_docks, import_obs, import_streamlabs, obs_service, profile_settings, relocate_files};
use studio_core::studio::scenes::{Collection, Size};
use studio_core::studio::settings::{MULTISTREAM, size_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Obs,
    Streamlabs,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub program: Program,
    pub name: String,
    file: PathBuf,
}
/// What there is to bring.
#[derive(Clone, Debug, Default)]
pub struct Offer {
    /// The last one used, first.
    pub collections: Vec<Found>,
    /// OBS has a profile, and a stream key in it.
    pub profile: bool,
    pub key: bool,
}
/// What to bring besides the scenes.
#[derive(Clone, Copy, Debug, Default)]
pub struct With {
    /// OBS's canvas, frames and recordings folder.
    pub profile: bool,
    pub key: bool,
    /// A copy of every file they use, in our folder.
    pub files: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub scenes: usize,
    pub sources: usize,
    pub notes: Vec<Note>,
    pub key: bool,
    pub copied: usize,
    pub docks: usize,
}

fn read(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    Some(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}
fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&read(file)?).ok()
}
fn read_ini(file: &Path) -> Ini {
    Ini::parse(read(file).as_deref())
}
fn changed(file: &Path) -> SystemTime {
    fs::metadata(file).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Both programs' folders.
struct Places {
    obs: PathBuf,
    streamlabs: PathBuf,
}
impl Places {
    fn here() -> Places {
        // Streamlabs Desktop is only on Windows, next to OBS's folder; nobody has one there elsewhere.
        let obs = obs_config_dir();
        Places { streamlabs: obs.with_file_name("slobs-client").join("SceneCollections"), obs }
    }
    /// Since OBS 31 its settings say where the scenes and the profiles are, if they were moved.
    fn obs_basic(&self, which: &str, folder: &str) -> PathBuf {
        let moved = read_ini(&self.obs.join("global.ini")).get("Locations", which).filter(|p| !p.is_empty()).map(|p| Path::new(&p.replace("\\\\", "\\")).join("obs-studio"));
        moved.unwrap_or_else(|| self.obs.clone()).join("basic").join(folder)
    }
    /// What `user.ini` says (OBS 31), or `global.ini` before.
    fn obs_setting(&self, section: &str, key: &str) -> Option<String> {
        ["user.ini", "global.ini"].iter().find_map(|f| read_ini(&self.obs.join(f)).get(section, key).filter(|v| !v.is_empty()).map(str::to_owned))
    }

    fn collections(&self) -> Vec<Found> {
        let mut found = Vec::new();
        for entry in fs::read_dir(self.obs_basic("SceneCollections", "scenes")).into_iter().flatten().flatten() {
            let file = entry.path();
            if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                continue; // its copies end in .bak
            }
            let Some(raw) = read_json(&file) else { continue };
            let named = raw["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
            let name = named.unwrap_or_else(|| file.file_stem().unwrap_or_default().to_string_lossy().replace('_', " "));
            found.push(Found { program: Program::Obs, name, file });
        }
        let list = read_json(&self.streamlabs.join("manifest.json")).unwrap_or_default();
        for c in list["collections"].as_array().into_iter().flatten().filter(|c| c["deleted"] != true) {
            let plain = |id: &&str| (1..=80).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            let Some(id) = c["id"].as_str().filter(plain) else { continue };
            let file = self.streamlabs.join(format!("{id}.json"));
            if file.exists() {
                found.push(Found { program: Program::Streamlabs, name: c["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id).to_owned(), file });
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(changed(&f.file)));
        found
    }

    /// OBS's profile in use: its settings, and where it streams to.
    fn profile(&self) -> Option<(Ini, Value)> {
        let dir = self.obs_setting("Basic", "ProfileDir").or_else(|| self.obs_setting("Basic", "Profile"))?;
        if dir.contains(['/', '\\']) || dir.contains("..") {
            return None;
        }
        let folder = self.obs_basic("Profiles", "profiles").join(dir);
        let file = folder.join("basic.ini");
        file.exists().then(|| (read_ini(&file), read_json(&folder.join("service.json")).unwrap_or_default()))
    }
}

/// Where the file has its copy: made if it wasn't there. None: it isn't a file, or can't be read.
fn copy_to(folder: &Path, file: &str) -> Option<String> {
    let from = Path::new(file);
    if !from.is_file() {
        return None;
    }
    // Two of the same name from different folders are two.
    let mark: String = Sha256::digest(file).iter().take(5).map(|b| format!("{b:02x}")).collect();
    let to = folder.join(format!("{mark}-{}", from.file_name()?.to_string_lossy()));
    if !to.exists() {
        fs::create_dir_all(folder).ok()?;
        fs::copy(from, &to).ok()?;
    }
    Some(to.to_string_lossy().into_owned())
}

/// What can be brought from this computer. It reads the disk: not from the window.
pub fn offer() -> Offer {
    let places = Places::here();
    let profile = places.profile();
    Offer { collections: places.collections(), key: profile.as_ref().is_some_and(|(_, service)| obs_service(service).is_some()), profile: profile.is_some() }
}

impl Studio {
    /// The collection as one of ours; what comes with it is already saved among the broadcast's settings. It may copy
    /// big files: not from the window.
    pub fn import(&self, found: &Found, with: With, kinds: &HashSet<String>, canvas: Size) -> Result<(Collection, Report), &'static str> {
        self.import_from(&Places::here(), found, with, kinds, canvas)
    }

    fn import_from(&self, places: &Places, found: &Found, with: With, kinds: &HashSet<String>, canvas: Size) -> Result<(Collection, Report), &'static str> {
        let raw = read_json(&found.file).ok_or("read")?;
        let about = About { kinds: &|k| kinds.contains(k), file_exists: &|f| Path::new(f).exists(), canvas };
        let of_obs = found.program == Program::Obs;
        let mut new = if of_obs { import_obs(&raw, &about) } else { import_streamlabs(&raw, &about) };

        let mut settings = json!({});
        if let Some(t) = &new.transition {
            settings["transition"] = t.kind.into();
            settings["transitionMs"] = t.ms.into();
            if let Some((file, at)) = &t.stinger {
                settings["stingerFile"] = file.clone().into();
                settings["stingerPointMs"] = (*at).into();
            }
        }
        let profile = places.profile().filter(|_| of_obs);
        if let Some((ini, _)) = profile.as_ref().filter(|_| with.profile) {
            let (canvas, says) = profile_settings(ini);
            for (name, value) in says.as_object().into_iter().flatten() {
                // A folder of another computer is no use here.
                if name != "recordFolder" || value.as_str().is_some_and(|f| Path::new(f).is_dir()) {
                    settings[name] = value.clone();
                }
            }
            if let Some(canvas) = canvas {
                new.collection.canvas = canvas;
                let size = format!("{}x{}", canvas.width, canvas.height);
                if size_of(&size).is_some() {
                    settings["canvas"] = size.into();
                }
            }
        }
        let mut copied = 0;
        if with.files {
            let folder = self.data_dir().join("studio").join("media");
            relocate_files(&mut new.collection, |file| copy_to(&folder, file).inspect(|_| copied += 1));
        }

        let mut b = self.broadcast();
        b.update(&settings);
        // The docks with other pages; ours are there already.
        let mut docks = json!(b)["customDocks"].as_array().cloned().unwrap_or_default();
        let before = b.custom_docks.len();
        for (name, url) in browser_docks(places.obs_setting("BasicWindow", "ExtraBrowserDocks").filter(|_| of_obs).as_deref()) {
            if docks.iter().all(|d| d["url"] != url) {
                docks.push(json!({ "id": format!("dock-{}", studio_core::random_hex(4)), "name": name, "url": url }));
            }
        }
        b.update(&json!({ "customDocks": docks }));
        let docks = b.custom_docks.len().saturating_sub(before);

        let service = profile.filter(|_| with.key).and_then(|(_, service)| obs_service(&service));
        let mut key = false;
        if let Some((_, _, own)) = &service
            && own.starts_with("tgms_")
        {
            b.target = MULTISTREAM.into(); // it is our own: nothing to keep
            self.save_broadcast(&b);
        } else {
            self.save_broadcast(&b);
            key = service.is_some_and(|(platform, server, own)| self.add_stream_key(platform, "OBS", &server, &own));
        }
        Ok((new.collection, Report { scenes: new.scenes, sources: new.sources, notes: new.notes, key, copied, docks }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_both_programs_have() {
        let dir = std::env::temp_dir().join(format!("trigglow-imports-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write("obs-studio/basic/scenes/Mi_canal.json", "\u{feff}{}");
        write("obs-studio/basic/scenes/Mi_canal.json.bak", "{}");
        write("obs-studio/basic/scenes/broken.json", "{");
        write("obs-studio/global.ini", "[Basic]\nProfileDir=Old\n");
        write("obs-studio/user.ini", "[Basic]\nProfileDir=Main\n[BasicWindow]\nExtraBrowserDocks=[]\n");
        write("obs-studio/basic/profiles/Main/basic.ini", "[Video]\nFPSCommon=60\n");
        write("obs-studio/basic/profiles/Main/service.json", r#"{"settings":{"service":"Twitch","key":"live_1"}}"#);
        write("slobs/manifest.json", r#"{"collections":[{"id":"a-1","name":"Gaming"},{"id":"../x","name":"No"},{"id":"gone","name":"No"},{"id":"b","deleted":true}]}"#);
        write("slobs/a-1.json", "{}");
        write("slobs/b.json", "{}");
        let places = Places { obs: dir.join("obs-studio"), streamlabs: dir.join("slobs") };
        let mut names: Vec<_> = places.collections().into_iter().map(|f| f.name).collect();
        names.sort();
        assert_eq!(names, ["Gaming", "Mi canal"]);
        let (ini, service) = places.profile().unwrap();
        assert_eq!((ini.get("Video", "FPSCommon"), obs_service(&service).unwrap().0), (Some("60"), "twitch"));

        write("logo.png", "x");
        let copy = copy_to(&dir.join("media"), dir.join("logo.png").to_str().unwrap()).unwrap();
        assert!(copy.ends_with("-logo.png") && Path::new(&copy).exists());
        assert_eq!(copy_to(&dir.join("media"), "C:/nowhere.png"), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
