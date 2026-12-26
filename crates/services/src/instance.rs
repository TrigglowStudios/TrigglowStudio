//! One app at a time: a second launch hands its arguments to the one that is open, and ends.
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Far more than a few paths.
const MAX: u64 = 256 * 1024;

/// None: another one is open and has the arguments now. Otherwise, the arguments of the launches to come.
pub async fn only_one(data_dir: &Path, args: &[String]) -> Option<UnboundedReceiver<Vec<String>>> {
    let said = serde_json::to_vec(args).ok()?;
    for _ in 0..20 {
        if let Some(mut other) = sys::connect(data_dir).await {
            let _ = other.write_all(&said).await;
            let _ = other.shutdown().await;
            // Read before it is let go of: a Windows pipe drops what nobody read.
            let _ = other.read(&mut [0; 1]).await;
            return None;
        }
        let (sent, inbox) = unbounded_channel();
        if sys::listen(data_dir, sent) {
            return Some(inbox);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await; // both started at once
    }
    Some(unbounded_channel().1) // better two than none
}

async fn hear(mut from: impl AsyncReadExt + AsyncWriteExt + Unpin, to: &UnboundedSender<Vec<String>>) {
    let mut said = Vec::new();
    let mut part = [0; 4096];
    // The end of it is the end of the JSON: a pipe has no other way to say so.
    while said.len() < MAX as usize {
        match from.read(&mut part).await {
            Ok(n) if n > 0 => said.extend_from_slice(&part[..n]),
            _ => return,
        }
        if let Ok(args) = serde_json::from_slice(&said) {
            let _ = to.send(args);
            let _ = from.write_all(b"1").await;
            return;
        }
    }
}

#[cfg(unix)]
mod sys {
    use super::*;
    use std::path::PathBuf;
    use tokio::net::{UnixListener, UnixStream};

    fn socket(dir: &Path) -> PathBuf {
        dir.join("open.sock")
    }
    pub async fn connect(dir: &Path) -> Option<UnixStream> {
        UnixStream::connect(socket(dir)).await.ok()
    }
    pub fn listen(dir: &Path, to: UnboundedSender<Vec<String>>) -> bool {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::remove_file(socket(dir)); // nobody answers there: left by one that was killed
        let Ok(listener) = UnixListener::bind(socket(dir)) else { return false };
        tokio::spawn(async move {
            while let Ok((from, _)) = listener.accept().await {
                hear(from, &to).await;
            }
        });
        true
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use sha2::{Digest, Sha256};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, ServerOptions};
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

    /// Its folder is this Windows user's and this server's own.
    fn name(dir: &Path) -> String {
        let hash = Sha256::digest(dir.to_string_lossy().to_lowercase().as_bytes());
        format!(r"\\.\pipe\trigglow-studio-{}", hash[..8].iter().map(|b| format!("{b:02x}")).collect::<String>())
    }
    pub async fn connect(dir: &Path) -> Option<NamedPipeClient> {
        let pipe = ClientOptions::new().open(name(dir)).ok()?;
        // Only the program the user has just opened may bring a window to the front: it lends that to the other one.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        Some(pipe)
    }
    pub fn listen(dir: &Path, to: UnboundedSender<Vec<String>>) -> bool {
        let name = name(dir);
        let Ok(mut pipe) = ServerOptions::new().first_pipe_instance(true).create(&name) else { return false };
        tokio::spawn(async move {
            while pipe.connect().await.is_ok() {
                let Ok(next) = ServerOptions::new().create(&name) else { return };
                hear(std::mem::replace(&mut pipe, next), &to).await;
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_second_launch_hands_over_and_ends() {
        let dir = std::env::temp_dir().join(format!("trigglow-instance-{}", std::process::id()));
        let args = |a: &str| vec!["app".to_owned(), a.to_owned()];
        let mut first = only_one(&dir, &args("one")).await.unwrap();
        for a in ["two — ñ.overlaytrigglow", "three"] {
            assert!(only_one(&dir, &args(a)).await.is_none());
            assert_eq!(first.recv().await, Some(args(a)));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
