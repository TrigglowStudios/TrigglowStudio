//! What goes out, a scene or a source, in a window of its own or all over a screen.
use super::menu::item;
use super::*;
use gpui::prelude::*;

pub struct Projector {
    shows: Shows,
    screen: Screen,
    window: AnyWindowHandle,
}

impl Desk {
    /// Where to open one.
    pub fn projector_menu(&self, shows: &Shows, cx: &App) -> Vec<Entry> {
        let main = cx.primary_display().map(|d| d.id());
        let on = |shows: Shows, display: Option<DisplayId>| move |d: &mut Desk, window: &mut Window, cx: &mut Context<Desk>| d.project(shows.clone(), display, window, cx);
        let screens = cx.displays().into_iter().enumerate().map(|(i, d)| {
            let (size, star) = (d.bounds().size, if Some(d.id()) == main { " ★" } else { "" });
            item(format!("{}: {}×{}{star}", i + 1, f32::from(size.width), f32::from(size.height)), on(shows.clone(), Some(d.id())))
        });
        vec![item(self.t("studio.proj.window"), on(shows.clone(), None)), Entry::More(self.t("studio.proj.fullscreen"), screens.collect())]
    }
    pub fn projectors_menu(&self, cx: &App) -> Vec<Entry> {
        let scene = self.editor.scene();
        vec![
            Entry::More(self.t("studio.proj.program"), self.projector_menu(&Shows::Program, cx)),
            Entry::More(self.t_with("studio.proj.scene", &[("name", &scene.name)]), self.projector_menu(&Shows::Only(scene.id.clone()), cx)),
        ]
    }

    /// What it is called, while it is there.
    fn called(&self, shows: &Shows) -> Option<String> {
        let c = &self.editor.collection;
        match shows {
            Shows::Program => Some("Trigglow Studio".into()),
            Shows::Only(id) => {
                let name = c.scenes.iter().find(|s| s.id == *id).map(|s| &s.name).or_else(|| c.sources.iter().find(|s| s.id == *id).map(|s| &s.name))?;
                Some(format!("Trigglow Studio · {name}"))
            }
        }
    }
    fn project(&mut self, shows: Shows, display: Option<DisplayId>, window: &Window, cx: &mut Context<Self>) {
        // The one there was closes: it may be for another screen.
        if let Some(at) = self.projectors.iter().position(|p| p.shows == shows) {
            self.close_projector(at, cx);
        }
        let Some(title) = self.called(&shows) else { return };
        let all_over = display.and_then(|id| cx.displays().into_iter().find(|d| d.id() == id)).map(|d| d.bounds());
        let windowed = Bounds::centered_at(window.bounds().center(), size(px(960.), px(540.)));
        let options = WindowOptions {
            window_bounds: Some(all_over.map_or(WindowBounds::Windowed(windowed), WindowBounds::Fullscreen)),
            display_id: display,
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            window_min_size: Some(size(px(160.), px(90.))),
            window_decorations: Some(WindowDecorations::Server),
            app_id: Some("com.trigglow.desktop".into()),
            ..Default::default()
        };
        let desk = cx.entity();
        let opened = cx.open_window(options, move |window, cx| {
            let me = window.window_handle();
            window.on_window_should_close(cx, {
                let desk = desk.clone();
                move |_, cx| {
                    // Its picture goes before it does.
                    desk.update(cx, |d, _| d.projectors.retain(|p| p.window != me));
                    true
                }
            });
            desk.update(cx, |d, _| d.projectors.push(Projector { shows, screen: Screen::default(), window: me }));
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.new(|_| Projected { desk, focus })
        });
        opened.detach_and_log_err(cx);
    }
    fn close_projector(&mut self, at: usize, cx: &mut Context<Self>) {
        let Projector { screen, window, .. } = self.projectors.remove(at);
        drop(screen);
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    pub fn close_projectors(&mut self, cx: &mut Context<Self>) {
        while !self.projectors.is_empty() {
            self.close_projector(0, cx);
        }
    }
    /// After the scenes changed: what they show may be gone, or be made anew.
    pub fn check_projectors(&mut self, cx: &mut Context<Self>) {
        while let Some(at) = self.projectors.iter().position(|p| self.called(&p.shows).is_none()) {
            self.close_projector(at, cx);
        }
        let Some(engine) = &self.engine else { return };
        for p in &mut self.projectors {
            if let Some(d) = &mut p.screen.display {
                engine.point(d, p.shows.clone());
            }
        }
    }
    fn place_projector(&mut self, at: Place, window: &Window) {
        let me = window.window_handle();
        if let (Some(engine), Some(p)) = (&self.engine, self.projectors.iter_mut().find(|p| p.window == me)) {
            p.screen.place(engine, Some(at), &p.shows, window);
        }
    }
}

struct Projected {
    desk: Entity<Desk>,
    focus: FocusHandle,
}
impl Render for Projected {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let desk = self.desk.clone();
        div()
            .track_focus(&self.focus)
            .on_key_down(|e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" && window.is_fullscreen() {
                    window.toggle_fullscreen();
                }
            })
            .size_full()
            .bg(black())
            .child(canvas(move |b, window, cx| desk.update(cx, |d, _| d.place_projector(physical(b, window), window)), |_, (), _, _| {}).size_full())
    }
}
