//! The look shared by every screen (apps/web/DESIGN.md): warm, flat, violet only for the one primary action.
use gpui::prelude::*;
use gpui::*;
use std::borrow::Cow;

pub const INK: u32 = 0x161318;
pub const DEEP: u32 = 0x110f13;
pub const SURFACE: u32 = 0x1d1a21;
pub const RAISED: u32 = 0x26222c;
pub const PANEL: u32 = 0x24202a;
pub const TEXT: u32 = 0xefe9e1;
pub const ACCENT: u32 = 0xa18aff;
pub const PRIMARY: u32 = 0x7452ee;
/// Darker on hover: lighter would drop the white text below AA.
pub const PRIMARY_HOVER: u32 = 0x6648d1;
pub const OK: u32 = 0x5fd68a;
pub const DANGER: u32 = 0xf2645f;

pub fn line() -> Rgba {
    rgba(0xefe9e11a)
}
pub fn line_strong() -> Rgba {
    rgba(0xefe9e12e)
}
pub fn mute() -> Rgba {
    rgba(0xefe9e19e)
}

macro_rules! assets {
    ($($name:literal),* $(,)?) => {
        const FILES: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../assets/", $name)))),*];
    };
}
assets!(
    "icon.png",
    "icons/alert.svg",
    "icons/app.svg",
    "icons/arrow-right.svg",
    "icons/back.svg",
    "icons/bell.svg",
    "icons/bolt.svg",
    "icons/camera.svg",
    "icons/chat.svg",
    "icons/check.svg",
    "icons/chevron-down.svg",
    "icons/chevron-right.svg",
    "icons/credits.svg",
    "icons/cross.svg",
    "icons/down.svg",
    "icons/external.svg",
    "icons/eye-off.svg",
    "icons/eye.svg",
    "icons/film.svg",
    "icons/filter.svg",
    "icons/flag.svg",
    "icons/folder.svg",
    "icons/forward.svg",
    "icons/game.svg",
    "icons/gift.svg",
    "icons/globe.svg",
    "icons/headphones.svg",
    "icons/image.svg",
    "icons/images.svg",
    "icons/kick.svg",
    "icons/list.svg",
    "icons/lock.svg",
    "icons/mail.svg",
    "icons/maximize.svg",
    "icons/mic.svg",
    "icons/minimize.svg",
    "icons/monitor.svg",
    "icons/more.svg",
    "icons/music.svg",
    "icons/mute.svg",
    "icons/overlay.svg",
    "icons/palette.svg",
    "icons/plus.svg",
    "icons/reload.svg",
    "icons/restore.svg",
    "icons/scene.svg",
    "icons/search.svg",
    "icons/settings.svg",
    "icons/sidebar.svg",
    "icons/sliders.svg",
    "icons/smile.svg",
    "icons/speaker.svg",
    "icons/spinner.svg",
    "icons/star.svg",
    "icons/target.svg",
    "icons/text.svg",
    "icons/trash.svg",
    "icons/twitch.svg",
    "icons/unlock.svg",
    "icons/up.svg",
    "icons/volume.svg",
    "icons/window.svg",
);

pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(FILES.iter().filter(|(name, _)| name.starts_with(path)).map(|(name, _)| (*name).into()).collect())
    }
}

pub const FONT: &str = "Figtree";
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    macro_rules! weights { ($($w:literal),*) => { vec![$(Cow::Borrowed(&include_bytes!(concat!("../assets/fonts/figtree-", $w, ".ttf"))[..])),*] }; }
    weights!("400", "500", "600", "700", "800")
}

pub fn icon(name: &'static str, size: f32, color: impl Into<Hsla>) -> Svg {
    svg().path(name_of(name)).size(px(size)).flex_none().text_color(color)
}
fn name_of(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

pub fn logo(size: f32, radius: f32) -> Img {
    img("icon.png").size(px(size)).rounded(px(radius)).flex_none()
}

/// The filled violet button: one per screen.
pub fn primary(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    pressable(id, on).bg(rgb(PRIMARY)).text_color(rgb(0xffffff)).when(on, |b| b.hover(|s| s.bg(rgb(PRIMARY_HOVER))))
}
pub fn button(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    pressable(id, on).bg(rgb(RAISED)).border_1().border_color(line()).when(on, |b| b.hover(|s| s.bg(rgb(0x2e2935)).border_color(line_strong()).text_color(rgb(0xffffff))))
}
/// Only text, in violet.
pub fn link(id: impl Into<ElementId>) -> Stateful<Div> {
    pressable(id, true).px(px(6.)).text_color(rgb(ACCENT)).hover(|s| s.text_decoration_1())
}
fn pressable(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .min_h(px(40.))
        .px(px(16.))
        .rounded(px(10.))
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .focusable()
        .tab_stop(on)
        .role(Role::Button)
        .focus_visible(|s| s.border_1().border_color(rgb(ACCENT)))
        .map(|b| if on { b.cursor_pointer() } else { b.opacity(0.45).cursor_not_allowed() })
}

/// A ring that turns: something is on its way.
pub fn spinner(id: impl Into<ElementId>, size: f32) -> impl IntoElement {
    svg()
        .path("icons/spinner.svg")
        .size(px(size))
        .flex_none()
        .text_color(rgb(ACCENT))
        .with_animation(id, Animation::new(std::time::Duration::from_millis(800)).repeat(), |s, t| s.with_transformation(Transformation::rotate(percentage(t))))
}
