//! Opening with the system, hidden in the tray.

#[cfg(windows)]
mod sys {
    use windows_registry::CURRENT_USER;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Trigglow Studio";

    pub fn on() -> bool {
        CURRENT_USER.open(RUN).is_ok_and(|k| k.get_string(NAME).is_ok())
    }
    pub fn set(on: bool) -> Result<(), String> {
        let key = CURRENT_USER.create(RUN).map_err(|e| e.to_string())?;
        if !on {
            let _ = key.remove_value(NAME); // it may not be there
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        key.set_string(NAME, format!("\"{}\" --hidden", exe.display())).map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
mod sys {
    use std::path::PathBuf;

    fn file() -> PathBuf {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        var("XDG_CONFIG_HOME").unwrap_or_else(|| var("HOME").unwrap_or_default().join(".config")).join("autostart/trigglow.desktop")
    }
    pub fn on() -> bool {
        file().exists()
    }
    pub fn set(on: bool) -> Result<(), String> {
        let file = file();
        if !on {
            return if file.exists() { std::fs::remove_file(file).map_err(|e| e.to_string()) } else { Ok(()) };
        }
        // The AppImage mounts itself somewhere new every time: its own file is what stays.
        let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok()).ok_or("no path")?;
        std::fs::create_dir_all(file.parent().unwrap()).and_then(|()| std::fs::write(&file, super::entry(&exe.to_string_lossy()))).map_err(|e| e.to_string())
    }
}

pub fn autostarts() -> bool {
    sys::on()
}
pub fn set_autostart(on: bool) {
    if let Err(e) = sys::set(on) {
        eprintln!("[autostart] {e}");
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn entry(exe: &str) -> String {
    // The quoting rules of Exec.
    let exe: String = exe.chars().flat_map(|c| "\"`$\\".contains(c).then_some('\\').into_iter().chain([c])).collect();
    format!("[Desktop Entry]\nType=Application\nName=Trigglow Studio\nExec=\"{exe}\" --hidden\nIcon=trigglow\nX-GNOME-Autostart-enabled=true\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_path_is_quoted_as_a_desktop_file_wants() {
        assert!(super::entry("/opt/My $App/x").contains("\nExec=\"/opt/My \\$App/x\" --hidden\n"));
    }
}
