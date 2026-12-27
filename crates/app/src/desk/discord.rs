//! Discord turns its streamer mode on by itself when it sees OBS running, which it knows by the name of the program.
//! While our engine is on there is one with that name: this same program, doing nothing until we are gone.
use std::path::Path;
use std::process::{Child, Command, Stdio};

const STAND_IN: &str = "--stand-in";

/// Whether this one is it: then it only waits.
pub fn stood_in() -> bool {
    let is_it = std::env::args().nth(1).is_some_and(|a| a == STAND_IN);
    if is_it {
        // It ends with who opened it, whatever happens to them.
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    }
    is_it
}

pub struct StandIn(Child);

impl StandIn {
    /// `exe`: this program. `dir`: where to give it the other name.
    pub fn start(exe: &Path, dir: &Path) -> std::io::Result<StandIn> {
        std::fs::create_dir_all(dir)?;
        let named = dir.join(if cfg!(windows) { "obs64.exe" } else { "obs64" });
        // Made afresh: an update may have changed the program. It takes no space, except in another disk.
        let _ = std::fs::remove_file(&named);
        std::fs::hard_link(exe, &named).or_else(|_| std::fs::copy(exe, &named).map(|_| ()))?;
        let child = Command::new(named).arg(STAND_IN).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Ok(StandIn(child))
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn it_is_there_until_dropped() {
    let dir = std::env::temp_dir().join(format!("trigglow-stand-in-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Any program that reads what it is given will do.
    let program = if cfg!(windows) { Path::new(r"C:\Windows\System32\more.com") } else { Path::new("/bin/cat") };
    let exe = dir.join("program");
    std::fs::copy(program, &exe).unwrap();
    let one = StandIn::start(&exe, &dir.join("named")).unwrap();
    assert!(one.0.id() > 0);
    drop(one);
    std::fs::remove_dir_all(dir).unwrap();
}
