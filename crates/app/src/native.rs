//! Hiding the window and bringing it back, which GPUI leaves to each system.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn handle(window: &gpui::Window) -> Option<RawWindowHandle> {
    HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw())
}

pub fn hide(window: &gpui::Window) {
    if let Some(h) = handle(window) {
        sys::show(h, false);
    }
}

/// In front of everything, wherever it was.
pub fn show(window: &gpui::Window) {
    if let Some(h) = handle(window) {
        sys::show(h, true);
    }
    window.activate_window();
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, EventMask, UnmapNotifyEvent};

    pub fn show(h: RawWindowHandle, on: bool) {
        let RawWindowHandle::Xcb(h) = h else { return };
        if let Err(e) = map(h.window.get(), on) {
            eprintln!("[window] {e}");
        }
    }

    fn map(window: u32, on: bool) -> Result<(), Box<dyn std::error::Error>> {
        let (x, screen) = x11rb::connect(None)?;
        if on {
            x.map_window(window)?.check()?;
        } else {
            x.unmap_window(window)?.check()?;
            // Also said to the window manager, or it would keep it as minimized (ICCCM 4.1.4).
            let root = x.setup().roots[screen].root;
            let gone = UnmapNotifyEvent { response_type: x11rb::protocol::xproto::UNMAP_NOTIFY_EVENT, sequence: 0, event: root, window, from_configure: false };
            x.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, gone)?.check()?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};

    pub fn show(h: RawWindowHandle, on: bool) {
        let RawWindowHandle::Win32(h) = h else { return };
        let _ = unsafe { ShowWindow(HWND(h.hwnd.get() as _), if on { SW_SHOW } else { SW_HIDE }) };
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    use super::*;
    pub fn show(_: RawWindowHandle, _: bool) {}
}
