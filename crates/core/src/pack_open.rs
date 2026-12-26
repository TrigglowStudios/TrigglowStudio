//! Opening `.overlaytrigglow` packs by double-click: the installer registers the extension, so the system launches the
//! app with the file's path (also on a second launch). The app uploads it and shows the import wizard.
use std::path::{Path, PathBuf};

pub const PACK_EXT: &str = ".overlaytrigglow";
/// Above the API's own cap (Admin → Ajustes, 200 MB by default); the API gives the real answer.
pub const PACK_MAX_BYTES: u64 = 300 * 1024 * 1024;

/// The pack files among a launch's arguments (absolute, existing).
pub fn pack_files(args: impl IntoIterator<Item = String>, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    args.into_iter().filter(|a| a.to_lowercase().ends_with(PACK_EXT) && exists(Path::new(a))).filter_map(|a| std::path::absolute(a).ok()).collect()
}

/// What the app does with the API's answer to an upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackOutcome {
    Wizard(String),
    /// A licensed pack (bought outside Trigglow) only installs with its code.
    Redeem,
    SignedOut,
    Error(String),
}

pub fn pack_outcome(status: u16, id: Option<&str>, error: Option<&str>) -> PackOutcome {
    match (status, id.filter(|i| !i.is_empty()), error) {
        (401, ..) => PackOutcome::SignedOut,
        (200..=299, Some(id), _) => PackOutcome::Wizard(id.to_owned()),
        (_, _, Some("license_required")) => PackOutcome::Redeem,
        (_, _, e) => PackOutcome::Error(e.unwrap_or("generic").to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_double_clicked_pack_among_the_arguments() {
        let args = ["Trigglow.exe", "--hidden", "/home/me/Relay.OverlayTrigglow", "/missing.overlaytrigglow", "notes.txt"].map(String::from);
        let found = pack_files(args, |p| !p.to_string_lossy().contains("missing"));
        assert_eq!(found, [std::path::absolute("/home/me/Relay.OverlayTrigglow").unwrap()]);
        assert!(pack_files(["Trigglow.exe".to_owned()], |_| true).is_empty());
    }

    #[test]
    fn maps_the_upload_answer_to_what_the_app_does() {
        assert_eq!(pack_outcome(201, Some("abc"), None), PackOutcome::Wizard("abc".into()));
        assert_eq!(pack_outcome(401, None, None), PackOutcome::SignedOut);
        assert_eq!(pack_outcome(422, None, Some("license_required")), PackOutcome::Redeem);
        assert_eq!(pack_outcome(422, None, Some("not_a_pack")), PackOutcome::Error("not_a_pack".into()));
        assert_eq!(pack_outcome(500, None, None), PackOutcome::Error("generic".into()));
    }
}
