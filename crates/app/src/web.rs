//! The panel: Trigglow's own web, in the system's web view, as a window inside ours; and the pages next to the editor.
//! They are always drawn over what GPUI draws. Where a page of the panel frames a screen of ours, the panel's window has a
//! hole of that shape ([`Hole`]), and the screen is seen, and touched, through it.
use crate::frames::{self, Frames};
use futures_util::StreamExt;
use futures_util::stream::Stream;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::cell::{Cell, RefCell, RefMut};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use studio_core::nav::{Nav, classify};
use studio_core::trust::{Trust, dock_kind_of, origins_of};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use wry::cookie::{Cookie, SameSite};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

#[derive(Clone)]
pub struct Place {
    pub web: String,
    pub api: String,
    pub trust: Trust,
    pub profile: Profile,
    /// Of the pages that aren't ours: they never see our session.
    pub strangers: Profile,
    pub frames: Arc<Frames>,
}

/// Cookies and the rest, shared by all the pages that use it.
#[derive(Clone)]
pub struct Profile(PathBuf, Rc<RefCell<Option<WebContext>>>, Rc<Cell<bool>>);
impl Profile {
    pub fn new(folder: PathBuf) -> Profile {
        Profile(folder, Rc::default(), Rc::default())
    }
    /// Opened with its first page: the system's web view has to be ready.
    fn open(&self) -> RefMut<'_, WebContext> {
        RefMut::map(self.1.borrow_mut(), |c| c.get_or_insert_with(|| WebContext::new(Some(self.0.clone()))))
    }
}

/// Where a page may go by itself.
#[derive(Clone)]
enum Rule {
    Panel(Trust),
    /// Only the docks of the web at that address.
    Dock(String),
    Anywhere,
}
impl Rule {
    fn judge(&self, url: &str) -> Nav {
        let web = url.starts_with("https://") || url.starts_with("http://");
        match self {
            Rule::Panel(trust) => classify(url, *trust),
            Rule::Dock(site) if dock_kind_of(url).is_some() && origins_of(site).iter().any(|o| url.strip_prefix(o).is_some_and(|path| path.starts_with('/'))) => Nav::Allow,
            Rule::Anywhere if web => Nav::Allow,
            _ if web => Nav::External,
            _ => Nav::Ignore,
        }
    }
}

/// What the panel wants from the app.
#[derive(Clone, Debug)]
pub enum Ask {
    /// It went to an address that isn't the panel's.
    Nav(Nav, String),
    /// It saved the profile: the language may be another.
    Profile,
    /// Where it frames a screen of ours; None: nowhere.
    Hole(Option<Hole>),
}

/// The screens of the app that are inside a page of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Editor,
    Settings,
}

/// The frame of one of our screens, in the page's own pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub screen: Screen,
    /// All of it, and what isn't scrolled out: x, y, width and height.
    pub at: [f32; 4],
    pub seen: [f32; 4],
    /// What the page shows over it: a menu, a dialog.
    pub over: Vec<[f32; 4]>,
    /// The page's colour behind it.
    pub back: u32,
    /// How wide the page is.
    pub wide: f32,
}
impl Hole {
    fn read(m: &serde_json::Value) -> Option<Hole> {
        let n = |v: &serde_json::Value| v.as_f64().map(|n| n as f32).filter(|n| n.is_finite() && n.abs() < 1e5);
        let rect = |v: &serde_json::Value| Some([n(&v[0])?, n(&v[1])?, n(&v[2])?.max(0.), n(&v[3])?.max(0.)]);
        let screen = match m["screen"].as_str()? {
            "studio" => Screen::Editor,
            "settings" => Screen::Settings,
            _ => return None,
        };
        let back = (0..3).try_fold(0, |all, i| Some(all << 8 | u32::try_from(m["back"][i].as_u64()?).ok()?.min(255)))?;
        let over = m["over"].as_array()?.iter().filter_map(rect).collect();
        Some(Hole { screen, at: rect(&m["at"])?, seen: rect(&m["seen"])?, over, back, wide: n(&m["wide"]).filter(|w| *w > 0.)? })
    }
}

/// A page next to the editor.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    OurDock,
    /// One of the panel's, by itself.
    Panel,
    /// Any other the streamer added.
    Another,
}

pub type Rect = (i32, i32, u32, u32);

pub struct Panel {
    view: WebView,
    // Keeps the profile's folder open.
    _profile: Profile,
    api: String,
    at: Rect,
    shown: bool,
    cut: Cut,
    zoom: f64,
}

/// What of the panel's window isn't there, in its own physical pixels: the holes, and what is over them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    pub holes: Vec<Rect>,
    pub over: Vec<Rect>,
}

struct Parent(RawWindowHandle);
impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

/// The page moves without loading (its router) and saves the profile by itself; both are said from inside.
const SCRIPT: &str = r#"(() => {
  if (window !== top) return;
  const say = (m) => window.ipc.postMessage(JSON.stringify(m));
  for (const name of ['pushState', 'replaceState']) {
    const real = history[name];
    history[name] = function (...a) { const r = real.apply(this, a); say({ at: location.href }); return r; };
  }
  addEventListener('popstate', () => say({ at: location.href }));
  say({ at: location.href });
  const real = window.fetch;
  window.fetch = async function (input, init) {
    const res = await real.apply(this, arguments);
    const method = (init && init.method) || (input && input.method) || 'GET';
    if (res.ok && method.toUpperCase() === 'PATCH' && new URL(res.url).pathname === '/api/profile') say({ profile: true });
    return res;
  };

  // Where the page frames a screen of the app: the app draws it there, seen through a hole in this window.
  let told = '', dirty = true, over = [], looked = 0, asked = 0, tall = 0;
  const box = (el) => { const r = el.getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; };
  const holds = ([x, y, w, h], px, py) => px >= x && py >= y && px <= x + w && py <= y + h;
  // The menus and dialogs over it: whatever is found there that isn't the frame.
  const covers = (frame, [x, y, w, h]) => {
    const found = new Set();
    const nx = Math.ceil(w / 32), ny = Math.ceil(h / 32);
    for (let i = 0; i <= nx; i++) for (let j = 0; j <= ny; j++) {
      const px = Math.min(x + 1 + i * 32, x + w - 2), py = Math.min(y + 1 + j * 32, y + h - 2);
      const hit = document.elementFromPoint(px, py);
      if (!hit || hit.contains(frame)) continue;
      let most = hit;
      for (let el = hit; el && !el.contains(frame); el = el.parentElement)
        if (holds(box(el), px, py) && getComputedStyle(el).pointerEvents !== 'none') most = el;
      found.add(most);
    }
    return [...found].slice(0, 20).map(box);
  };
  const look = () => {
    const frame = [...document.querySelectorAll('iframe')].find((f) => /^\/(studio|settings)\.html/.test(f.src.startsWith(PAGES) ? f.src.slice(PAGES.length) : '') && f.getClientRects().length);
    let hole = null;
    if (frame) {
      const at = box(frame), screen = frame.src.includes('/studio.html') ? 'studio' : 'settings';
      let [l, t, r, b] = [Math.max(at[0], 0), Math.max(at[1], 0), Math.min(at[0] + at[2], innerWidth), Math.min(at[1] + at[3], innerHeight)];
      let back = null;
      for (let el = frame.parentElement; el; el = el.parentElement) {
        const css = getComputedStyle(el);
        const rgba = css.backgroundColor.match(/[\d.]+/g);
        if (!back && css.backgroundColor.startsWith('rgb') && rgba[3] !== '0') back = rgba.slice(0, 3).map(Math.round);
        if (el === document.body || css.overflowY === 'visible') continue;
        const [x, y, w, h] = box(el);
        [l, t, r, b] = [Math.max(l, x), Math.max(t, y), Math.min(r, x + w), Math.min(b, y + h)];
      }
      const seen = [l, t, Math.max(r - l, 0), Math.max(b - t, 0)];
      const now = performance.now();
      if ((dirty && now - looked > 80) || now - looked > 500) {
        [dirty, looked] = [false, now];
        over = seen[2] > 4 && seen[3] > 4 ? covers(frame, seen) : [];
      }
      if (screen === 'settings' && tall && Math.abs(at[3] - tall) >= 1 && now - asked > 100) {
        asked = now;
        frame.contentWindow.postMessage({ type: 'trigglow:app-height', height: tall }, PAGES);
      }
      hole = { screen, at, seen, over, back: back ?? [22, 19, 24], wide: innerWidth };
    }
    const saying = JSON.stringify(hole);
    if (saying !== told) { told = saying; say({ key: KEY, hole }); }
    if (hole) requestAnimationFrame(look); else setTimeout(look, 60);
  };
  new MutationObserver(() => { dirty = true; }).observe(document, { subtree: true, childList: true, attributes: true });
  window.__trigglowApp = {
    height: (h) => { tall = h; },
    scroll: (x, y) => {
      let el = document.querySelector(`iframe[src^="${PAGES}/settings.html"]`);
      while (el && !(el.scrollHeight > el.clientHeight && /auto|scroll/.test(getComputedStyle(el).overflowY))) el = el.parentElement;
      el?.scrollBy({ left: x, top: y, behavior: 'instant' });
    },
  };
  say({ key: KEY, hole: null });
  look();
})();"#;

/// The panel offers the editor when the engine runs.
fn agent(engine: bool) -> String {
    let own = format!("TrigglowDesktop/{}{}", env!("CARGO_PKG_VERSION"), if engine { " TrigglowEngine/1" } else { "" });
    if cfg!(windows) {
        let version = wry::webview_version().unwrap_or_default();
        let major = version.split('.').next().filter(|m| !m.is_empty()).unwrap_or("130");
        format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36 Edg/{major}.0.0.0 {own}")
    } else {
        format!("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15 {own}")
    }
}

impl Panel {
    /// Opens `path` with that session. Never while GPUI is lent (inside a render or an `update`): on Windows the web
    /// view attends the window's messages until it is made.
    pub fn new(handle: RawWindowHandle, place: Place, session: &str, path: &str, engine: bool) -> Result<(Panel, impl Stream<Item = Ask> + use<>), String> {
        let parent = Parent(sys::parent(handle)?);
        let (asks, mut inbox) = unbounded_channel();
        let trust = place.trust;
        let (said, popup) = (asks.clone(), asks.clone());
        let mut context = place.profile.open();
        // Only that script knows it: a page the panel frames can't say where our screens are.
        let key = studio_core::random_hex(16);
        let script = format!("window.__trigglowPages = {:?};\n{}", frames::ORIGIN, SCRIPT.replace("KEY", &format!("{key:?}")).replace("PAGES", "window.__trigglowPages"));
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_user_agent(agent(engine))
            .with_background_color((0x16, 0x13, 0x18, 0xff))
            .with_devtools(cfg!(debug_assertions))
            .with_initialization_script(script)
            .with_ipc_handler(move |req| {
                let Ok(m) = serde_json::from_str::<serde_json::Value>(req.body()) else { return };
                // Any page can talk here: only addresses, judged like any other, and a hint to read the profile again.
                if m["key"] == key.as_str() {
                    let _ = said.send(Ask::Hole(Hole::read(&m["hole"])));
                } else if m["profile"] == true {
                    let _ = said.send(Ask::Profile);
                } else if let Some(at) = m["at"].as_str() {
                    let nav = classify(at, trust);
                    if nav == Nav::SignIn {
                        let _ = said.send(Ask::Nav(nav, at.to_owned()));
                    }
                }
            })
            // Never a window of its own: the browser has it.
            .with_new_window_req_handler(move |url, _| {
                let nav = match classify(&url, trust) {
                    Nav::Link => Nav::Link,
                    _ if url.starts_with("https://") || url.starts_with("http://") => Nav::External,
                    _ => Nav::Ignore,
                };
                let _ = popup.send(Ask::Nav(nav, url));
                NewWindowResponse::Deny
            });
        // In WebKit they are the profile's, not the view's: a second panel already has them.
        let served = place.profile.2.replace(true) && cfg!(target_os = "linux");
        let pages = place.frames.clone();
        let builder = if served { builder } else { builder.with_asynchronous_custom_protocol(frames::SCHEME.into(), move |_, req, responder| pages.serve(req, responder)) };
        let view = sys::build(builder, &parent, Rule::Panel(trust), asks).map_err(|e| e.to_string())?;
        drop(context);
        let mut panel = Panel { view, _profile: place.profile, api: place.api, at: (0, 0, 0, 0), shown: true, cut: Cut::default(), zoom: 1. };
        panel.set_session(Some(session));
        panel.load(&format!("{}{path}", place.web));
        Ok((panel, futures_util::stream::poll_fn(move |cx| inbox.poll_recv(cx)).fuse()))
    }

    /// Ours are on the panel's session. The same care as with [`Panel::new`].
    pub fn beside(handle: RawWindowHandle, place: &Place, url: &str, whose: Whose) -> Result<(Panel, impl Stream<Item = Ask> + use<>), String> {
        let parent = Parent(sys::parent(handle)?);
        let (asks, mut inbox) = unbounded_channel();
        let popup = asks.clone();
        let (profile, rule) = match whose {
            Whose::OurDock => (&place.profile, Rule::Dock(place.web.clone())),
            Whose::Panel => (&place.profile, Rule::Panel(place.trust)),
            Whose::Another => (&place.strangers, Rule::Anywhere),
        };
        let ours = whose != Whose::Another;
        let mut context = profile.open();
        let builder = WebViewBuilder::new_with_web_context(&mut context).with_background_color((0x11, 0x0f, 0x13, 0xff)).with_devtools(cfg!(debug_assertions));
        let builder = if ours { builder.with_user_agent(agent(true)) } else { builder };
        let builder = builder.with_url(url).with_new_window_req_handler(move |url, _| {
            if Rule::Anywhere.judge(&url) == Nav::Allow {
                let _ = popup.send(Ask::Nav(Nav::External, url));
            }
            NewWindowResponse::Deny
        });
        let view = sys::build(builder, &parent, rule, asks).map_err(|e| e.to_string())?;
        drop(context);
        let panel = Panel { view, _profile: profile.clone(), api: place.api.clone(), at: (0, 0, 0, 0), shown: true, cut: Cut::default(), zoom: 1. };
        Ok((panel, futures_util::stream::poll_fn(move |cx| inbox.poll_recv(cx)).fuse()))
    }

    pub fn set_session(&mut self, token: Option<&str>) {
        let Ok(api) = url::Url::parse(&self.api) else { return };
        let value: String = url::form_urlencoded::byte_serialize(token.unwrap_or("").as_bytes()).collect();
        let cookie = Cookie::build(("trigglow_session", value))
            .domain(api.host_str().unwrap_or("").to_owned())
            .path("/")
            .http_only(true)
            .secure(api.scheme() == "https")
            .same_site(SameSite::Lax)
            .max_age(wry::cookie::time::Duration::days(30))
            .build();
        let done = if token.is_some() { self.view.set_cookie(&cookie) } else { self.view.delete_cookie(&cookie) };
        if let Err(e) = done {
            eprintln!("[panel] session: {e}");
        }
    }

    pub fn load(&self, url: &str) {
        let _ = self.view.load_url(url);
    }
    /// The page it is on, without the site.
    pub fn at(&self) -> String {
        let at = self.view.url().ok().and_then(|u| url::Url::parse(&u).ok()).filter(|u| u.path().starts_with("/app"));
        at.map_or_else(|| "/app".into(), |u| u[url::Position::BeforePath..].to_owned())
    }
    pub fn back(&self) {
        let _ = self.view.go_back();
    }
    pub fn forward(&self) {
        let _ = self.view.go_forward();
    }
    pub fn reload(&self) {
        let _ = self.view.reload();
    }

    /// Under the element that keeps its place, in physical pixels.
    pub fn place(&mut self, r: Rect) {
        if self.at != r && r.2 > 0 && r.3 > 0 {
            self.at = r;
            let _ = self.view.set_bounds(wry::Rect { position: PhysicalPosition::new(r.0, r.1).into(), size: PhysicalSize::new(r.2, r.3).into() });
        }
    }
    /// Leaves holes in it. What is over them has to be over the engine's windows too.
    pub fn cut(&mut self, cut: Cut) {
        let raise = !cut.over.is_empty();
        if self.cut != cut {
            sys::cut(&self.view, &cut);
            self.cut = cut;
            self.redraw(); // what was a hole has nothing in it yet
        }
        if raise {
            sys::raise(&self.view);
        }
    }
    pub fn redraw(&self) {
        sys::redraw(&self.view);
    }
    pub fn zoom(&mut self, zoom: f64) {
        if (self.zoom - zoom).abs() > 0.001 {
            self.zoom = zoom;
            let _ = self.view.zoom(zoom);
        }
    }
    /// How tall the settings are, for the page to leave room for them.
    pub fn settings_height(&self, height: f32) {
        let _ = self.view.evaluate_script(&format!("window.__trigglowApp?.height({height})"));
    }
    /// The wheel over the settings moves the page.
    pub fn scroll(&self, x: f32, y: f32) {
        let _ = self.view.evaluate_script(&format!("window.__trigglowApp?.scroll({x}, {y})"));
    }
    pub fn show(&mut self, on: bool) {
        if std::mem::replace(&mut self.shown, on) != on {
            let _ = self.view.set_visible(on);
            self.at = Rect::default(); // GTK forgets the size of what it hides
        }
    }
}

/// Whether it may go there; if not, the app hears about it.
fn allowed(url: &str, rule: &Rule, asks: &UnboundedSender<Ask>) -> bool {
    if url == "about:blank" {
        return true;
    }
    let nav = rule.judge(url);
    if nav != Nav::Allow {
        let _ = asks.send(Ask::Nav(nav, url.to_owned()));
    }
    nav == Nav::Allow
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use gtk::glib::object::Cast;
    use raw_window_handle::XlibWindowHandle;
    use webkit2gtk::{NavigationPolicyDecision, NavigationPolicyDecisionExt, PolicyDecisionExt, PolicyDecisionType, URIRequestExt, WebViewExt};
    use wry::WebViewExtUnix;

    /// The page needs GTK and an Xlib handle; GPUI gives an XCB one of the same window.
    pub fn parent(h: RawWindowHandle) -> Result<RawWindowHandle, String> {
        gtk::init().map_err(|e| e.to_string())?;
        Ok(match h {
            RawWindowHandle::Xcb(h) => RawWindowHandle::Xlib(XlibWindowHandle::new(h.window.get() as _)),
            other => other,
        })
    }

    pub fn build(builder: WebViewBuilder, parent: &Parent, rule: Rule, asks: UnboundedSender<Ask>) -> wry::Result<WebView> {
        let view = builder.build_as_child(parent)?;
        // Here every frame asks, and nothing says which one. A page the panel embeds loads by itself; what leaves the
        // panel is a click.
        view.webview().connect_decide_policy(move |_, decision, kind| {
            if kind != PolicyDecisionType::NavigationAction {
                return false;
            }
            let Some(action) = decision.downcast_ref::<NavigationPolicyDecision>().and_then(|d| d.navigation_action()) else { return false };
            let Some(url) = action.request().and_then(|r| r.uri()) else { return false };
            if url.starts_with(frames::ORIGIN) {
                return false;
            }
            let embedded = !action.clone().is_user_gesture() && rule.judge(&url) == Nav::External;
            if !embedded && !allowed(&url, &rule, &asks) {
                decision.ignore();
                return true;
            }
            false
        });
        Ok(view)
    }

    /// Of the window that the page has inside ours.
    fn window_of(view: &WebView) -> Option<u32> {
        use gtk::prelude::WidgetExt;
        let window = view.webview().toplevel()?.window()?.downcast::<gdkx11::X11Window>().ok()?;
        u32::try_from(window.xid()).ok()
    }
    thread_local! {
        static X: Option<x11rb::rust_connection::RustConnection> = x11rb::connect(None).ok().map(|(x, _)| x);
    }
    pub fn cut(view: &WebView, cut: &Cut) {
        use x11rb::connection::Connection;
        use x11rb::protocol::shape::{ConnectionExt, SK, SO};
        use x11rb::protocol::xproto::{ClipOrdering, Rectangle};
        let rects = |all: &[Rect]| all.iter().map(|r| Rectangle { x: r.0 as i16, y: r.1 as i16, width: r.2 as u16, height: r.3 as u16 }).collect::<Vec<_>>();
        let Some(window) = window_of(view) else { return };
        let all = Rectangle { x: 0, y: 0, width: i16::MAX as u16, height: i16::MAX as u16 };
        X.with(|x| {
            let Some(x) = x else { return };
            for (how, what) in [(SO::SET, vec![all]), (SO::SUBTRACT, rects(&cut.holes)), (SO::UNION, rects(&cut.over))] {
                let _ = x.shape_rectangles(how, SK::BOUNDING, ClipOrdering::UNSORTED, window, 0, 0, &what);
            }
            let _ = x.flush();
        });
    }
    pub fn raise(view: &WebView) {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt, StackMode};
        let Some(window) = window_of(view) else { return };
        X.with(|x| {
            if let Some(x) = x {
                let _ = x.configure_window(window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
                let _ = x.flush();
            }
        });
    }

    /// It doesn't hear that something over it has gone.
    pub fn redraw(view: &WebView) {
        use gtk::prelude::WidgetExt;
        view.webview().queue_draw();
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

#[cfg(not(target_os = "linux"))]
mod sys {
    use super::*;

    pub fn parent(h: RawWindowHandle) -> Result<RawWindowHandle, String> {
        Ok(h)
    }
    pub fn build(builder: WebViewBuilder, parent: &Parent, rule: Rule, asks: UnboundedSender<Ask>) -> wry::Result<WebView> {
        #[cfg(windows)]
        let builder = wry::WebViewBuilderExtWindows::with_https_scheme(builder, true);
        builder.with_navigation_handler(move |url| allowed(&url, &rule, &asks)).build_as_child(parent)
    }

    #[cfg(windows)]
    pub fn cut(view: &WebView, cut: &Cut) {
        use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, RGN_COMBINE_MODE, RGN_DIFF, RGN_OR, SetWindowRgn};
        let window = wry::WebViewExtWindows::hwnd(view);
        unsafe {
            if cut.holes.is_empty() {
                SetWindowRgn(window, None, true);
                return;
            }
            let all = CreateRectRgn(0, 0, i16::MAX.into(), i16::MAX.into());
            let mix = |rects: &[Rect], how: RGN_COMBINE_MODE| {
                for r in rects {
                    let one = CreateRectRgn(r.0, r.1, r.0 + r.2 as i32, r.1 + r.3 as i32);
                    CombineRgn(Some(all), Some(all), Some(one), how);
                    let _ = DeleteObject(one.into());
                }
            };
            mix(&cut.holes, RGN_DIFF);
            mix(&cut.over, RGN_OR);
            SetWindowRgn(window, Some(all), true); // the region is the window's from now on
        }
    }
    #[cfg(windows)]
    pub fn raise(view: &WebView) {
        use windows::Win32::UI::WindowsAndMessaging::{HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
        let _ = unsafe { SetWindowPos(wry::WebViewExtWindows::hwnd(view), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
    pub fn redraw(_: &WebView) {}
    #[cfg(not(windows))]
    pub fn cut(_: &WebView, _: &Cut) {}
    #[cfg(not(windows))]
    pub fn raise(_: &WebView) {}
}
#[cfg(target_os = "linux")]
pub use sys::pump;

#[cfg(test)]
mod tests {
    use super::{Nav, Rule};

    #[test]
    fn a_dock_stays_where_production_sends_it() {
        let production = Rule::Dock("https://trigglow.com".into());
        for ok in ["https://trigglow.com/dock/chat?studio=1&lang=es", "https://www.trigglow.com/dock/activity?studio=1&lang=es"] {
            assert!(production.judge(ok) == Nav::Allow, "{ok}");
        }
        for out in ["https://www.trigglow.com/app", "https://www.trigglow.com.evil.io/dock/chat", "https://dev.trigglow.com/dock/chat"] {
            assert!(production.judge(out) == Nav::External, "{out}");
        }
        assert!(Rule::Dock("https://dev.trigglow.com".into()).judge("https://www.trigglow.com/dock/chat") == Nav::External);
    }
}
