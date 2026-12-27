//! The icon by the clock: the way back to a window that was closed to it.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    Clip,
    Stream,
    Settings,
    SignOut,
    Update,
    Quit,
}

/// What it says now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub tip: String,
    /// `None` is a line between two groups.
    pub menu: Vec<Option<(Pick, String)>>,
}

pub struct Tray {
    icon: Option<sys::Icon>,
    look: Look,
    /// Whether the desktop shows it: some Linux ones have no place for icons.
    there: Arc<AtomicBool>,
}

fn pixels(side: u32) -> image::RgbaImage {
    let png = image::load_from_memory(include_bytes!("../../../assets/icon.png")).expect("icon.png");
    png.resize(side, side, image::imageops::FilterType::Lanczos3).into_rgba8()
}

impl Tray {
    pub fn new() -> (Tray, UnboundedReceiver<Pick>) {
        let (to, picks) = unbounded_channel();
        let there = Arc::new(AtomicBool::new(false));
        (Tray { icon: sys::Icon::new(to, there.clone()), look: Look::default(), there }, picks)
    }

    pub fn is_there(&self) -> bool {
        self.there.load(Ordering::Relaxed)
    }

    /// Windows keeps the icon of a program that ended until the mouse goes over it.
    pub fn remove(&mut self) {
        self.icon = None;
    }

    pub fn show(&mut self, look: Look) {
        if self.look != look {
            self.look = look;
            if let Some(icon) = &mut self.icon {
                icon.show(&self.look);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use ksni::menu::StandardItem;
    use ksni::{MenuItem, TrayMethods};
    use tokio::sync::watch;

    struct Item {
        look: Look,
        to: UnboundedSender<Pick>,
        there: Arc<AtomicBool>,
        icon: Vec<ksni::Icon>,
    }

    impl Item {
        fn pick(&self, pick: Pick) {
            let _ = self.to.send(pick);
        }
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "com.trigglow.desktop".into()
        }
        fn title(&self) -> String {
            "Trigglow Studio".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: self.look.tip.clone(), ..Default::default() }
        }
        fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
            self.pick(Pick::Open);
        }
        fn menu(&self) -> Vec<MenuItem<Self>> {
            let line = |item: &Option<(Pick, String)>| match item.clone() {
                None => MenuItem::Separator,
                Some((pick, label)) => {
                    // An underscore marks a shortcut here.
                    let label = label.replace('_', "__");
                    StandardItem { label, activate: Box::new(move |t: &mut Self, _| t.pick(pick)), ..Default::default() }.into()
                }
            };
            self.look.menu.iter().map(line).collect()
        }
        fn tray_unavailable(&self, _: ksni::Error) -> bool {
            self.there.store(false, Ordering::Relaxed);
            true // the panel may only be restarting
        }
        fn tray_available(&self) {
            self.there.store(true, Ordering::Relaxed);
        }
    }

    pub struct Icon(watch::Sender<Look>);

    impl Icon {
        pub fn new(to: UnboundedSender<Pick>, there: Arc<AtomicBool>) -> Option<Icon> {
            let (set, mut looks) = watch::channel(Look::default());
            tokio::spawn(async move {
                let icon = [22, 48].map(|side| {
                    let mut data = pixels(side).into_raw();
                    data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.rotate_right(1)); // ARGB
                    ksni::Icon { width: side as i32, height: side as i32, data }
                });
                there.store(true, Ordering::Relaxed); // until it says otherwise
                let look = looks.borrow_and_update().clone();
                let item = Item { look, to, there: there.clone(), icon: icon.into() };
                // The desktop may still be starting when the app opens with it.
                let shown = match item.assume_sni_available(true).spawn().await {
                    Ok(shown) => shown,
                    Err(e) => {
                        there.store(false, Ordering::Relaxed);
                        return eprintln!("[tray] {e}");
                    }
                };
                while looks.changed().await.is_ok() {
                    let look = looks.borrow_and_update().clone();
                    shown.update(|t| t.look = look).await;
                }
            });
            Some(Icon(set))
        }
        pub fn show(&mut self, look: &Look) {
            let _ = self.0.send(look.clone());
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod sys {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    const PICKS: [Pick; 6] = [Pick::Open, Pick::Clip, Pick::Stream, Pick::Settings, Pick::SignOut, Pick::Quit];

    pub struct Icon(TrayIcon);

    impl Icon {
        pub fn new(to: UnboundedSender<Pick>, there: Arc<AtomicBool>) -> Option<Icon> {
            let picked = to.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
                if let Some(pick) = PICKS.into_iter().find(|p| e.id() == &format!("{p:?}")) {
                    let _ = picked.send(pick);
                }
            })));
            TrayIconEvent::set_event_handler(Some(move |e| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    let _ = to.send(Pick::Open);
                }
            }));
            let icon = tray_icon::Icon::from_rgba(pixels(32).into_raw(), 32, 32).ok()?;
            match TrayIconBuilder::new().with_icon(icon).with_menu_on_left_click(false).build() {
                Ok(icon) => {
                    there.store(true, Ordering::Relaxed);
                    Some(Icon(icon))
                }
                Err(e) => {
                    eprintln!("[tray] {e}");
                    None
                }
            }
        }
        pub fn show(&mut self, look: &Look) {
            let menu = Menu::new();
            for item in &look.menu {
                let _ = match item {
                    None => menu.append(&PredefinedMenuItem::separator()),
                    // An ampersand marks a shortcut here.
                    Some((pick, label)) => menu.append(&MenuItem::with_id(format!("{pick:?}"), label.replace('&', "&&"), true, None)),
                };
            }
            self.0.set_menu(Some(Box::new(menu)));
            let _ = self.0.set_tooltip(Some(&look.tip));
        }
    }
}
