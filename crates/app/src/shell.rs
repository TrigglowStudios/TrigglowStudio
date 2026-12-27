//! The window: the title bar and, under it, the screen that is due.
use crate::desk::output::Rebound;
use crate::desk::{self, Desk};
use crate::hotkeys::{CLIP, Hotkeys, Problem};
use crate::native;
use crate::obs_card::ObsCard;
use crate::onboarding::Onboarding;
use crate::settings::Settings;
use crate::titlebar;
use crate::tray::{Look, Pick, Tray};
use crate::ui::*;
use crate::web::{Ask, Cut, Hole, Panel, Place, Screen};
use futures_util::StreamExt;
use gpui::prelude::*;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use studio_core::config::{self, Engine};
use studio_core::nav::{Nav, classify};
use studio_core::obs_detect::LinkState;
use studio_core::texts::{tr, tr_with};
use studio_services::app::{Event, Note, State, Studio, View};
use studio_services::updater::Update;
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
    pub place: Place,
    session: Option<String>,
    panel: Rc<RefCell<Option<Panel>>>,
    /// It is being made.
    opening: bool,
    window: AnyWindowHandle,
    /// A page of ours in the panel is recording a shortcut.
    capturing_in_page: bool,
    /// The broadcast editor, once its engine has started.
    pub desk: Option<Entity<Desk>>,
    /// Where the panel's page has one of our screens.
    hole: Option<Hole>,
    /// How tall the settings were when the page was told.
    settings_tall: Rc<Cell<f32>>,
    /// Where the open list is: it may come out of the hole.
    pub list_place: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Closed to the tray.
    hidden: bool,
    tray: Tray,
    /// The page to open once the panel is there.
    next_page: Option<String>,
    /// Where each notification leads, by its tag.
    notes: Vec<(SharedString, String)>,
    /// An account is being linked in the browser, since then.
    linking: Option<std::time::Instant>,
}

/// Ticket (3 min) and the platform's own sign-in (10 min), with slack: after that the link can no longer finish.
const LINK_WINDOW: Duration = Duration::from_secs(15 * 60);

pub fn open(studio: Studio, events: UnboundedReceiver<Event>, launches: UnboundedReceiver<Vec<String>>, place: Place, cx: &mut App) {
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
    let hidden = std::env::args().any(|a| a == "--hidden");
    let options = WindowOptions {
        window_bounds: Some(if maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        titlebar: Some(TitlebarOptions { title: Some("Trigglow Studio".into()), appears_transparent: true, traffic_light_position: None }),
        window_min_size: Some(size(px(900.), px(600.))),
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("com.trigglow.desktop".into()),
        show: !hidden,
        focus: !hidden,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        let shell = cx.new(|cx| Shell::new(studio, events, launches, place, window, cx));
        let closing = shell.downgrade();
        window.on_window_should_close(cx, move |window, cx| closing.update(cx, |s, cx| s.close(window, cx)).is_err());
        if hidden {
            shell.update(cx, |s, _| s.hide(window));
        } else {
            window.activate_window();
        }
        shell
    })
    .detach_and_log_err(cx);
}

impl Shell {
    fn new(studio: Studio, mut events: UnboundedReceiver<Event>, mut launches: UnboundedReceiver<Vec<String>>, place: Place, window: &mut Window, cx: &mut Context<Self>) -> Shell {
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
                if this.update(cx, |s, cx| s.on_hotkey(id, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let (tray, mut picks) = Tray::new();
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while let Some(pick) = picks.recv().await {
                if this.update(cx, |s, cx| s.on_tray(pick, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            while let Some(packs) = launches.recv().await {
                let opened = this.update(cx, |s, cx| {
                    s.show(cx);
                    s.studio.open_packs(packs.into_iter().map(Into::into).collect());
                });
                if opened.is_err() {
                    return;
                }
            }
        })
        .detach();
        let this = cx.weak_entity();
        cx.on_system_notification_response(move |clicked, cx| {
            let _ = this.update(cx, |s, cx| {
                let path = s.notes.iter().find(|(tag, _)| *tag == clicked.tag).map(|(_, path)| path.clone());
                if path.as_deref() == Some(Note::UPDATE) {
                    return s.restart_into_update(cx);
                }
                s.show(cx);
                if let Some(path) = path {
                    s.open_page(&path);
                    cx.notify();
                }
            });
        });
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
            opening: false,
            window: window.window_handle(),
            capturing_in_page: false,
            desk: None,
            hole: None,
            settings_tall: Rc::default(),
            list_place: Rc::default(),
            hidden: false,
            tray,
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

    /// The app's own engine is the chosen one: nothing about OBS shows.
    pub fn own_engine(&self) -> bool {
        self.state.offers_engine && self.state.prefs.engine == Engine::Studio
    }

    /// Ours is chosen, or goes on until the app opens again.
    pub fn without_obs(&self) -> bool {
        self.own_engine() || self.desk.is_some()
    }

    /// The engine starts as soon as somebody is in, and goes on until the app closes: some of what OBS is made of can't
    /// start twice.
    fn start_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.is_some() || !self.own_engine() || self.state.user.is_none() {
            return;
        }
        let (studio, locale, web) = (self.studio.clone(), self.state.locale, self.place.clone());
        let desk = cx.new(|cx| Desk::new(studio, locale, web, window, cx));
        cx.subscribe(&desk, |s, _, _: &Rebound, cx| s.bind_hotkeys(cx)).detach();
        cx.subscribe(&desk, |s, _, _: &desk::Settings, cx| s.open_studio_settings(cx)).detach();
        cx.subscribe(&desk, |s, _, ask: &Ask, cx| s.on_ask(ask.clone(), cx)).detach();
        cx.observe(&desk, |s, _, cx| {
            if s.shows(Screen::Settings) {
                cx.notify();
            }
        })
        .detach();
        self.desk = Some(desk);
        self.look_for_scenes(cx);
        self.reopen_panel();
        self.refresh(cx);
    }

    /// The panel is told about the engine when it opens: it offers the editor from then on.
    fn reopen_panel(&mut self) {
        if let Some(panel) = self.panel.take() {
            self.next_page.get_or_insert_with(|| panel.at());
            self.hole = None;
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.state = self.studio.state();
        if let Some(desk) = &self.desk {
            let seconds = self.state.prefs.clip_enabled.then(|| self.state.prefs.clip_seconds.unwrap_or(30));
            desk.update(cx, |d, _| d.keep_replay(seconds));
        } else if self.own_engine() && self.state.user.is_some() {
            self.with_window(cx, Self::start_engine);
        }
        if self.state.view == View::Onboarding {
            self.onboarding_follow(cx);
        }
        self.bind_hotkeys(cx);
        self.tray.show(self.tray_look());
        cx.notify();
    }

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Open(url) => cx.open_url(&url),
            Event::Notify(note) => self.notify(note, cx),
            Event::Settings => self.open_settings(cx),
            Event::Capture(on) => {
                self.capturing_in_page = on;
                if on {
                    // That page may be gone before it says it is done.
                    cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
                        cx.background_executor().timer(Duration::from_secs(20)).await;
                        let _ = this.update(cx, |s, cx| {
                            s.capturing_in_page = false;
                            s.bind_hotkeys(cx);
                        });
                    })
                    .detach();
                }
            }
            Event::Page(path) => {
                self.show(cx);
                self.open_page(&path);
            }
            Event::Session(token) => {
                if token.is_none()
                    && let Some(mut panel) = self.panel.take()
                {
                    panel.set_session(None);
                }
                self.linking = None;
                self.hole = None;
                if let Some(desk) = &self.desk {
                    desk.update(cx, |d, cx| d.signed(cx));
                }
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

    pub fn bind_hotkeys(&mut self, cx: &App) {
        let editor = self.desk.as_ref().map(|d| d.read(cx).hotkeys()).unwrap_or_default();
        self.hotkeys.apply(&self.state.prefs, editor, self.settings.capturing.is_some() || self.capturing_in_page || self.state.user.is_none());
        self.studio.set_clip_key(self.hotkeys.problems.get(CLIP).map(|p| if *p == Problem::InUse { "in_use" } else { "invalid" }));
    }

    fn on_hotkey(&self, id: u32, cx: &mut Context<Self>) {
        match self.hotkeys.action(id) {
            // The editor's have what they are for in their name.
            Some(action) if action.contains(':') => {
                if let Some(desk) = &self.desk {
                    desk.update(cx, |d, cx| d.run_hotkey(action, cx));
                }
            }
            Some(CLIP) => self.clip_now(),
            Some(action) => {
                let (studio, action) = (self.studio.clone(), action.to_owned());
                tokio::spawn(async move { studio.control(&action).await });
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
        match self.panel.borrow().as_ref() {
            Some(panel) => panel.load(&format!("{}{path}", self.place.web)),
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

    fn ensure_panel(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.opening || self.panel.borrow().is_some() {
            return;
        }
        let (Some(session), Ok(handle)) = (self.session.clone(), raw_window_handle::HasWindowHandle::window_handle(window)) else { return };
        let (handle, place) = (handle.as_raw(), self.place.clone());
        let page = self.next_page.take().unwrap_or_else(|| "/app".into());
        let engine = self.desk.is_some();
        self.opening = true;
        cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
            let made = Panel::new(handle, place, &session, &page, engine);
            let asks = this.update(cx, |s, cx| {
                s.opening = false;
                if made.is_ok() {
                    cx.notify();
                }
                match made {
                    // Somebody signed out meanwhile, or in as another: it opens anew.
                    Ok(_) if s.session.as_ref() != Some(&session) => None,
                    // Or the engine started.
                    Ok(_) if s.desk.is_some() != engine => {
                        s.next_page.get_or_insert(page);
                        None
                    }
                    Ok((panel, asks)) => {
                        if let Some(page) = s.next_page.take() {
                            panel.load(&format!("{}{page}", s.place.web));
                        }
                        *s.panel.borrow_mut() = Some(panel);
                        Some(asks)
                    }
                    Err(e) => {
                        eprintln!("[panel] {e}");
                        None
                    }
                }
            });
            let Ok(Some(asks)) = asks else { return };
            let mut asks = std::pin::pin!(asks);
            while let Some(ask) = asks.next().await {
                if this.update(cx, |s, cx| s.on_ask(ask, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn on_ask(&mut self, ask: Ask, cx: &mut Context<Self>) {
        match ask {
            Ask::Profile => {
                let studio = self.studio.clone();
                tokio::spawn(async move { studio.refresh_locale(true).await });
            }
            Ask::Hole(hole) => self.on_hole(hole, cx),
            Ask::Nav(Nav::SignIn, _) => self.studio.session_gone(),
            Ask::Nav(Nav::External, url) => cx.open_url(&url),
            Ask::Nav(Nav::Link, url) => self.link(url, cx),
            Ask::Nav(..) => {}
        }
    }

    /// Whether that is what the panel's page shows.
    pub fn shows(&self, screen: Screen) -> bool {
        self.hole.as_ref().is_some_and(|h| h.screen == screen)
    }
    fn on_hole(&mut self, hole: Option<Hole>, cx: &mut Context<Self>) {
        let was = self.hole.as_ref().map(|h| h.screen);
        let is = hole.as_ref().map(|h| h.screen);
        let covers = |h: &Option<Hole>| h.as_ref().map_or(0, |h| h.over.len());
        let uncovered = covers(&hole) < covers(&self.hole);
        self.hole = hole;
        if uncovered {
            // Once the page has drawn itself without it.
            cx.spawn(async move |this: WeakEntity<Shell>, cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let _ = this.update(cx, |s, cx| s.desk.as_ref().map(|d| d.read(cx).uncovered()));
            })
            .detach();
        }
        if was != is {
            self.menu = None;
            self.settings_tall.set(0.);
            if self.settings.capturing.take().is_some() {
                self.bind_hotkeys(cx);
            }
            match is {
                Some(Screen::Settings) => self.settings_shown(cx),
                Some(Screen::Editor) => self.with_window(cx, |s, window, cx| {
                    if let Some(desk) = &s.desk {
                        desk.update(cx, |d, cx| d.focus(window, cx));
                    }
                }),
                None => {}
            }
        }
        cx.notify();
    }

    /// The panel, and through it the screen of ours that its page has. `room`: what there is under the title bar.
    fn panel_screen(&mut self, room: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let hole = self.hole.clone();
        let wide = f32::from(room.width);
        // The page's pixels to ours.
        let k = hole.as_ref().map_or(1., |h| wide / h.wide);
        let put = |r: [f32; 4]| Bounds::new(point(px(r[0] * k), px(r[1] * k)), size(px(r[2] * k), px(r[3] * k)));
        let seen = hole.as_ref().map(|h| put(h.seen));
        let over: Vec<_> = hole.iter().flat_map(|h| &h.over).map(|r| put(*r)).collect();
        // Narrower than this the page is a phone's, with no menu at its side.
        const DESKTOP: f32 = 1026.;
        let zoom = if self.shows(Screen::Editor) && wide < DESKTOP { wide / DESKTOP } else { 1. };

        self.list_place.set(None);
        let (panel, list) = (self.panel.clone(), self.list_place.clone());
        let page = canvas(
            |_, _, _| {},
            // Once everything has its place, the open list too.
            move |b, (), window, _| {
                let scale = window.scale_factor();
                let n = |v: Pixels| (f32::from(v) * scale).round() as i32;
                let rect = |r: Bounds<Pixels>| (n(r.left()), n(r.top()), (n(r.right()) - n(r.left())).max(0) as u32, (n(r.bottom()) - n(r.top())).max(0) as u32);
                if let Some(panel) = panel.borrow_mut().as_mut() {
                    panel.place(rect(b));
                    panel.zoom(zoom.into());
                    let list = list.get().map(|l| Bounds::new(l.origin - b.origin, l.size));
                    let cut = Cut { holes: seen.into_iter().chain(list.filter(|_| seen.is_some())).map(rect).collect(), over: over.iter().copied().map(rect).collect() };
                    panel.cut(cut);
                }
            },
        )
        .size_full();

        let screen = hole.and_then(|h| {
            let (at, seen) = (put(h.at), put(h.seen));
            let inside = match h.screen {
                Screen::Editor => div().size_full().child(self.desk.clone()?),
                Screen::Settings => {
                    let (panel, told) = (self.panel.clone(), self.settings_tall.clone());
                    let measure = canvas(
                        move |b, _, _| {
                            let tall = (f32::from(b.size.height) / k).ceil();
                            if told.replace(tall) != tall
                                && let Some(panel) = panel.borrow().as_ref()
                            {
                                panel.settings_height(tall);
                            }
                        },
                        |_, _, _, _| {},
                    );
                    div()
                        .w_full()
                        .on_scroll(cx.listener(|s, e: &ScrollEvent, window, _| {
                            let by = e.delta.pixel_delta(window.line_height());
                            s.web(|w| w.scroll(-f32::from(by.x), -f32::from(by.y)));
                        }))
                        .child(self.settings(window, cx))
                        .child(measure.absolute().inset_0())
                }
            };
            let inside = inside.absolute().left(at.left() - seen.left()).top(at.top() - seen.top()).w(at.size.width);
            let inside = if h.screen == Screen::Editor { inside.h(at.size.height) } else { inside };
            Some(
                div()
                    .absolute()
                    .left(seen.left())
                    .top(seen.top())
                    .w(seen.size.width)
                    .h(seen.size.height)
                    .overflow_hidden()
                    .bg(rgb(if h.screen == Screen::Editor { INK } else { h.back }))
                    .child(inside),
            )
        });
        div().relative().size_full().child(page).children(screen)
    }

    /// An account is linked in the system's browser.
    pub fn link(&mut self, url: String, cx: &mut Context<Self>) {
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

    /// Back from the browser: the page where the link would have ended in the app.
    fn check_link(&mut self, cx: &mut Context<Self>) {
        let Some(since) = self.linking else { return };
        if since.elapsed() > LINK_WINDOW {
            self.linking = None;
            return;
        }
        let studio = self.studio.clone();
        self.work(async move { studio.browser_link_result().await }, cx, |s, ended, cx| {
            let Some(url) = ended else { return }; // not yet: asked again the next time
            s.linking = None;
            s.look_at_studio(cx);
            let ours = classify(&url, s.place.trust) == Nav::Allow;
            s.web(|panel| if ours { panel.load(&url) } else { panel.reload() });
        });
    }

    // ---- The window

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // With nowhere to come back from, closing is quitting.
        if self.state.prefs.close_to_tray && self.tray.is_there() {
            self.hide(window);
        } else {
            self.quit(window, cx);
        }
    }

    fn hide(&mut self, window: &mut Window) {
        self.save_window(window);
        self.hidden = true;
        if let Some(panel) = self.panel.borrow_mut().as_mut() {
            panel.show(false);
        }
        native::hide(window);
    }

    /// Back from the tray, or in front of the other windows.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.hidden = false;
        self.with_window(cx, |_, window, _| native::show(window));
        cx.notify();
    }

    /// For what starts outside the window: it can only be reached once this is done with.
    fn with_window(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) {
        let (window, this) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| this.update(cx, |s, cx| f(s, window, cx)));
        });
    }

    fn tray_look(&self) -> Look {
        let t = |key: &str| self.t(key).to_string();
        let item = |pick, key: &str| Some((pick, t(key)));
        let mut menu = vec![item(Pick::Open, "tray.open")];
        if self.state.view == View::Panel {
            menu.extend([item(Pick::Clip, "tray.clip"), item(Pick::Stream, "tray.stream"), item(Pick::Settings, "tray.settings"), item(Pick::SignOut, "tray.signout")]);
        }
        menu.push(None);
        if let Update::Ready { version } = &self.state.update {
            menu.push(Some((Pick::Update, self.t_with("tray.update", &[("version", version)]).to_string())));
        }
        menu.push(item(Pick::Quit, "tray.quit"));
        let obs = if self.state.obs.link == LinkState::Connected { "tray.obs.connected" } else { "tray.obs.off" };
        let tip = if self.own_engine() { "Trigglow Studio".into() } else { format!("Trigglow Studio — {}", t(obs)) };
        Look { tip, menu }
    }

    fn on_tray(&mut self, pick: Pick, cx: &mut Context<Self>) {
        match pick {
            Pick::Clip => return self.clip_now(),
            Pick::Quit => return self.with_window(cx, Shell::quit),
            Pick::Update => return self.restart_into_update(cx),
            Pick::SignOut => {
                let studio = self.studio.clone();
                tokio::spawn(async move { studio.sign_out().await });
                return;
            }
            Pick::Open => {}
            Pick::Stream => self.open_page("/app#stream-info"),
            Pick::Settings => self.open_settings(cx),
        }
        self.show(cx);
    }

    pub fn restart_into_update(&mut self, cx: &mut Context<Self>) {
        self.with_window(cx, |s, window, cx| {
            if s.studio.install_update(true) {
                s.quit(window, cx);
            }
        });
    }

    /// Closes and opens again: some things of the engine are only read when it starts.
    pub fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restart_with(std::env::args_os().skip(1).filter(|a| a == "--dev").collect(), window, cx);
    }
    pub fn restart_with(&mut self, args: Vec<std::ffi::OsString>, window: &mut Window, cx: &mut Context<Self>) {
        // An AppImage's program is somewhere that goes away with it.
        if let Some(image) = std::env::var_os("APPIMAGE") {
            cx.set_restart_path(image.into());
        }
        cx.set_restart_arguments(args);
        cx.restart();
        self.quit(window, cx);
    }

    fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.studio.install_update(false); // what was downloaded and not installed yet
        self.save_window(window);
        if let Some(desk) = self.desk.take() {
            desk.update(cx, |d, cx| d.power_off(cx));
        }
        self.panel.take();
        self.tray.remove();
        cx.quit();
    }

    fn save_window(&self, window: &Window) {
        let (WindowBounds::Windowed(b) | WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b)) = window.window_bounds();
        self.studio.save_window(config::Window {
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
            maximized: window.is_maximized(),
        });
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let in_panel = self.state.view == View::Panel;
        if in_panel {
            self.ensure_panel(window, cx);
        }
        if let Some(panel) = self.panel.borrow_mut().as_mut() {
            panel.show(in_panel && !self.hidden);
        }
        let room = size(window.viewport_size().width, window.viewport_size().height - px(titlebar::HEIGHT));
        let editor = self.hole.as_ref().filter(|h| h.screen == Screen::Editor && in_panel && !self.hidden).map(|h| room.width * (h.at[2] / h.wide));
        if let Some(desk) = &self.desk {
            desk.update(cx, |d, cx| d.show(editor, self.state.locale, window, cx));
        }
        let screen = match self.state.view {
            View::Loading => div().into_any_element(),
            View::SignIn => self.signin(window, cx).into_any_element(),
            View::Onboarding => self.onboarding(window, cx).into_any_element(),
            View::Panel => self.panel_screen(room, window, cx).into_any_element(),
        };
        div()
            .key_context("Shell")
            .on_action(cx.listener(|_, _: &NextField, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousField, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|s, _: &Escape, _, cx| {
                if s.settings.capturing.take().is_some() {
                    s.bind_hotkeys(cx);
                } else {
                    s.menu = None;
                }
                cx.notify();
            }))
            // From the page around our screens, or one of the docks.
            .capture_any_mouse_down(|_, window, cx| {
                let focus = native::focus(window);
                cx.spawn(async move |_| focus()).detach();
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(INK))
            .text_color(rgb(TEXT))
            .font_family(FONT)
            .text_size(px(15.))
            .child(self.titlebar(window, cx))
            .child(div().w_full().h(room.height).child(screen))
    }
}
