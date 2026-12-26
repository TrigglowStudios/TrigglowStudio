//! What the system is asked for while broadcasting: keys held down, and how it treats the app.

/// Reads the keyboard without taking keys away from the game.
pub struct Held(sys::Keyboard);
impl Held {
    pub fn new() -> Option<Held> {
        sys::Keyboard::new().map(Held)
    }
    /// Whether that shortcut is down now. None: it can't be told here.
    pub fn down(&self, accelerator: &str) -> Option<bool> {
        self.0.down(accelerator)
    }
}
pub use sys::{set_ducking, set_priority};

#[cfg(windows)]
mod sys {
    use studio_core::hotkey::vk_codes;
    use windows::Win32::Media::Audio::{IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::core::Interface;

    pub struct Keyboard;
    impl Keyboard {
        pub fn new() -> Option<Keyboard> {
            Some(Keyboard)
        }
        pub fn down(&self, accelerator: &str) -> Option<bool> {
            Some(vk_codes(accelerator)?.into_iter().all(|k| unsafe { GetAsyncKeyState(k.into()) } < 0))
        }
    }

    /// One of the settings' `PRIORITIES`.
    pub fn set_priority(name: &str) {
        let class = match name {
            "High" => HIGH_PRIORITY_CLASS,
            "AboveNormal" => ABOVE_NORMAL_PRIORITY_CLASS,
            "BelowNormal" => BELOW_NORMAL_PRIORITY_CLASS,
            "Idle" => IDLE_PRIORITY_CLASS,
            _ => NORMAL_PRIORITY_CLASS,
        };
        if let Err(e) = unsafe { SetPriorityClass(GetCurrentProcess(), class) } {
            eprintln!("[system] priority: {e}");
        }
    }
    /// Whether Windows may turn this app down during a call.
    pub fn set_ducking(on: bool) {
        let set = || unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let sessions: IAudioSessionManager2 = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
            sessions.GetAudioSessionControl(None, 0)?.cast::<IAudioSessionControl2>()?.SetDuckingPreference(!on)
        };
        if let Err(e) = set() {
            eprintln!("[system] ducking: {e}");
        }
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    pub struct Keyboard {
        x: RustConnection,
        /// The symbols of each key, from the first one.
        symbols: Vec<Vec<u32>>,
        first: u8,
    }
    impl Keyboard {
        pub fn new() -> Option<Keyboard> {
            let (x, _) = x11rb::connect(None).ok()?;
            let (first, last) = (x.setup().min_keycode, x.setup().max_keycode);
            let map = x.get_keyboard_mapping(first, last - first + 1).ok()?.reply().ok()?;
            let symbols = map.keysyms.chunks(map.keysyms_per_keycode.max(1).into()).map(<[u32]>::to_vec).collect();
            Some(Keyboard { x, symbols, first })
        }
        pub fn down(&self, accelerator: &str) -> Option<bool> {
            let pressed = self.x.query_keymap().ok()?.reply().ok()?.keys;
            let mut all = true;
            for part in accelerator.split('+') {
                let wanted = symbols(part)?;
                all &= self.symbols.iter().enumerate().any(|(i, s)| {
                    let code = usize::from(self.first) + i;
                    pressed[code / 8] & (1 << (code % 8)) != 0 && s.iter().any(|s| wanted.contains(s))
                });
            }
            Some(all)
        }
    }
    /// Any of the keys that part can be. X doesn't tell the mouse's side buttons.
    fn symbols(part: &str) -> Option<Vec<u32>> {
        Some(match part {
            "CommandOrControl" => vec![0xffe3, 0xffe4],
            "Shift" => vec![0xffe1, 0xffe2],
            "Alt" => vec![0xffe9, 0xffea],
            "Up" => vec![0xff52],
            "Down" => vec![0xff54],
            "Left" => vec![0xff51],
            "Right" => vec![0xff53],
            "Space" => vec![0x20],
            "Tab" => vec![0xff09],
            "Enter" => vec![0xff0d],
            "Home" => vec![0xff50],
            "End" => vec![0xff57],
            "PageUp" => vec![0xff55],
            "PageDown" => vec![0xff56],
            "Insert" => vec![0xff63],
            "Delete" => vec![0xffff],
            "Minus" => vec![0x2d],
            "Equal" | "Plus" => vec![0x3d, 0x2b],
            "CapsLock" => vec![0xffe5],
            _ => match (part.as_bytes(), part.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())) {
                ([c], _) => vec![c.to_ascii_lowercase().into(), (*c).into()],
                (_, Some(n)) => vec![0xffbd + n],
                _ => return None,
            },
        })
    }
    pub fn set_priority(_: &str) {}
    pub fn set_ducking(_: bool) {}
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    pub struct Keyboard;
    impl Keyboard {
        pub fn new() -> Option<Keyboard> {
            None
        }
        pub fn down(&self, _: &str) -> Option<bool> {
            None
        }
    }
    pub fn set_priority(_: &str) {}
    pub fn set_ducking(_: bool) {}
}
