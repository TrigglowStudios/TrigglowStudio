//! A window inside ours for the engine to draw in, over what GPUI draws there. The mouse goes through it.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// In physical pixels.
pub type Place = (i32, i32, u32, u32);

pub struct Pane {
    child: sys::Child,
    at: Place,
    shown: bool,
}

impl Pane {
    pub fn new(window: &gpui::Window) -> Option<Pane> {
        let parent = HasWindowHandle::window_handle(window).ok()?.as_raw();
        Some(Pane { child: sys::Child::new(parent)?, at: (0, 0, 0, 0), shown: false })
    }
    /// As the engine wants it.
    pub fn id(&self) -> u64 {
        self.child.id()
    }
    pub fn size(&self) -> (u32, u32) {
        (self.at.2, self.at.3)
    }
    /// None hides it. Whether its size changed.
    pub fn place(&mut self, to: Option<Place>) -> bool {
        let to = to.filter(|p| p.2 > 0 && p.3 > 0);
        let resized = to.is_some_and(|p| (p.2, p.3) != self.size());
        if let Some(p) = to.filter(|p| *p != self.at) {
            self.child.place(p);
            self.at = p;
        }
        if to.is_some() != self.shown {
            self.shown = to.is_some();
            self.child.show(self.shown);
        }
        resized
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt, CreateWindowAux, WindowClass};
    use x11rb::rust_connection::RustConnection;

    /// It lives as long as its connection.
    pub struct Child(RustConnection, u32);
    impl Child {
        /// Listening to nothing, so what happens in it reaches the window behind.
        pub fn new(parent: RawWindowHandle) -> Option<Child> {
            let RawWindowHandle::Xcb(parent) = parent else { return None };
            let (x, _) = x11rb::connect(None).ok()?;
            let id = x.generate_id().ok()?;
            x.create_window(0, id, parent.window.get(), 0, 0, 16, 16, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new().background_pixel(0)).ok()?.check().ok()?;
            Some(Child(x, id))
        }
        pub fn id(&self) -> u64 {
            self.1.into()
        }
        pub fn place(&self, (x, y, w, h): Place) {
            let _ = self.0.configure_window(self.1, &ConfigureWindowAux::new().x(x).y(y).width(w).height(h));
            let _ = self.0.sync();
        }
        pub fn show(&self, on: bool) {
            let _ = if on { self.0.map_window(self.1) } else { self.0.unmap_window(self.1) };
            let _ = self.0.sync();
        }
    }
    trait Sync {
        fn sync(&self) -> Option<()>;
    }
    impl Sync for RustConnection {
        fn sync(&self) -> Option<()> {
            self.get_input_focus().ok()?.reply().ok().map(|_| ())
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    pub struct Child(HWND);
    impl Child {
        /// A static control lets the mouse through to the window behind.
        pub fn new(parent: RawWindowHandle) -> Option<Child> {
            let RawWindowHandle::Win32(parent) = parent else { return None };
            let parent = HWND(parent.hwnd.get() as _);
            unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_CHILD | WS_CLIPSIBLINGS, 0, 0, 16, 16, Some(parent), None, None, None) }.ok().map(Child)
        }
        pub fn id(&self) -> u64 {
            self.0.0 as u64
        }
        pub fn place(&self, (x, y, w, h): Place) {
            let _ = unsafe { SetWindowPos(self.0, Some(HWND_TOP), x, y, w as i32, h as i32, SWP_NOACTIVATE) };
        }
        pub fn show(&self, on: bool) {
            let _ = unsafe { ShowWindow(self.0, if on { SW_SHOWNA } else { SW_HIDE }) };
        }
    }
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    use super::*;
    pub struct Child;
    impl Child {
        pub fn new(_: RawWindowHandle) -> Option<Child> {
            None
        }
        pub fn id(&self) -> u64 {
            0
        }
        pub fn place(&self, _: Place) {}
        pub fn show(&self, _: bool) {}
    }
}
