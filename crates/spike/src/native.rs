//! The child windows inside GPUI's: one for the engine's preview, another for the web page.
use crate::obs::Engine;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::{borrow::Cow, ffi::c_void};

type Rect = (i32, i32, u32, u32);

struct Parent(RawWindowHandle);
impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use raw_window_handle::XlibWindowHandle;
    use x11::xlib;

    pub struct Child {
        display: *mut xlib::Display,
        id: u64,
    }
    /// The page needs GTK and an Xlib handle; GPUI gives an XCB one of the same window.
    pub fn parent(h: RawWindowHandle) -> RawWindowHandle {
        gtk::init().expect("gtk");
        match h {
            RawWindowHandle::Xcb(h) => {
                RawWindowHandle::Xlib(XlibWindowHandle::new(h.window.get() as _))
            }
            other => other,
        }
    }
    impl Child {
        pub fn new(parent: RawWindowHandle) -> Child {
            let RawWindowHandle::Xlib(parent) = parent else {
                panic!("needs X11 (or XWayland)")
            };
            unsafe {
                let display = xlib::XOpenDisplay(std::ptr::null());
                assert!(!display.is_null());
                let id = xlib::XCreateSimpleWindow(display, parent.window, 0, 0, 16, 16, 0, 0, 0);
                xlib::XMapWindow(display, id);
                xlib::XSync(display, 0);
                Child { display, id }
            }
        }
        pub fn native(&self) -> *mut c_void {
            self.display.cast()
        }
        pub fn id(&self) -> u64 {
            self.id
        }
        pub fn place(&self, r: Rect) {
            unsafe {
                xlib::XMoveResizeWindow(self.display, self.id, r.0, r.1, r.2, r.3);
                xlib::XSync(self.display, 0);
            }
        }
    }
    /// GTK has its own event loop: it is drained from ours.
    pub fn pump() {
        for _ in 0..50 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

    pub struct Child(HWND);
    pub fn parent(h: RawWindowHandle) -> RawWindowHandle {
        h
    }
    impl Child {
        pub fn new(parent: RawWindowHandle) -> Child {
            let RawWindowHandle::Win32(parent) = parent else {
                unreachable!()
            };
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    null(),
                    WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                    0,
                    0,
                    16,
                    16,
                    parent.hwnd.get() as HWND,
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!hwnd.is_null());
            Child(hwnd)
        }
        pub fn native(&self) -> *mut c_void {
            null_mut()
        }
        pub fn id(&self) -> u64 {
            self.0 as u64
        }
        pub fn place(&self, r: Rect) {
            unsafe {
                SetWindowPos(
                    self.0,
                    HWND_TOP,
                    r.0,
                    r.1,
                    r.2 as i32,
                    r.3 as i32,
                    SWP_NOACTIVATE,
                );
            }
        }
    }
    pub fn pump() {}
}
pub use sys::pump;

pub struct Native {
    preview: sys::Child,
    pub engine: Engine,
    page: wry::WebView,
    at: [Rect; 2],
}

const OVERLAY: &str = "data:text/html,<body style='margin:0;background:transparent;font:700 80px sans-serif;color:white'><div style='background:rgba(220,40,60,.55);border-radius:60px;padding:60px;text-align:center'>overlay web</div>";

impl Native {
    pub fn new(window: &gpui::Window, url: &str) -> Native {
        let parent = sys::parent(
            HasWindowHandle::window_handle(window)
                .expect("window handle")
                .as_raw(),
        );
        let preview = sys::Child::new(parent);
        let page = wry::WebViewBuilder::new()
            .with_url(url)
            .with_user_agent("TrigglowDesktop/2.0")
            .with_custom_protocol("trigglow-app".into(), |_, _| {
                wry::http::Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .body(Cow::Borrowed(PAGE.as_bytes()))
                    .unwrap()
            })
            .build_as_child(&Parent(parent))
            .expect("web view");
        eprintln!("web view {:?}", wry::webview_version());
        let engine = Engine::start(preview.native(), OVERLAY);
        Native {
            preview,
            engine,
            page,
            at: [(0, 0, 0, 0); 2],
        }
    }

    /// Moves a child window under the element that reserves its place (0: preview, 1: page), in physical pixels.
    pub fn place(&mut self, which: usize, r: Rect) {
        if self.at[which] == r || r.2 == 0 || r.3 == 0 {
            return;
        }
        self.at[which] = r;
        if which == 0 {
            self.preview.place(r);
            self.engine
                .show_in(self.preview.id(), self.preview.native(), r.2, r.3);
        } else {
            let bounds = wry::Rect {
                position: wry::dpi::PhysicalPosition::new(r.0, r.1).into(),
                size: wry::dpi::PhysicalSize::new(r.2, r.3).into(),
            };
            self.page.set_bounds(bounds).expect("page bounds");
        }
    }
}

const PAGE: &str = "<body style='margin:0;padding:24px;background:#1a2421;color:#fff;font:16px sans-serif'><h2>Página web</h2><p id=u></p><p>Reloj: <b id=c></b></p><input placeholder='Escribe aquí' style='padding:10px;width:80%'><p id=k></p><script>u.textContent=navigator.userAgent;setInterval(()=>c.textContent=new Date().toLocaleTimeString(),200);document.querySelector('input').oninput=e=>k.textContent='Escrito: '+e.target.value</script>";
