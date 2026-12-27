//! The panel: Trigglow's own web, in the system's web view, as a window inside ours; and the pages next to the editor.
//! They are always drawn over what GPUI draws, so nothing of ours may need that space while they show.
use crate::frames::{self, Frames};
use futures_util::StreamExt;
use futures_util::stream::Stream;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::cell::{Cell, RefCell, RefMut};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use studio_core::nav::{Nav, classify};
use studio_core::trust::{Trust, dock_kind_of};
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
            Rule::Dock(site) if url.strip_prefix(site.as_str()).is_some_and(|path| path.starts_with('/')) && dock_kind_of(url).is_some() => Nav::Allow,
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
    /// It is where the app's settings used to be.
    Settings,
    /// It is where the broadcast editor goes.
    Editor,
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

type Rect = (i32, i32, u32, u32);

pub struct Panel {
    view: WebView,
    // Keeps the profile's folder open.
    _profile: Profile,
    api: String,
    at: Rect,
    shown: bool,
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
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_user_agent(agent(engine))
            .with_background_color((0x16, 0x13, 0x18, 0xff))
            .with_devtools(cfg!(debug_assertions))
            .with_initialization_script(format!("window.__trigglowPages = {:?};\n{SCRIPT}", frames::ORIGIN))
            .with_ipc_handler(move |req| {
                let Ok(m) = serde_json::from_str::<serde_json::Value>(req.body()) else { return };
                // Any page can talk here: only addresses, judged like any other, and a hint to read the profile again.
                if m["profile"] == true {
                    let _ = said.send(Ask::Profile);
                } else if let Some(at) = m["at"].as_str() {
                    let nav = classify(at, trust);
                    if nav == Nav::SignIn {
                        let _ = said.send(Ask::Nav(nav, at.to_owned()));
                    } else if nav == Nav::Allow && at.contains("/app/settings?") && at.contains("tab=desktop") {
                        let _ = said.send(Ask::Settings);
                    } else if nav == Nav::Allow && url::Url::parse(at).is_ok_and(|u| u.path() == "/app/studio") {
                        let _ = said.send(Ask::Editor);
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
        let mut panel = Panel { view, _profile: place.profile, api: place.api, at: (0, 0, 0, 0), shown: true };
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
        let panel = Panel { view, _profile: profile.clone(), api: place.api.clone(), at: (0, 0, 0, 0), shown: true };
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
}
#[cfg(target_os = "linux")]
pub use sys::pump;
