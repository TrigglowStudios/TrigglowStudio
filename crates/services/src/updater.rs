//! The app updates itself: it asks the API's feed, downloads in the background and installs when the streamer says so,
//! or by itself when it is closed.
use crate::app::{Note, Studio};
use futures_util::StreamExt;
use reqwest::Client;
use sha2::{Digest, Sha512};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use studio_core::trust::Trust;
use studio_core::update::{Release, is_newer, read_feed};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::sleep;

const FIRST_CHECK: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// Several times what the installer weighs: whatever the feed says, the disk isn't filled.
const MAX_BYTES: u64 = 1 << 30;

/// How this copy was installed, which is how it is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HowInstalled {
    /// The Windows installer, for this user only.
    Windows,
    AppImage(PathBuf),
    /// `deb`, `rpm` or `pacman`.
    Package(String),
}

impl HowInstalled {
    /// None: a build of the developer, or unpacked by hand.
    pub fn find() -> Option<HowInstalled> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        if cfg!(windows) {
            return dir.join("Uninstall Trigglow.exe").exists().then_some(HowInstalled::Windows);
        }
        if let Some(image) = std::env::var_os("APPIMAGE").filter(|p| !p.is_empty()) {
            return Some(HowInstalled::AppImage(image.into()));
        }
        let kind = std::fs::read_to_string(dir.join("resources/package-type")).ok()?;
        ["deb", "rpm", "pacman"].contains(&kind.trim()).then(|| HowInstalled::Package(kind.trim().to_owned()))
    }

    fn feed(&self) -> &'static str {
        if *self == HowInstalled::Windows { "latest.yml" } else { "latest-linux.yml" }
    }
    fn ending(&self) -> String {
        match self {
            HowInstalled::Windows => ".exe".into(),
            HowInstalled::AppImage(_) => ".appimage".into(),
            HowInstalled::Package(kind) => format!(".{kind}"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    Unsupported,
    Idle,
    Checking,
    Downloading {
        version: String,
        percent: u8,
    },
    Ready {
        version: String,
    },
    UpToDate,
    Error,
}

pub struct Updater {
    how: Option<HowInstalled>,
    http: Client,
    feed: String,
    dir: PathBuf,
    now: watch::Sender<Update>,
    /// The file that waits to be installed.
    file: watch::Sender<Option<PathBuf>>,
}

impl Updater {
    pub fn new(how: Option<HowInstalled>, api: &str, data_dir: &Path, trust: Trust) -> Updater {
        // The feed sends to where the file is, with an address of its own. The session doesn't go in any of this.
        let http = Client::builder().https_only(!trust.localhost).connect_timeout(Duration::from_secs(20)).read_timeout(Duration::from_secs(60));
        let now = watch::Sender::new(if how.is_some() { Update::Idle } else { Update::Unsupported });
        Updater { how, http: http.build().expect("TLS"), feed: format!("{api}/api/desktop/update"), dir: data_dir.join("updates"), now, file: watch::Sender::default() }
    }

    pub fn now(&self) -> watch::Receiver<Update> {
        self.now.subscribe()
    }

    /// Whether another version is ready now that wasn't.
    async fn check(&self) -> Option<String> {
        let how = self.how.as_ref()?;
        let free = self.now.send_if_modified(|now| {
            let free = !matches!(now, Update::Checking | Update::Downloading { .. } | Update::Ready { .. });
            if free {
                *now = Update::Checking;
            }
            free
        });
        if !free {
            return None;
        }
        let (now, version) = match self.fetch(how).await {
            Ok(Some((version, file))) => {
                self.file.send_replace(Some(file));
                (Update::Ready { version: version.clone() }, Some(version))
            }
            Ok(None) => (Update::UpToDate, None),
            Err(e) => {
                eprintln!("[update] {e}");
                (Update::Error, None)
            }
        };
        self.now.send_replace(now);
        version
    }

    async fn fetch(&self, how: &HowInstalled) -> Result<Option<(String, PathBuf)>, Box<dyn std::error::Error + Send + Sync>> {
        let feed = self.http.get(format!("{}/{}", self.feed, how.feed())).timeout(Duration::from_secs(20)).send().await?.error_for_status()?.text().await?;
        let release = read_feed(&feed, &how.ending()).ok_or("nothing for this installation in the feed")?;
        if !is_newer(&release.version, env!("CARGO_PKG_VERSION")) {
            let _ = tokio::fs::remove_dir_all(&self.dir).await; // the one that is installed now
            return Ok(None);
        }
        let file = self.dir.join(&release.file);
        // Downloaded already, the last time it was open.
        if !matches!(hash(&file).await, Ok(hash) if hash == release.sha512) {
            let _ = tokio::fs::remove_dir_all(&self.dir).await;
            tokio::fs::create_dir_all(&self.dir).await?;
            self.download(&release, &file).await?;
        }
        Ok(Some((release.version, file)))
    }

    async fn download(&self, release: &Release, file: &Path) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let show = |percent| self.now.send_replace(Update::Downloading { version: release.version.clone(), percent });
        show(0);
        if release.size > MAX_BYTES {
            return Err("too big".into());
        }
        let mut body = self.http.get(format!("{}/{}", self.feed, release.file)).send().await?.error_for_status()?.bytes_stream();
        let part = file.with_extension("part");
        let mut out = tokio::fs::File::create(&part).await?;
        let (mut hash, mut got, mut shown) = (Sha512::new(), 0, 0);
        while let Some(piece) = body.next().await {
            let piece = piece?;
            got += piece.len() as u64;
            if got > release.size {
                return Err("longer than the feed says".into());
            }
            hash.update(&piece);
            out.write_all(&piece).await?;
            let percent = (got * 100 / release.size) as u8;
            if percent != shown {
                shown = percent;
                show(percent);
            }
        }
        out.sync_all().await?;
        drop(out);
        if hash.finalize().as_slice() != release.sha512 {
            return Err("not the file the feed announces".into());
        }
        Ok(tokio::fs::rename(part, file).await?)
    }

    /// Starts installing what is ready; the app has to close right after. False if there is nothing.
    pub fn install(&self, open_again: bool) -> io::Result<bool> {
        let Some(file) = self.file.borrow().clone() else { return Ok(false) };
        match self.how.as_ref() {
            None => return Ok(false),
            // What electron-updater passes it: it waits for the app to close.
            Some(HowInstalled::Windows) => {
                let mut run = Command::new(&file);
                run.arg("--updated");
                run.arg(if open_again { "--force-run" } else { "/S" }).spawn()?;
            }
            Some(HowInstalled::AppImage(image)) => {
                // The one open keeps its own file until it closes.
                let new = image.with_extension("new");
                std::fs::copy(&file, &new)?;
                #[cfg(unix)]
                std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
                std::fs::rename(&new, image)?;
                if open_again {
                    after_closing("exec \"$1\"", &[image])?;
                }
            }
            Some(HowInstalled::Package(kind)) => {
                let install = match kind.as_str() {
                    "deb" => "dpkg -i \"$1\" || apt-get install -f -y",
                    "rpm" => {
                        "if command -v zypper >/dev/null; then zypper --non-interactive --no-refresh install --allow-unsigned-rpm -f \"$1\"; elif command -v dnf >/dev/null; then dnf install --nogpgcheck -y \"$1\"; else rpm -Uvh --replacepkgs --replacefiles --nodeps \"$1\"; fi"
                    }
                    _ => "pacman -U --noconfirm \"$1\"",
                };
                // The system asks for the password itself.
                let mut then = format!("pkexec /bin/sh -c '{install}' sh \"$1\"");
                if open_again {
                    then += "; exec \"$2\"";
                }
                after_closing(&then, &[&file, &std::env::current_exe()?])?;
            }
        }
        self.file.send_replace(None);
        Ok(true)
    }
}

/// A script that waits for this program to end.
fn after_closing(then: &str, args: &[&Path]) -> io::Result<()> {
    let wait = format!("pid=$1; shift; while kill -0 $pid 2>/dev/null; do sleep 0.2; done; {then}");
    Command::new("/bin/sh").args(["-c", &wait, "sh", &std::process::id().to_string()]).args(args).spawn().map(drop)
}

async fn hash(file: &Path) -> io::Result<Vec<u8>> {
    let mut file = tokio::fs::File::open(file).await?;
    let (mut hash, mut piece) = (Sha512::new(), vec![0; 1 << 16]);
    loop {
        match file.read(&mut piece).await? {
            0 => return Ok(hash.finalize().to_vec()),
            n => hash.update(&piece[..n]),
        }
    }
}

impl Studio {
    pub(crate) async fn follow_updates(self) {
        let mut now = self.updater().now();
        let ticks = self.clone();
        tokio::spawn(async move {
            while now.changed().await.is_ok() {
                ticks.tick();
            }
        });
        let mut wait = FIRST_CHECK;
        loop {
            sleep(wait).await;
            wait = EVERY;
            // Never downloads while they are live; the check after the stream does.
            if self.state().prefs.auto_update && !self.state().obs.live() {
                self.check_update().await;
            }
        }
    }

    pub async fn check_update(&self) {
        if let Some(version) = self.updater().check().await {
            self.update_ready(&version);
        }
    }

    /// For when the app closes. False: nothing to install, or it couldn't.
    pub fn install_update(&self, open_again: bool) -> bool {
        self.updater().install(open_again).unwrap_or_else(|e| {
            eprintln!("[update] {e}");
            false
        })
    }
}

impl Note {
    /// As its page: a click restarts into the new version.
    pub const UPDATE: &str = "update";
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, response::Redirect, routing::get};
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    #[tokio::test]
    async fn downloads_checks_and_replaces_the_appimage() {
        const NEW: &str = "the new app";
        let feed = |sha: &[u8], version: &str| {
            let sha = STANDARD.encode(sha);
            format!("version: {version}\nfiles:\n  - url: T.AppImage\n    sha512: {sha}\n    size: {}\n", NEW.len())
        };
        let good = Sha512::digest(NEW);
        // The feed never offers a beta: one of those finds the release before it.
        let same = Some(env!("CARGO_PKG_VERSION")).filter(|v| !v.contains('-')).unwrap_or("1.1.0");
        let routes = [("good", feed(&good, "99.0.0")), ("bad", feed(&[0; 64], "99.0.0")), ("same", feed(&good, same))];
        let mut app = Router::new().route("/elsewhere", get(async || NEW));
        for (name, yml) in routes {
            app = app
                .route(&format!("/{name}/api/desktop/update/latest-linux.yml"), get(async move || yml))
                .route(&format!("/{name}/api/desktop/update/T.AppImage"), get(async || Redirect::temporary("/elsewhere")));
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let dir = std::env::temp_dir().join(format!("trigglow-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("App.AppImage");
        std::fs::write(&image, "the old app").unwrap();
        let updater = |name: &str| {
            let how = HowInstalled::AppImage(image.clone());
            Updater::new(Some(how), &format!("{origin}/{name}"), &dir, Trust { dev: false, localhost: true })
        };
        for (name, ends) in [("same", Update::UpToDate), ("bad", Update::Error), ("nowhere", Update::Error)] {
            let u = updater(name);
            assert_eq!((u.check().await, u.now().borrow().clone()), (None, ends), "{name}");
            assert!(!u.install(false).unwrap());
        }
        let u = updater("good");
        assert_eq!(u.check().await.as_deref(), Some("99.0.0"));
        assert_eq!(u.check().await, None, "said once");
        assert_eq!(std::fs::read_to_string(&image).unwrap(), "the old app");
        assert!(u.install(false).unwrap());
        assert_eq!(std::fs::read_to_string(&image).unwrap(), NEW);
        assert!(!u.install(false).unwrap(), "installed once");
        let _ = std::fs::remove_dir_all(dir);
    }
}
