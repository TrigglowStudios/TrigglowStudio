//! Web pages next to the editor: our activity and chat, and the ones the streamer adds. Each can be put away, or in a
//! window of its own.
use super::dialog::HEAD;
use super::menu::item;
use super::view::{dock, icon_btn};
use super::*;
use crate::ui::*;
use crate::web::{self, Panel, Whose};
use futures_util::StreamExt;
use gpui::prelude::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::VecDeque;
use studio_core::studio::scenes::Overlay;
use studio_core::studio::settings::{Dock, dock_url};

/// Before the id of the overlay whose settings are open.
const PAGE: &str = "page:";
const OURS: [&str; 2] = ["activity", "chat"];
/// As many as are read back.
const MOST: usize = 20;

pub struct Docks {
    pages: HashMap<String, Page>,
    /// In a window of their own.
    out: HashMap<String, AnyWindowHandle>,
    hidden: bool,
    closed: Vec<String>,
    /// To be made, one after another: the system may attend other things while it makes one.
    queue: VecDeque<(String, RawWindowHandle)>,
    making: bool,
    web: web::Place,
}
enum Page {
    Making,
    Failed,
    Ready(Box<Panel>),
}

impl Docks {
    pub fn new(web: web::Place, (hidden, closed): (bool, Vec<String>)) -> Docks {
        Docks { pages: HashMap::new(), out: HashMap::new(), hidden, closed, queue: VecDeque::new(), making: false, web }
    }
    /// Those that `keep` says stay in sight; the windows of their own stay as they are.
    pub fn hide_but(&mut self, keep: impl Fn(&str) -> bool) {
        for (key, page) in &mut self.pages {
            if let Page::Ready(p) = page
                && !self.out.contains_key(key)
                && !keep(key)
            {
                p.show(false);
            }
        }
    }
    /// What was over them has gone.
    pub fn redraw(&self) {
        for page in self.pages.values() {
            if let Page::Ready(p) = page {
                p.redraw();
            }
        }
    }
    pub fn close_all(&mut self, cx: &mut App) {
        self.pages.clear();
        for (_, w) in self.out.drain() {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
    }
}

impl Desk {
    fn all_docks(&self) -> Vec<(String, SharedString)> {
        let ours = OURS.map(|k| (k.to_owned(), self.t(&format!("studio.dock.{k}"))));
        ours.into_iter().chain(self.settings.custom_docks.iter().map(|d| (format!("custom:{}", d.id), d.name.clone().into()))).collect()
    }
    fn dock_shown(&self, key: &str) -> bool {
        !self.docks.hidden && !self.docks.closed.iter().any(|k| k == key)
    }
    /// Those in the column.
    fn docks_beside(&self) -> Vec<(String, SharedString)> {
        let mut all = self.all_docks();
        all.retain(|(k, _)| self.dock_shown(k) && !self.docks.out.contains_key(k));
        all
    }
    fn dock_page(&self, key: &str) -> Option<(String, Whose)> {
        if let Some(overlay) = key.strip_prefix(PAGE).and_then(Overlay::parse) {
            return Some((format!("{}{}?panel=1", self.docks.web.web, overlay.page()), Whose::Panel));
        }
        match key.strip_prefix("custom:") {
            Some(id) => self.settings.custom_docks.iter().find(|d| d.id == id).map(|d| (d.url.clone(), Whose::Another)),
            None => Some((format!("{}/dock/{key}?studio=1&lang={}", self.docks.web.web, self.locale.tag()), Whose::OurDock)),
        }
    }

    fn toggle_dock(&mut self, key: &str, cx: &mut Context<Self>) {
        let (all, shown, d) = (self.all_docks(), self.dock_shown(key), &mut self.docks);
        if d.hidden {
            // Only the one that was asked for comes back.
            d.closed = all.iter().map(|a| a.0.clone()).filter(|k| k != key).collect();
        } else if shown {
            d.closed.push(key.to_owned());
        } else {
            d.closed.retain(|k| k != key);
        }
        d.hidden = all.iter().all(|a| d.closed.contains(&a.0));
        self.studio.keep_docks_away(d.hidden, &d.closed);
        cx.notify();
    }
    pub fn docks_menu(&self) -> Vec<Entry> {
        let all = self.all_docks();
        let toggle = |(key, name): &(String, SharedString)| {
            let (key, shown) = (key.clone(), self.dock_shown(key));
            item(name.clone(), move |d, _, cx| d.toggle_dock(&key, cx)).checked(shown)
        };
        let pop = |(key, name): &(String, SharedString)| {
            let key = key.clone();
            item(name.clone(), move |d, window, cx| d.pop_out(&key, window, cx))
        };
        let (ours, theirs) = all.split_at(OURS.len());
        let mut menu: Vec<_> = ours.iter().map(toggle).collect();
        if !theirs.is_empty() {
            menu.push(Entry::Line);
            menu.extend(theirs.iter().map(toggle));
        }
        let add = item(self.t("studio.docks.add"), |d, window, cx| d.add_dock(window, cx)).when(self.settings.custom_docks.len() < MOST);
        menu.extend([Entry::Line, Entry::More(self.t("studio.docks.window"), all.iter().map(pop).collect()), add]);
        menu
    }
    fn dock_menu(&self, key: &str, name: &SharedString) -> Vec<Entry> {
        let (out, away, gone, name) = (key.to_owned(), key.to_owned(), key.strip_prefix("custom:").map(str::to_owned), name.clone());
        let mut menu = vec![
            item(self.t("studio.docks.window"), move |d, window, cx| d.pop_out(&out, window, cx)),
            item(self.t("studio.docks.hide"), move |d, _, cx| d.toggle_dock(&away, cx)),
        ];
        if let Some(id) = gone {
            menu.push(item(self.t("studio.docks.remove"), move |d, window, cx| {
                let id = id.clone();
                d.ask(d.t("studio.docks.remove"), d.t_with("studio.docks.removeAsk", &[("name", &name)]), window, cx, move |d, cx| {
                    d.settings.custom_docks.retain(|x| x.id != id);
                    d.studio.save_broadcast(&d.settings);
                    d.docks.pages.remove(&format!("custom:{id}"));
                    cx.notify();
                });
            }));
        }
        menu
    }
    fn add_dock(&mut self, window: &Window, cx: &mut Context<Self>) {
        let title = self.t("studio.docks.add");
        self.ask_name(title.clone(), self.t("studio.docks.name"), "", window, cx, move |d, name, cx| {
            let (main, desk) = (d.window, cx.entity());
            // Once this dialog has closed.
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| desk.update(cx, |d, cx| d.ask_dock_url(title, name, window, cx)));
            });
        });
    }
    fn ask_dock_url(&mut self, title: SharedString, name: String, window: &Window, cx: &mut Context<Self>) {
        self.ask_name(title, self.t("studio.docks.url"), "https://", window, cx, move |d, url, cx| {
            // Just "example.com" will do.
            let url = if url.contains("://") { url } else { format!("https://{url}") };
            let Some(url) = dock_url(&url) else { return d.say(d.t("studio.docks.bad"), true) };
            let dock = Dock { id: format!("dock-{}", studio_core::random_hex(4)), name: name.chars().take(60).collect(), url };
            let key = format!("custom:{}", dock.id);
            d.settings.custom_docks.push(dock);
            d.studio.save_broadcast(&d.settings);
            if !d.dock_shown(&key) {
                d.toggle_dock(&key, cx);
            }
            cx.notify();
        });
    }

    /// Under the element that keeps its place. The page is made the first time.
    fn place_dock(&mut self, key: &str, b: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        match self.docks.pages.get_mut(key) {
            Some(Page::Ready(p)) => {
                let k = window.scale_factor();
                let n = |v: Pixels| f32::from(v) * k;
                // Never over the lines around it.
                let (x, y) = (n(b.left()).ceil() as i32, n(b.top()).ceil() as i32);
                let (right, bottom) = (n(b.right()).floor() as i32, n(b.bottom()).floor() as i32);
                p.show(true);
                p.place((x, y, (right - x).max(1) as u32, (bottom - y).max(1) as u32));
            }
            Some(_) => {}
            None => {
                let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
                self.docks.pages.insert(key.to_owned(), Page::Making);
                self.docks.queue.push_back((key.to_owned(), handle.as_raw()));
                self.make_docks(cx);
            }
        }
    }
    fn make_docks(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.docks.making, true) {
            return;
        }
        cx.spawn(async move |this: WeakEntity<Desk>, cx: &mut AsyncApp| {
            loop {
                let next = this.update(cx, |d, _| {
                    let next = d.docks.queue.pop_front().map(|(key, handle)| (d.dock_page(&key), d.docks.out.get(&key).copied(), d.docks.web.clone(), key, handle));
                    d.docks.making = next.is_some();
                    next
                });
                let Ok(Some((page, out, web, key, handle))) = next else { return };
                let Some((url, whose)) = page else { continue };
                let made = Panel::beside(handle, &web, &url, whose);
                let asks = this.update(cx, |d, cx| {
                    // It went to another window meanwhile, or away.
                    if d.docks.out.get(&key).copied() != out || !matches!(d.docks.pages.get(&key), Some(Page::Making)) {
                        return None;
                    }
                    cx.notify();
                    if let Some(w) = out {
                        let _ = w.update(cx, |_, window, _| window.refresh());
                    }
                    let (page, asks) = match made {
                        Ok((panel, asks)) => (Page::Ready(Box::new(panel)), Some(asks)),
                        Err(e) => {
                            eprintln!("[docks] {key}: {e}");
                            (Page::Failed, None)
                        }
                    };
                    d.docks.pages.insert(key, page);
                    asks
                });
                if let Ok(Some(asks)) = asks {
                    let desk = this.clone();
                    cx.spawn(async move |cx| {
                        let mut asks = std::pin::pin!(asks);
                        while let Some(ask) = asks.next().await {
                            let _ = desk.update(cx, |_, cx| cx.emit(ask));
                        }
                    })
                    .detach();
                }
            }
        })
        .detach();
    }

    fn pop_out(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) {
        let Some(name) = self.all_docks().into_iter().find(|d| d.0 == key).map(|d| d.1) else { return };
        self.open_page(key, name, (420., 640.), window, cx);
    }
    /// The settings of one of our overlays are a page of the panel.
    pub fn open_overlay(&mut self, overlay: Overlay, window: &Window, cx: &mut Context<Self>) {
        let title = self.t_with("studio.propsFor", &[("name", overlay.source_name())]);
        self.open_page(&format!("{PAGE}{}", overlay.id()), title, (1100., 800.), window, cx);
    }
    fn open_page(&mut self, key: &str, name: SharedString, (wide, high): (f32, f32), window: &Window, cx: &mut Context<Self>) {
        if let Some(w) = self.docks.out.get(key) {
            let _ = w.update(cx, |_, window, _| window.activate_window());
            return;
        }
        let (desk, mine) = (cx.entity(), key.to_owned());
        let screen = window.display(cx).map_or(f32::MAX, |d| f32::from(d.bounds().size.height));
        let high = (high + HEAD).min(screen - 80.);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered_at(window.bounds().center(), size(px(wide), px(high))))),
            titlebar: Some(TitlebarOptions { title: Some(name), ..Default::default() }),
            window_min_size: Some(size(px(240.), px(200.))),
            window_decorations: Some(WindowDecorations::Server),
            app_id: Some("com.trigglow.desktop".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            window.on_window_should_close(cx, {
                let (desk, key) = (desk.clone(), mine.clone());
                move |_, cx| {
                    desk.update(cx, |d, cx| d.dock_back(&key, cx));
                    true
                }
            });
            // The one in the column goes: it is made anew here.
            desk.update(cx, |d, cx| {
                d.docks.pages.remove(&mine);
                d.docks.out.insert(mine.clone(), Window::window_handle(window));
                cx.notify();
            });
            cx.new(|_| Alone { desk, key: mine })
        });
        opened.detach_and_log_err(cx);
    }
    /// Its window closes: the page goes first, and back to the column.
    fn dock_back(&mut self, key: &str, cx: &mut Context<Self>) {
        self.docks.pages.remove(key);
        self.docks.out.remove(key);
        cx.notify();
    }

    /// The column, unless there is nothing to show in it.
    pub fn docks_column(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let all = self.docks_beside();
        self.docks.hide_but(|k| all.iter().any(|a| a.0 == k));
        let wide = if self.wide < px(1100.) { 300. } else { 340. };
        let one = |(key, name): (String, SharedString)| {
            // Ours have their own title, how they are and their menu.
            if OURS.contains(&key.as_str()) {
                return div().flex_1().min_h(px(120.)).flex().flex_col().border_1().border_color(line()).child(page_of(&cx.entity(), key));
            }
            let id = SharedString::from(key.clone());
            let more = {
                let (key, name) = (key.clone(), name.clone());
                icon_btn(id, "more", self.t("studio.more"), 32.)
                    .on_click(cx.listener(move |d, e: &ClickEvent, window, cx| d.open_menu(d.dock_menu(&key, &name), e.position(), window, cx)))
            };
            // As the bottom of the column, square: the page has no round corners.
            dock(name, Some(more.into_any_element())).h_auto().flex_1().min_h(px(120.)).rounded_b(px(0.)).child(page_of(&cx.entity(), key))
        };
        (!all.is_empty()).then(|| div().flex_none().w(px(wide)).flex().flex_col().gap(px(12.)).children(all.into_iter().map(one).collect::<Vec<_>>()))
    }
}

/// Where the page goes.
fn page_of(desk: &Entity<Desk>, key: String) -> impl IntoElement + use<> {
    let placed = desk.clone();
    canvas(move |b, window, cx| placed.update(cx, |d, cx| d.place_dock(&key, b, window, cx)), |_, (), _, _| {}).flex_1().w_full().min_h_0().bg(rgb(DEEP))
}

struct Alone {
    desk: Entity<Desk>,
    key: String,
}
impl Render for Alone {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().flex_col().bg(rgb(DEEP)).child(page_of(&self.desk, self.key.clone()))
    }
}
