//! The window: the title bar and, under it, the screen that is due.
use crate::hotkeys::{CLIP, Hotkeys};
use crate::obs_card::ObsCard;
use crate::onboarding::Onboarding;
use crate::settings::Settings;
use crate::titlebar;
use crate::ui::*;
use crate::web::{Ask, Panel, Place};
use futures_util::StreamExt;
use gpui::prelude::*;
use gpui::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use studio_core::config;
use studio_core::nav::{Nav, classify};
use studio_core::texts::{tr, tr_with};
use studio_services::app::{Event, Note, State, Studio, View};
use tokio::sync::mpsc::UnboundedReceiver;

actions!(shell, [NextField, PreviousField, Escape]);
pub fn bind(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("tab", NextField, None), KeyBinding::new("shift-tab", PreviousField, None), KeyBinding::new("escape", Escape, None)]);
}

pub struct Shell {
    pub studio: Studio,
    pub state: State,
    /// The list that is open, by the name of its select.
    pub menu: Option<&'static str>,
    /// Pressing its own select closes the open list: that press must not open it again.
    pub menu_press: Option<Point<Pixels>>,
    pub obs: ObsCard,
    pub onboarding: Onboarding,
    pub settings: Settings,
    pub hotkeys: Hotkeys,
    place: Place,
    session: Option<String>,
    panel: Rc<RefCell<Option<Panel>>>,
    /// The page to open once the panel is there.
    next_page: Option<String>,
    /// Where each notification leads, by its tag.
    notes: Vec<(SharedString, String)>,
    /// An account is being linked in the browser, since then.
    linking: Option<std::time::Instant>,
}

/// Ticket (3 min) and the platform's own sign-in (10 min), with slack: after that the link can no longer finish.
const LINK_WINDOW: Duration = Duration::from_secs(15 * 60);

pub fn open(studio: Studio, events: UnboundedReceiver<Event>, place: Place, cx: &mut App) {
    let saved = studio.window();
    let on_screen = |w: &config::Window| {
        cx.displays().iter().any(|d| {
            let b = d.bounds();
            let (x, y, r, bottom) = (f32::from(b.left()), f32::from(b.top()), f32::from(b.right()), f32::from(b.bottom()));
            w.x < r - 100. && w.x + w.width > x + 100. && w.y >= y - 10. && w.y < bottom - 100.
        })
    };
    let sized = size(px(saved.map_or(1280., |w| w.width)), px(saved.map_or(820., |w| w.height)));
    let bounds = match saved.filter(on_screen) {
        Some(w) => Bounds::new(point(px(w.x), px(w.y)), sized),
        None => Bounds::centered(None, sized, cx),
    };
    let maximized = saved.is_some_and(|w| w.maximized);
    let options = WindowOptions {
        window_bounds: Some(if maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        titlebar: Some(TitlebarOptions { title: Some("Trigglow Studio".into()), appears_transparent: true, traffic_light_position: None }),
        window_min_size: Some(size(px(900.), px(600.))),
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("com.trigglow.desktop".into()),
        show: !std::env::args().any(|a| a == "--hidden"),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        let shell = cx.new(|cx| Shell::new(studio, events, place, window, cx));
        let closing = shell.downgrade();
        window.on_window_should_close(cx, move |window, cx| closing.update(cx, |s, cx| s.close(window, cx)).is_err());
        shell
    })
    .detach_and_log_err(cx);
}

impl Shell {
    fn new(studio: Studio, mut events: UnboundedReceiver<Event>, place: Place, window: &mut Window, cx: &mut Context<Self>) -> Shell {
        let mut changed = studio.changed();
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while changed.changed().await.is_ok() {
                if this.update(cx, |s, cx| s.refresh(cx)).is_err() {
                    return;
                }
                // The meters of a busy moment are one redraw, not fifty.
                cx.background_executor().timer(Duration::from_millis(30)).await;
            }
        })
        .detach();
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while let Some(event) = events.recv().await {
                if this.update(cx, |s, cx| s.on_event(event, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        #[cfg(target_os = "linux")]
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while let Ok(on) = this.update(cx, |s, _| s.panel.borrow().is_some()) {
                if on {
                    crate::web::pump();
                }
                cx.background_executor().timer(Duration::from_millis(if on { 16 } else { 250 })).await;
            }
        })
        .detach();
        cx.observe_window_activation(window, |s, window, cx| {
            if window.is_window_active() {
                s.check_link(cx);
            }
        })
        .detach();
        let (hotkeys, mut pressed) = Hotkeys::new();
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while let Some(id) = pressed.recv().await {
                if this.update(cx, |s, _| s.on_hotkey(id)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let state = studio.state();
        let (obs, settings) = (ObsCard::new(&state, window, cx), Settings::new(&state, window, cx));
        Shell {
            studio,
            state,
            menu: None,
            menu_press: None,
            obs,
            onboarding: Onboarding::default(),
            settings,
            hotkeys,
            place,
            session: None,
            panel: Rc::default(),
            next_page: None,
            notes: Vec::new(),
            linking: None,
        }
    }

    pub fn t(&self, key: &str) -> SharedString {
        tr(self.state.locale, key).to_owned().into()
    }
    pub fn t_with(&self, key: &str, vars: &[(&str, &str)]) -> SharedString {
        tr_with(self.state.locale, key, vars).into()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.state = self.studio.state();
        if self.state.view == View::Onboarding {
            self.onboarding_follow(cx);
        }
        self.bind_hotkeys();
        cx.notify();
    }

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Open(url) => cx.open_url(&url),
            Event::Notify(note) => self.notify(note, cx),
            Event::Session(token) => {
                if token.is_none()
                    && let Some(mut panel) = self.panel.take()
                {
                    panel.set_session(None);
                }
                self.linking = None;
                self.settings.open = false;
                self.session = token;
            }
        }
        self.refresh(cx);
    }

    fn notify(&mut self, note: Note, cx: &mut Context<Self>) {
        let tag: SharedString = format!("note-{}", self.notes.last().map_or(0, |(tag, _)| tag[5..].parse::<u64>().unwrap_or(0) + 1)).into();
        self.notes.push((tag.clone(), note.path));
        if self.notes.len() > 50 {
            self.notes.remove(0);
        }
        cx.show_system_notification(SystemNotification { tag, title: note.title.into(), body: note.body.into(), actions: Vec::new() });
    }

    pub fn bind_hotkeys(&mut self) {
        self.hotkeys.apply(&self.state.prefs, self.settings.capturing.is_some() || self.state.user.is_none());
    }

    fn on_hotkey(&self, id: u32) {
        match self.hotkeys.action(id) {
            Some(CLIP) => self.clip_now(),
            Some(action) => {
                let studio = self.studio.clone();
                tokio::spawn(async move { studio.control(action).await });
            }
            None => {}
        }
    }

    /// Work of the services, and what to do here once it is done.
    pub fn work<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static, cx: &mut Context<Self>, then: impl FnOnce(&mut Shell, T, &mut Context<Shell>) + 'static) {
        let work = tokio::spawn(work);
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            if let Ok(done) = work.await {
                let _ = this.update(cx, |s, cx| {
                    then(s, done, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- The panel

    pub fn web(&self, f: impl FnOnce(&Panel)) {
        if let Some(panel) = self.panel.borrow().as_ref() {
            f(panel);
        }
    }

    /// A page of the panel, as soon as it shows.
    pub fn open_page(&mut self, path: &str) {
        self.settings.open = false;
        match self.panel.borrow().as_ref() {
            Some(panel) => panel.open(path),
            None => self.next_page = Some(path.to_owned()),
        }
    }

    pub fn reload(&self) {
        if self.panel.borrow().is_some() {
            self.web(Panel::reload);
        } else {
            let studio = self.studio.clone();
            tokio::spawn(async move { studio.retry().await });
        }
    }

    fn ensure_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.borrow().is_some() {
            return;
        }
        let Some(session) = self.session.clone() else { return };
        let page = self.next_page.take().unwrap_or_else(|| "/app".into());
        match Panel::new(window, self.place.clone(), &session, &page) {
            Ok((panel, asks)) => {
                *self.panel.borrow_mut() = Some(panel);
                cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
                    let mut asks = std::pin::pin!(asks);
                    while let Some(ask) = asks.next().await {
                        if this.update(cx, |s, cx| s.on_ask(ask, cx)).is_err() {
                            return;
                        }
                    }
                })
                .detach();
            }
            Err(e) => eprintln!("[panel] {e}"),
        }
    }

    fn on_ask(&mut self, ask: Ask, cx: &mut Context<Self>) {
        match ask {
            Ask::Profile => {
                let studio = self.studio.clone();
                tokio::spawn(async move { studio.refresh_locale(true).await });
            }
            Ask::Nav(Nav::SignIn, _) => self.studio.session_gone(),
            Ask::Nav(Nav::External, url) => cx.open_url(&url),
            Ask::Nav(Nav::Link, url) => {
                let studio = self.studio.clone();
                self.work(async move { studio.browser_link(&url).await }, cx, |s, link, cx| match link {
                    Some(url) => {
                        s.linking = Some(std::time::Instant::now());
                        cx.open_url(&url);
                    }
                    None if s.state.user.is_some() => s.studio.link_failed(),
                    None => {}
                });
            }
            Ask::Nav(..) => {}
        }
    }

    /// Back from the browser: the page where the link would have ended in the app.
    fn check_link(&mut self, cx: &mut Context<Self>) {
        let Some(since) = self.linking else { return };
        if since.elapsed() > LINK_WINDOW {
            self.linking = None;
            return;
        }
        let studio = self.studio.clone();
        self.work(async move { studio.browser_link_result().await }, cx, |s, ended, _| {
            let Some(url) = ended else { return }; // not yet: asked again the next time
            s.linking = None;
            let ours = classify(&url, s.place.trust) == Nav::Allow;
            s.web(|panel| if ours { panel.load(&url) } else { panel.reload() });
        });
    }

    // ---- The window

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (WindowBounds::Windowed(b) | WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b)) = window.window_bounds();
        self.studio.save_window(config::Window {
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
            maximized: window.is_maximized(),
        });
        self.panel.take();
        cx.quit();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let in_panel = self.state.view == View::Panel;
        if in_panel {
            self.ensure_panel(window, cx);
        }
        if let Some(panel) = self.panel.borrow_mut().as_mut() {
            panel.show(in_panel && !self.settings.open);
        }
        let screen = match self.state.view {
            View::Loading => div().into_any_element(),
            View::SignIn => self.signin(cx).into_any_element(),
            View::Onboarding => self.onboarding(cx).into_any_element(),
            View::Panel if self.settings.open => self.settings(window, cx).into_any_element(),
            View::Panel => {
                let panel = self.panel.clone();
                canvas(
                    move |b, window, _| {
                        let k = window.scale_factor();
                        let p = |v: Pixels| (f32::from(v) * k).round();
                        if let Some(panel) = panel.borrow_mut().as_mut() {
                            panel.place((p(b.origin.x) as i32, p(b.origin.y) as i32, p(b.size.width) as u32, p(b.size.height) as u32));
                        }
                    },
                    |_, _, _, _| {},
                )
                .size_full()
                .into_any_element()
            }
        };
        div()
            .key_context("Shell")
            .on_action(cx.listener(|_, _: &NextField, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousField, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|s, _: &Escape, _, cx| {
                if s.settings.capturing.take().is_some() {
                    s.bind_hotkeys();
                } else if s.menu.take().is_none() {
                    s.settings.open = false;
                }
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(INK))
            .text_color(rgb(TEXT))
            .font_family(FONT)
            .text_size(px(15.))
            .child(self.titlebar(window, cx))
            .child(div().w_full().h(window.viewport_size().height - px(titlebar::HEIGHT)).child(screen))
    }
}
