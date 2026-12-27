//! What the update feed says: the `latest*.yml` the releases carry, written by electron-builder.
use base64::{Engine as _, engine::general_purpose::STANDARD};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub file: String,
    pub sha512: Vec<u8>,
    pub size: u64,
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|n| n.parse().ok());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// Only forward, and never to a trial version.
pub fn is_newer(version: &str, than: &str) -> bool {
    // Who has a trial of a version gets that version when it comes out.
    let (trial_of, trial) = than.split_once('-').map_or((than, false), |(v, _)| (v, true));
    matches!((numbers(version), numbers(trial_of)), (Some(a), Some(b)) if a > b || (trial && a == b))
}

/// The file for this kind of installation: the one whose name ends like that.
pub fn read_feed(yml: &str, ending: &str) -> Option<Release> {
    let value = |line: &str, key: &str| {
        let rest = line.trim_start().trim_start_matches("- ").strip_prefix(key)?.strip_prefix(':')?;
        Some(rest.trim().trim_matches(['\'', '"']).to_owned())
    };
    let version = yml.lines().filter(|l| !l.starts_with([' ', '-'])).find_map(|l| value(l, "version"))?;
    numbers(&version)?;
    // Its entry in `files`: until the next one starts, or the list ends.
    let mut lines = yml.lines().skip_while(|l| l.trim_end() != "files:").skip(1).skip_while(|l| {
        let ours = l.trim_start().starts_with("- ") && value(l, "url").is_some_and(|f| f.to_lowercase().ends_with(ending));
        !ours
    });
    let file = value(lines.next()?, "url")?;
    // It becomes the name of a file here, and part of an address.
    let plain = !file.starts_with('.') && file.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let entry: Vec<_> = lines.take_while(|l| l.starts_with(' ') && !l.trim_start().starts_with("- ")).collect();
    let sha512 = STANDARD.decode(entry.iter().find_map(|l| value(l, "sha512"))?).ok()?;
    let size = entry.iter().find_map(|l| value(l, "size"))?.parse().ok()?;
    (plain && sha512.len() == 64).then_some(Release { version, file, sha512, size })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_only() {
        assert!(is_newer("2.0.1", "2.0.0") && is_newer("2.10.0", "2.9.9") && is_newer("3.0.0", "2.9.9"));
        assert!(is_newer("2.0.0", "2.0.0-beta.1") && !is_newer("1.1.0", "2.0.0-beta.1") && !is_newer("2.0.0-beta.2", "2.0.0-beta.1"));
        for v in ["2.0.0", "1.9.9", "2.0.1-beta.1", "2.1", "2.1.0.0", "", "x"] {
            assert!(!is_newer(v, "2.0.0"), "{v}");
        }
    }

    #[test]
    fn finds_the_file_of_this_installation() {
        let (a, b) = (STANDARD.encode([1; 64]), STANDARD.encode([2; 64]));
        let yml = format!(
            "version: 2.1.0\nfiles:\n  - url: Trigglow-2.1.0-linux-x86_64.AppImage\n    sha512: {a}\n    size: 10\n    blockMapSize: 3\n  - url: Trigglow-2.1.0-linux-amd64.deb\n    sha512: {b}\n    size: 20\npath: Trigglow-2.1.0-linux-x86_64.AppImage\nsha512: {a}\nreleaseDate: '2026-12-26T10:00:00.000Z'\n"
        );
        let deb = read_feed(&yml, ".deb").unwrap();
        assert_eq!((deb.version.as_str(), deb.file.as_str(), deb.sha512, deb.size), ("2.1.0", "Trigglow-2.1.0-linux-amd64.deb", vec![2; 64], 20));
        assert_eq!(read_feed(&yml, ".appimage").unwrap().size, 10);
        assert_eq!(read_feed(&yml, ".rpm"), None);
        // Without its own checksum it isn't taken, whatever the others have.
        assert_eq!(read_feed(&yml.replacen("sha512", "sha256", 1), ".appimage"), None);
        assert_eq!(read_feed(&yml.replace("Trigglow-2.1.0-linux-amd64", "../../x"), ".deb"), None);
        assert_eq!(read_feed("<html>", ".exe"), None);
    }
}
