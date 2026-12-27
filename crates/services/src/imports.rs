//! The scene collections of OBS Studio and Streamlabs Desktop on this computer, to bring into the editor. Their folders
//! are only read.
use crate::app::Studio;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use studio_core::studio::import::{About, Note, browser_docks, import_obs, import_streamlabs, obs_service, profile_settings, relocate_files};
pub use studio_core::studio::import_files::{App, Found};
use studio_core::studio::import_files::{Places, read_json};
use studio_core::studio::scenes::{Collection, Size};
use studio_core::studio::settings::{MULTISTREAM, size_of};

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
        let places = Places::here();
        let raw = read_json(&found.file).ok_or("read")?;
        let about = About { kinds: &|k| kinds.contains(k), file_exists: &|f| Path::new(f).exists(), canvas };
        let of_obs = found.app == App::Obs;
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
        for (name, url) in browser_docks(places.docks().filter(|_| of_obs).as_deref()) {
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
    fn copies_each_file_once() {
        let dir = std::env::temp_dir().join(format!("trigglow-copies-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("logo.png"), "x").unwrap();
        let copy = || copy_to(&dir.join("media"), dir.join("logo.png").to_str().unwrap());
        let (first, again) = (copy().unwrap(), copy().unwrap());
        assert!(first == again && first.ends_with("-logo.png") && Path::new(&first).exists());
        assert_eq!((copy_to(&dir, "C:/nowhere.png"), copy_to(&dir, dir.to_str().unwrap())), (None, None));
        fs::remove_dir_all(dir).unwrap();
    }
}
