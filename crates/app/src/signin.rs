//! Signing in: what the app does, on the left; the way in, on the right. The browser does the rest.
use crate::shell::Shell;
use crate::ui::*;
use crate::widgets::Select;
use gpui::prelude::*;
use gpui::*;
use std::time::Duration;
use studio_core::locale::Locale;
use studio_services::app::SignIn;

/// In the order the list shows them, each in its own language.
pub const LANGUAGES: [(Locale, &str); 16] = [
    (Locale::En, "English"),
    (Locale::Es, "Español"),
    (Locale::PtBr, "Português (Brasil)"),
    (Locale::Zh, "中文"),
    (Locale::Fr, "Français"),
    (Locale::It, "Italiano"),
    (Locale::De, "Deutsch"),
    (Locale::Ru, "Русский"),
    (Locale::Ko, "한국어"),
    (Locale::Ja, "日本語"),
    (Locale::Hi, "हिन्दी"),
    (Locale::Ca, "Català"),
    (Locale::CaValencia, "Valencià"),
    (Locale::Eu, "Euskara"),
    (Locale::Gl, "Galego"),
    (Locale::Uk, "Українська"),
];

impl Shell {
    pub fn signin(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // In a small window the languages would be over the card.
        let size = window.viewport_size();
        let above = if size.width < px(1420.) && size.height < px(860.) { 80. } else { 32. };
        div()
            .id("signin")
            .relative()
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(24.))
                    .pt(px(above))
                    .pb(px(32.))
                    .child(div().flex().items_center().justify_center().gap(px(56.)).w_full().max_w(px(980.)).child(self.hero()).child(self.signin_card(cx))),
            )
            .child(div().absolute().top(px(20.)).right(px(24.)).child(self.languages(cx)))
    }

    pub fn languages(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let options = LANGUAGES.iter().map(|(_, name)| (*name).into()).collect();
        let now = LANGUAGES.iter().position(|(l, _)| *l == self.state.locale);
        let label = self.t("signin.lang");
        self.select(Select { id: "languages", label, options, now, on: true, pill: true }, cx, |s, i, _| s.studio.pick_locale(LANGUAGES[i].0)).w(px(177.))
    }

    fn hero(&self) -> impl IntoElement + use<> {
        let card = |name: &'static str, title: &str, text: &str| {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap(px(14.))
                .px(px(17.))
                .py(px(15.))
                .rounded(px(14.))
                .bg(rgb(SURFACE))
                .border_1()
                .border_color(line())
                .child(div().flex().flex_none().items_center().justify_center().size(px(36.)).rounded(px(10.)).bg(rgb(RAISED)).border_1().border_color(line()).child(icon(
                    name,
                    20.,
                    rgb(TEXT),
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().mb(px(3.)).text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::BOLD).text_color(rgb(0xffffff)).child(self.t(title)))
                        .child(div().text_size(px(12.)).line_height(px(17.4)).text_color(mute()).child(self.t(text))),
                )
        };
        let step = |n: &'static str, text: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(17.))
                        .rounded_full()
                        .bg(rgb(ACCENT))
                        .text_color(rgb(INK))
                        .text_size(px(10.))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .child(n),
                )
                .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(self.t(text)))
        };
        let arrow = || div().text_size(px(11.)).text_color(rgba(0xffffff40)).child("→");
        div()
            .flex_1()
            .min_w_0()
            .child(
                div().flex().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .h(px(31.))
                        .px(px(13.))
                        .mb(px(20.))
                        .rounded_full()
                        .border_1()
                        .border_color(line())
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(mute())
                        .child(div().size(px(7.)).rounded_full().bg(rgb(ACCENT)))
                        .child(self.t("signin.hero.badge")),
                ),
            )
            .child(div().mb(px(16.)).text_size(px(37.6)).line_height(px(43.2)).font_weight(FontWeight::EXTRA_BOLD).text_color(rgb(0xffffff)).child(self.t("signin.hero.title")))
            .child(div().mb(px(32.)).max_w(px(480.)).text_size(px(15.2)).line_height(px(24.3)).child(self.t("signin.hero.desc")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .mb(px(32.))
                    .child(div().flex().gap(px(16.)).child(card("bolt", "signin.feat.obsTitle", "signin.feat.obsDesc")).child(card(
                        "film",
                        "signin.feat.clipsTitle",
                        "signin.feat.clipsDesc",
                    )))
                    .child(div().flex().gap(px(16.)).child(card("bell", "signin.feat.notifsTitle", "signin.feat.notifsDesc")).child(card(
                        "overlay",
                        "signin.feat.overlaysTitle",
                        "signin.feat.overlaysDesc",
                    ))),
            )
            .child(
                div().flex().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(15.))
                        .py(px(8.))
                        .rounded_full()
                        .bg(rgba(0xffffff05))
                        .border_1()
                        .border_color(rgba(0xffffff0f))
                        .text_size(px(12.))
                        .child(step("1", "signin.step1"))
                        .child(arrow())
                        .child(step("2", "signin.step2"))
                        .child(arrow())
                        .child(step("3", "signin.step3")),
                ),
            )
    }

    pub fn signin_error(&self) -> Option<SharedString> {
        match &self.state.sign_in {
            SignIn::Error(e) => Some(self.t(match e.as_str() {
                "expired" => "signin.err.expired",
                "rate_limited" => "signin.err.rate_limited",
                _ => "signin.err.generic",
            })),
            _ if !self.state.reachable => Some(self.t("signin.offline")),
            _ => None,
        }
    }

    fn signin_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chip = |name: &'static str, text: SharedString, color: u32, edge: u32, back: u32| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(9.))
                .py(px(3.))
                .rounded(px(6.))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(rgba(back))
                .border_1()
                .border_color(rgba(edge))
                .text_color(rgb(color))
                .child(icon(name, 12., rgb(color)))
                .child(text)
        };
        let small = |text: SharedString| div().text_size(px(11.5)).text_color(mute()).text_center().child(text);
        let waiting = matches!(self.state.sign_in, SignIn::Waiting(_));
        div()
            .flex_none()
            .w(px(418.))
            .px(px(32.))
            .pt(px(36.))
            .pb(px(28.))
            .rounded(px(14.))
            .bg(rgb(SURFACE))
            .border_1()
            .border_color(line())
            .flex()
            .flex_col()
            .items_center()
            .child(logo(68., 14.).mb(px(18.)))
            .child(div().mb(px(6.)).text_size(px(21.6)).font_weight(FontWeight::BOLD).text_color(rgb(0xffffff)).child(self.t("signin.card.title")))
            .child(div().mb(px(18.)).text_size(px(13.)).line_height(px(19.5)).text_center().text_color(mute()).child(self.t("signin.card.desc")))
            .child(
                div()
                    .flex()
                    .justify_center()
                    .gap(px(8.))
                    .mb(px(20.))
                    .child(chip("kick", "Kick".into(), 0x53fc18, 0x53fc1840, 0x53fc180f))
                    .child(chip("twitch", "Twitch".into(), 0xb787ff, 0x9146ff40, 0x9146ff12))
                    .child(chip("mail", self.t("signin.platform.email"), TEXT, 0xffffff14, 0xffffff0a)),
            )
            .when_some(self.signin_error(), |d, e| {
                d.child(
                    div()
                        .id("error")
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .w_full()
                        .mb(px(20.))
                        .px(px(16.))
                        .py(px(12.))
                        .rounded(px(12.))
                        .bg(rgba(0xf2645f1f))
                        .border_1()
                        .border_color(rgba(0xf2645f4d))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0xff8585))
                        .role(Role::Alert)
                        .child(icon("alert", 18., rgb(DANGER)))
                        .child(div().flex_1().min_w_0().child(e)),
                )
            })
            .map(|d| if waiting { d.child(self.waiting(cx)) } else { d.child(self.idle(small, cx)) })
            .child(div().w_full().mt(px(16.)).pt(px(12.)).border_t_1().border_color(rgba(0xffffff0d)).child(small(concat!("Trigglow Studio v", env!("CARGO_PKG_VERSION")).into())))
            .children(self.back_to_production(cx))
    }

    fn idle(&self, small: impl Fn(SharedString) -> Div, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .mb(px(16.))
            .child(
                primary("start", true)
                    .w_full()
                    .h(px(52.))
                    .text_size(px(15.))
                    .gap(px(10.))
                    .on_click(cx.listener(|s, _, _, _| s.studio.sign_in()))
                    .child(self.t("signin.cta"))
                    .child(icon("arrow-right", 18., rgb(0xffffff))),
            )
            .child(small(self.t("signin.ctaSub")).mt(px(9.)))
            .child(
                div()
                    .mt(px(14.))
                    .px(px(13.))
                    .py(px(9.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(line())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_center()
                    .child(self.t("signin.newHere")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .mt(px(14.))
                    .child(icon("lock", 13., mute()))
                    .child(small(self.t("signin.secure")).min_w_0().line_height(px(17.))),
            )
    }

    fn waiting(&self, cx: &mut Context<Self>) -> Div {
        let ring = |id: &'static str, delay: f32| {
            div().absolute().rounded_full().border_2().border_color(rgb(ACCENT)).with_animation(id, Animation::new(Duration::from_secs(2)).repeat(), move |d, t| {
                let t = (t + delay).fract();
                let size = 64. * (0.5 + t);
                d.size(px(size)).left(px(32. - size / 2.)).top(px(32. - size / 2.)).opacity(0.8 * (1. - t))
            })
        };
        let opened = matches!(self.state.sign_in, SignIn::Waiting(Some(_)));
        div()
            .w_full()
            .mb(px(16.))
            .py(px(8.))
            .flex()
            .flex_col()
            .items_center()
            .child(div().relative().size(px(64.)).mb(px(18.)).child(ring("ring-1", 0.)).child(ring("ring-2", 0.625)).child(
                div().absolute().top(px(11.)).left(px(11.)).size(px(42.)).rounded_full().bg(rgb(ACCENT)).flex().items_center().justify_center().child(icon(
                    "monitor",
                    22.,
                    rgb(INK),
                )),
            ))
            .child(div().mb(px(6.)).text_size(px(18.)).font_weight(FontWeight::BOLD).text_color(rgb(0xffffff)).child(self.t("signin.waitingTitle")))
            .child(div().mb(px(20.)).text_size(px(13.)).line_height(px(19.)).text_center().child(self.t("signin.waitingDesc")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .w_full()
                    .when(opened, |d| {
                        d.child(
                            button("again", true)
                                .h(px(44.))
                                .on_click(cx.listener(|s, _, _, _| s.studio.reopen_sign_in()))
                                .child(icon("external", 16., rgb(TEXT)))
                                .child(self.t("signin.again")),
                        )
                    })
                    .child(
                        button("cancel", true)
                            .h(px(44.))
                            .bg(rgba(0))
                            .text_color(mute())
                            .on_click(cx.listener(|s, _, _, _| s.studio.cancel_sign_in()))
                            .child(self.t("signin.cancel")),
                    ),
            )
    }
}
