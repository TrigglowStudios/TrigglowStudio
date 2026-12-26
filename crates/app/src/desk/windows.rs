//! The editor's bigger windows: what a source is, its filters, where it is, all the sound, and how it is going.
use super::dialog::foot;
use super::form::*;
use super::view::{btn, btn_primary, face, icon_btn, overlay_icon, slider};
use super::*;
use crate::field::{Field, FieldEvent};
use crate::ui::*;
use crate::widgets::{hint, label, labelled};
use gpui::prelude::*;
use serde_json::{Value, json};
use studio_core::studio::editor::volume_to_db;
use studio_core::studio::props::{Field as Kind, Property};
use studio_core::studio::scenes::Overlay;

/// The engine draws nothing louder or quieter than this.
const QUIETEST: f64 = -100.;

impl Desk {
    pub fn pick_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (desk, locale) = (cx.entity(), self.locale);
        let groups = self.offered();
        self.open_dialog(self.t("studio.addSource"), (900., 600.), window, cx, move |window, cx| Picker::new(desk, locale, groups, window, cx));
    }
    pub fn open_properties(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (desk, name) = (cx.entity(), name.to_owned());
        let title = self.t_with("studio.propsFor", &[("name", &name)]);
        self.open_dialog(title, (640., 600.), window, cx, move |_, cx| Alone(cx.new(|cx| Props::new(desk, name, None, cx))));
    }
    pub fn open_filters(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (desk, name) = (cx.entity(), name.to_owned());
        let title = self.t_with("studio.filtersFor", &[("name", &name)]);
        self.open_dialog(title, (900., 600.), window, cx, move |_, cx| {
            let mut w = Filters { desk, name, picked: None, props: None };
            w.pick(None, cx);
            w
        });
    }
    pub fn open_transform(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.editor.item(id) else { return };
        let title = self.t_with("studio.tf.title", &[("name", &item.source)]);
        let desk = cx.entity();
        self.open_dialog(title, (560., 520.), window, cx, move |_, _| Placing { desk, id });
    }
    pub fn open_audio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desk = cx.entity();
        self.open_dialog(self.t("studio.audioAdvanced"), (980., 460.), window, cx, move |_, _| Sound { desk });
    }
    pub fn open_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desk = cx.entity();
        self.open_dialog(self.t("studio.stats"), (560., 520.), window, cx, move |_, cx| {
            cx.spawn(async move |this: WeakEntity<Numbers>, cx: &mut AsyncApp| {
                while this.update(cx, |_, cx| cx.notify()).is_ok() {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
            })
            .detach();
            Numbers { desk }
        });
    }

    /// An encoder's own settings.
    pub fn open_encoder(&mut self, id: &str, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let (desk, id) = (cx.entity(), format!("{ENCODER}{id}"));
        self.open_dialog(name, (640., 620.), window, cx, move |_, cx| Alone(cx.new(|cx| Props::new(desk, id, None, cx))));
    }

    fn properties(&self, source: &str, filter: Option<&str>) -> Vec<Property> {
        if let Some(id) = source.strip_prefix(ENCODER) {
            let changed = self.settings.encoder_settings.get(id).cloned().unwrap_or_default();
            return self.engine.as_ref().map(|e| e.encoder_properties(id, &changed)).unwrap_or_default();
        }
        let id = self.editor.source(source).map(|s| &s.id);
        self.engine.as_ref().zip(id).map(|(e, id)| e.properties(id, filter)).unwrap_or_default()
    }
    /// `value`: None presses it.
    fn set_property(&mut self, source: &str, filter: Option<&str>, property: &str, value: Option<&Value>, cx: &mut Context<Self>) {
        if let Some(id) = source.strip_prefix(ENCODER) {
            let mut all = json!(self.settings.encoder_settings);
            match value {
                Some(v) => all[id][property] = v.clone(),
                // Its only button of ours: as it came.
                None => all[id] = json!({}),
            }
            return self.set(&json!({ "encoderSettings": all }), cx);
        }
        let id = self.editor.source(source).map(|s| s.id.clone());
        let Some((engine, id)) = self.engine.as_mut().zip(id) else { return };
        let settings = match value {
            Some(v) => engine.set_property(&id, filter, property, v),
            None => engine.press(&id, filter, property),
        };
        if let Some(settings) = settings {
            self.edit(cx, |e| e.set_settings(source, filter, settings));
        }
    }

    /// What can be added here, in groups with their name.
    fn offered(&self) -> [(SharedString, Vec<Offer>); 3] {
        // Both ways to show the screen are called the same: the one that works in this session.
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let (piped, plain) = ("pipewire-screen-capture-source", "xshm_input_v2");
        let has = |k: &str| self.engine.as_ref().is_none_or(|e| e.has(k));
        let hidden = if wayland && has(piped) { plain } else { piped };
        let media = |k: &str| ["image", "images", "film", "text", "globe", "palette"].contains(&face(k).0);
        let of = |want: bool| HERE.all.iter().copied().filter(move |k| media(k) == want && *k != hidden && has(k)).map(Offer::Kind);
        [
            (self.t("studio.pick.essentials"), of(false).chain([Offer::Scene]).collect()),
            (self.t("studio.pick.media"), of(true).collect()),
            (self.t("studio.trigglowGroup"), [Offer::TrigglowScene].into_iter().chain(Overlay::ALL.map(|o| Offer::Overlay(o.0))).collect()),
        ]
    }
}

/// Before an encoder's name, where a source's goes: no source starts with a control character.
const ENCODER: &str = "\u{1}";

fn ok(text: SharedString) -> Stateful<Div> {
    btn_primary("ok", true).on_click(|_, window, _| window.remove_window()).child(text)
}

// ---- Properties

/// Those of a source or of one of its filters, in two columns.
struct Props {
    desk: Entity<Desk>,
    source: String,
    filter: Option<String>,
    list: Vec<Property>,
}
impl Props {
    fn new(desk: Entity<Desk>, source: String, filter: Option<String>, cx: &mut Context<Self>) -> Props {
        let list = desk.read(cx).properties(&source, filter.as_deref());
        Props { desk, source, filter, list }
    }
    fn set(&mut self, name: &str, value: Option<&Value>, cx: &mut Context<Self>) {
        self.desk.update(cx, |d, cx| d.set_property(&self.source, self.filter.as_deref(), name, value, cx));
        self.list = self.desk.read(cx).properties(&self.source, self.filter.as_deref());
        cx.notify();
    }
    fn one(&self, p: &Property, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = |part: &str| ElementId::from(SharedString::from(format!("{}:{}{part}", self.filter.as_deref().unwrap_or_default(), p.name)));
        let (me, name, on, called) = (cx.weak_entity(), p.name.clone(), p.enabled, SharedString::from(p.label.clone()));
        let t = |key| self.desk.read(cx).t(key);
        let set = move |v: Value, cx: &mut App| {
            let _ = me.update(cx, |w, cx| w.set(&name, Some(&v), cx));
        };
        let text = p.value.as_str().unwrap_or_default();
        let wide = |d: Div| labelled(called.clone(), d).col_span_full();
        match p.field {
            Kind::Bool => div().pt(px(24.)).child(tick(id(""), called, p.value == true, on, move |v, _, cx| set(v.into(), cx))),
            Kind::Text | Kind::Password => {
                let kind = if p.field == Kind::Password { Write::Secret } else { Write::Line };
                labelled(called.clone(), text_box(id(""), called, text, kind, on, window, cx, move |v, _, cx| set(v.into(), cx)))
            }
            Kind::TextArea => wide(text_box(id(""), called.clone(), text, Write::Lines, on, window, cx, move |v, _, cx| set(v.into(), cx))),
            Kind::Info => div().col_span_full().child(hint(format!("{} {text}", p.label))),
            Kind::Int | Kind::Float => {
                let (least, most, _) = p.range;
                let at = p.value.as_f64().unwrap_or_default();
                labelled(called.clone(), number_box(id(""), called, at, on, window, cx, move |v, _, cx| set(whole(v.max(least).min(most)), cx)))
            }
            Kind::Slider => {
                let (least, most, step) = p.range;
                let at = p.value.as_f64().unwrap_or_default();
                let (long, typed) = ((most - least).max(f64::EPSILON), set.clone());
                let rounded = move |v: f64| if step > 0. { least + ((v - least) / step).round() * step } else { v };
                let bar = slider(id("slider"), called.clone(), (at - least) / long, move |k, _, cx| set(whole(rounded(least + k * long)), cx));
                let number = number_box(id(""), called.clone(), at, on, window, cx, move |v, _, cx| typed(whole(v.max(least).min(most)), cx));
                let row = div().flex().items_center().gap(px(10.)).child(div().flex_1().min_w_0().child(bar)).child(number.w(px(76.)).flex_none());
                labelled(called, row.when(!on, |d| d.opacity(0.5).child(div().absolute().size_full().occlude())))
            }
            Kind::List => {
                let values: Vec<_> = p.items.iter().map(|i| i.0.clone()).collect();
                let names = p.items.iter().map(|(v, n)| if n.is_empty() { v.to_string().into() } else { n.clone().into() }).collect();
                let now = values.iter().position(|v| *v == p.value || v.as_f64().is_some_and(|n| p.value.as_f64() == Some(n)));
                labelled(called.clone(), choice(id(""), called, names, now, on, window, cx, move |i, _, cx| set(values[i].clone(), cx)))
            }
            Kind::Color | Kind::ColorAlpha => {
                let clear = p.field == Kind::ColorAlpha;
                let (value, opacity) = (p.value.as_u64().unwrap_or(0xffff_ffff) as u32, clear.then(|| t("studio.color.opacity")));
                labelled(called.clone(), colour(id(""), called, opacity, value, on, window, cx, move |v, _, cx| set((if clear { v } else { v | 0xff00_0000 }).into(), cx)))
            }
            Kind::Path => wide(path_box(id(""), called.clone(), t("studio.browse"), text, p.folder, on, window, cx, move |v, _, cx| set(v.into(), cx))),
            Kind::Button => {
                let (me, name) = (cx.weak_entity(), p.name.clone());
                let press = btn(id(""), on).child(called).when(on, |b| {
                    b.on_click(move |_, _, cx| {
                        let _ = me.update(cx, |w, cx| w.set(&name, None, cx));
                    })
                });
                div().pt(px(24.)).flex().child(press)
            }
            Kind::Files => {
                let was = p.value.as_array().cloned().unwrap_or_default();
                let files = was.iter().filter_map(|f| Some(f["value"].as_str()?.to_owned())).collect();
                let words = ["studio.files.empty", "studio.addFiles", "studio.up", "studio.down", "studio.remove"].map(t);
                let changed = move |files: Vec<String>, _: &mut Window, cx: &mut App| {
                    let hidden = |f: &str| was.iter().any(|w| w["value"] == f && w["hidden"] == true);
                    set(files.iter().map(|f| json!({ "value": f, "hidden": hidden(f) })).collect(), cx);
                };
                wide(file_list(id(""), words, files, on, changed))
            }
            Kind::Font => wide(self.font(&p.value, &id, called.clone(), on, window, cx, set)),
        }
    }
    #[expect(clippy::too_many_arguments, reason = "one caller")]
    fn font(
        &self,
        f: &Value,
        id: &dyn Fn(&str) -> ElementId,
        called: SharedString,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        set: impl Fn(Value, &mut App) + Clone + 'static,
    ) -> Div {
        let t = |key: &str| self.desk.read(cx).t(key);
        let (face, size, flags) = (f["face"].as_str().unwrap_or("Arial").to_owned(), f["size"].as_f64().unwrap_or(36.), f["flags"].as_u64().unwrap_or(0));
        let now = json!({ "face": face, "style": f["style"].as_str().unwrap_or_default(), "size": size, "flags": flags });
        let with = |key: &'static str| {
            let (now, set) = (now.clone(), set.clone());
            move |v: Value, cx: &mut App| {
                let mut font = now.clone();
                font[key] = v;
                // A style by name would win over the marks.
                font["style"] = "".into();
                set(font, cx);
            }
        };
        let mut fonts = cx.text_system().all_font_names();
        fonts.retain(|n| !n.starts_with('.') && !n.starts_with('@'));
        if !fonts.contains(&face) {
            fonts.insert(0, face.clone());
        }
        let (at, names) = (fonts.iter().position(|n| *n == face), fonts.iter().map(|n| n.clone().into()).collect());
        let (picked, sized) = (with("face"), with("size"));
        let marks = [(1, "bold"), (2, "italic"), (4, "underline"), (8, "strike")].map(|(bit, key)| {
            let set = with("flags");
            tick(id(key), t(&format!("studio.font.{key}")), flags & bit != 0, on, move |_, _, cx| set((flags ^ bit).into(), cx))
        });
        let size_name = t("studio.font.size");
        let family = choice(id("face"), called, names, at, on, window, cx, move |i, _, cx| picked(fonts[i].clone().into(), cx));
        let size = number_box(id("size"), size_name, size, on, window, cx, move |v, _, cx| sized(whole(v.round().clamp(4., 1000.)), cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().gap(px(8.)).child(family.flex_1()).child(size.w(px(90.)).flex_none()))
            .child(div().flex().flex_wrap().gap_x(px(16.)).children(marks))
    }
}
/// Without decimals when it has none: the engine tells them apart.
fn whole(v: f64) -> Value {
    if v.fract() == 0. { json!(v as i64) } else { json!(v) }
}
impl Render for Props {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = std::mem::take(&mut self.list);
        let fields: Vec<_> = list.iter().map(|p| self.one(p, window, cx).min_w_0().when(!p.hint.is_empty(), |d| d.child(div().mt(px(4.)).child(hint(p.hint.clone()))))).collect();
        self.list = list;
        div().id("props").size_full().overflow_y_scroll().p(px(16.)).map(|d| {
            if fields.is_empty() {
                d.child(hint(self.desk.read(cx).t("studio.noProps")))
            } else {
                d.child(div().grid().grid_cols(2).gap_x(px(16.)).gap_y(px(14.)).children(fields))
            }
        })
    }
}

/// With nothing else in the window.
struct Alone(Entity<Props>);
impl Render for Alone {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let props = self.0.read(cx);
        let t = |key| props.desk.read(cx).t(key);
        let (done, encoder) = (t("studio.ok"), props.source.starts_with(ENCODER).then(|| t("studio.encoderReset")));
        let reset = encoder.map(|words| btn("reset", true).child(words).on_click(cx.listener(|w, _, _, cx| w.0.update(cx, |p, cx| p.set("", None, cx)))));
        div().size_full().flex().flex_col().child(div().flex_1().min_h_0().child(self.0.clone())).child(foot().children(reset).child(ok(done)))
    }
}

// ---- Filters

struct Filters {
    desk: Entity<Desk>,
    name: String,
    picked: Option<String>,
    props: Option<Entity<Props>>,
}
impl Filters {
    fn names(&self, cx: &App) -> Vec<(String, bool)> {
        let source = self.desk.read(cx).editor.source(&self.name);
        source.map(|s| s.filters.iter().map(|f| (f.name.clone(), f.enabled)).collect()).unwrap_or_default()
    }
    /// That one, or else the one that was, or else the first.
    fn pick(&mut self, wanted: Option<String>, cx: &mut Context<Self>) {
        let names = self.names(cx);
        let there = |n: &String| names.iter().any(|x| x.0 == *n);
        let now = wanted.filter(there).or(self.picked.clone().filter(there)).or(names.first().map(|n| n.0.clone()));
        if now != self.picked || self.props.is_none() {
            let (desk, name) = (self.desk.clone(), self.name.clone());
            self.props = now.clone().map(|f| cx.new(|cx| Props::new(desk, name, Some(f), cx)));
            self.picked = now;
        }
        cx.notify();
    }
    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor, &str)) {
        self.desk.update(cx, |d, cx| d.edit(cx, |e| f(e, &self.name)));
        self.pick(None, cx);
    }
    fn add(&mut self, kind: &str, label: &str, cx: &mut Context<Self>) {
        let before = self.names(cx);
        self.change(cx, |e, name| e.add_filter(name, kind, label));
        let new = self.names(cx).into_iter().find(|n| before.iter().all(|b| b.0 != n.0));
        self.pick(new.map(|n| n.0), cx);
    }
}
impl Render for Filters {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.weak_entity();
        let desk = self.desk.read(cx);
        let t = |key| desk.t(key);
        let kinds = desk.editor.filters_for(&self.name);
        let labels: Vec<String> = kinds.iter().map(|k| desk.engine.as_ref().map_or_else(|| (*k).into(), |e| e.label(k))).collect();
        let words = ["studio.up", "studio.down", "studio.remove", "studio.hide", "studio.show"].map(t);
        let (none, unpicked, done, more) = (t("studio.noFilters"), t("studio.pickFilter"), t("studio.ok"), format!("+ {}", t("studio.addFilter")));
        let filters = self.names(cx);
        let several = filters.len() > 1;
        let rows: Vec<_> = filters
            .into_iter()
            .enumerate()
            .map(|(i, (name, on))| {
                let act = |id: &'static str, drawing, word: usize, f: fn(&mut Editor, &str, &str, bool)| {
                    let filter = name.clone();
                    icon_btn(id, drawing, words[word].clone(), 28.).on_click(cx.listener(move |w, _, _, cx| {
                        cx.stop_propagation();
                        w.change(cx, |e, source| f(e, source, &filter, on));
                    }))
                };
                let picked = self.picked.as_ref() == Some(&name);
                let chosen = name.clone();
                div()
                    .id(i)
                    .flex()
                    .items_center()
                    .min_h(px(34.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .map(|r| if picked { r.bg(rgba(0x7452ee29)) } else { r.hover(|s| s.bg(rgba(0xffffff0a))) })
                    .on_click(cx.listener(move |w, _, _, cx| w.pick(Some(chosen.clone()), cx)))
                    .child(div().flex_1().min_w_0().truncate().px(px(10.)).when(!on, |d| d.opacity(0.5)).child(name.clone()))
                    .when(picked && several, |r| {
                        r.child(act("up", "up", 0, |e, s, f, _| e.move_filter(s, f, true))).child(act("down", "down", 1, |e, s, f, _| e.move_filter(s, f, false)))
                    })
                    .when(picked, |r| r.child(act("remove", "trash", 2, |e, s, f, _| e.remove_filter(s, f))))
                    .child(act("eye", if on { "eye" } else { "eye-off" }, if on { 3 } else { 4 }, |e, s, f, on| e.enable_filter(s, f, !on)))
            })
            .collect();
        let empty = rows.is_empty();
        let names = labels.iter().map(|l| l.clone().into()).collect();
        let add = choice("add", more.into(), names, None, !kinds.is_empty(), window, cx, move |i, _, cx| {
            let _ = me.update(cx, |w, cx| w.add(kinds[i], &labels[i], cx));
        });
        let side = div()
            .flex_none()
            .w(px(260.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(8.))
            .border_r_1()
            .border_color(line())
            .child(add)
            .child(div().id("filters").flex_1().min_h_0().overflow_y_scroll().children(rows).when(empty, |d| d.child(div().p(px(8.)).child(hint(none)))));
        let body = match &self.props {
            Some(p) => div().flex_1().min_w_0().child(p.clone()),
            None => div().flex_1().p(px(16.)).when(!empty, |d| d.child(hint(unpicked))),
        };
        div().size_full().flex().flex_col().child(div().flex_1().min_h_0().flex().child(side).child(body)).child(foot().child(ok(done)))
    }
}

// ---- Where it is

struct Placing {
    desk: Entity<Desk>,
    id: u32,
}
impl Placing {
    fn set(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Transform)) {
        let id = self.id;
        self.desk.update(cx, |d, cx| {
            if let Some(mut t) = d.editor.transform(id) {
                f(&mut t);
                d.edit(cx, |e| e.set_transform(id, t, ""));
            }
        });
        cx.notify();
    }
}
impl Render for Placing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (desk, me) = (self.desk.read(cx), cx.weak_entity());
        let Some(now) = desk.editor.transform(self.id) else { return div() };
        // They are always centred and upright: only their size.
        let alerts = desk.editor.item(self.id).is_some_and(|i| desk.editor.is_alerts(i));
        let (locale, fitted) = (desk.locale, now.fitted > 0);
        let t = |key: &str| SharedString::from(tr(locale, key));
        let mut number = |id: &'static str, label: SharedString, value: f64, on: bool, cx: &mut Context<Self>, f: fn(&mut Transform, f64)| {
            let me = me.clone();
            number_box(id, label, value, on, window, cx, move |v, _, cx| {
                let _ = me.update(cx, |w, cx| w.set(cx, |t| f(t, v)));
            })
        };
        let place = [number("x", "X".into(), now.x, !alerts, cx, |t, v| t.x = v), number("y", "Y".into(), now.y, !alerts, cx, |t, v| t.y = v)];
        let turn = [number("turn", t("studio.tf.rotation"), now.rotation, !alerts, cx, |t, v| t.rotation = v)];
        let mut sizes = |ids: [&'static str; 2], key, on, cx: &mut Context<Self>| {
            [number(ids[0], t(key), now.width, on, cx, |t, v| t.width = v), number(ids[1], t(key), now.height, on, cx, |t, v| t.height = v)]
        };
        let size = sizes(["w", "h"], "studio.tf.size", !fitted, cx);
        let around = sizes(["bw", "bh"], "studio.tf.bounds", fitted, cx);
        let edge = |key: &str, field: Div| div().flex_1().min_w_0().child(div().mb(px(4.)).child(hint(t(key)))).child(field);
        let crop = [
            edge("studio.tf.left", number("left", t("studio.tf.left"), now.crop.left.into(), !alerts, cx, |t, v| t.crop.left = v.max(0.) as u32)),
            edge("studio.tf.top", number("top", t("studio.tf.top"), now.crop.top.into(), !alerts, cx, |t, v| t.crop.top = v.max(0.) as u32)),
            edge("studio.tf.right", number("right", t("studio.tf.right"), now.crop.right.into(), !alerts, cx, |t, v| t.crop.right = v.max(0.) as u32)),
            edge("studio.tf.bottom", number("bottom", t("studio.tf.bottom"), now.crop.bottom.into(), !alerts, cx, |t, v| t.crop.bottom = v.max(0.) as u32)),
        ];
        let fits = (0..7).map(|i| t(&format!("studio.tf.b{i}"))).collect();
        let picked = me.clone();
        let fit = choice("fit", t("studio.tf.boundsType"), fits, Some(now.fitted.into()), true, window, cx, move |i, _, cx| {
            let _ = picked.update(cx, |w, cx| w.set(cx, |t| t.fitted = i as u8));
        });
        let row = |key: &str| div().flex().items_center().gap(px(16.)).child(div().w(px(150.)).flex_none().child(hint(t(key))));
        let reset = btn("reset", true).child(t("studio.tf.reset")).on_click(cx.listener(|w, _, _, cx| {
            let id = w.id;
            w.desk.update(cx, |d, cx| d.edit(cx, |e| e.arrange(id, studio_core::studio::editor::Arrange::Reset)));
            cx.notify();
        }));
        let rows = div()
            .id("transform")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .when(alerts, |d| d.child(hint(t("studio.tf.alertsNote"))))
            .child(row("studio.tf.position").children(place))
            .child(row("studio.tf.rotation").children(turn))
            .child(row("studio.tf.size").children(size))
            .child(row("studio.tf.boundsType").child(fit))
            .child(row("studio.tf.bounds").children(around))
            .child(row("studio.tf.crop").child(div().flex_1().flex().gap(px(8.)).children(crop)));
        div().size_full().flex().flex_col().child(rows).child(foot().child(reset).child(div().flex_1()).child(ok(t("studio.ok"))))
    }
}

// ---- All the sound

type Change = Box<dyn Fn(&mut Editor, &str)>;
struct Sound {
    desk: Entity<Desk>,
}
impl Render for Sound {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let desk = self.desk.read(cx);
        let locale = desk.locale;
        let t = |key: &str| SharedString::from(tr(locale, key));
        let sources: Vec<_> = desk.editor.mixer().map(|s| (s.name.clone(), s.volume, s.mono, s.sync_ms.unwrap_or(0), s.monitoring.unwrap_or(0), s.tracks.unwrap_or(63))).collect();
        const WIDE: [f32; 5] = [100., 50., 110., 250., 170.];
        let cell = |i: usize| div().flex_none().w(px(WIDE[i]));
        let heads = ["volume", "mono", "sync", "monitoring", "tracks"];
        let head = div()
            .flex()
            .items_end()
            .gap(px(14.))
            .pb(px(8.))
            .child(div().flex_1().child(hint(t("studio.audio.name"))))
            .children(heads.iter().enumerate().map(|(i, k)| cell(i).child(hint(t(&format!("studio.audio.{k}"))))));
        let me = cx.weak_entity();
        let rows: Vec<_> = sources
            .into_iter()
            .map(|(name, volume, mono, sync, monitoring, tracks)| {
                let id = |part: &str| ElementId::from(SharedString::from(format!("{name}:{part}")));
                let set = |f: Change| {
                    let (me, name) = (me.clone(), name.clone());
                    move |cx: &mut App| {
                        let _ = me.update(cx, |w: &mut Sound, cx| {
                            w.desk.update(cx, |d, cx| d.edit(cx, |e| f(e, &name)));
                            cx.notify();
                        });
                    }
                };
                // Each change sends the rest as it is.
                let audio = |mono: bool, sync: i32, monitoring: u8, tracks: u8| set(Box::new(move |e, name| e.set_audio(name, mono, sync, monitoring, tracks)));
                let db = volume_to_db(volume).max(QUIETEST);
                let loud = {
                    let (me, name) = (me.clone(), name.clone());
                    number_box(id("db"), t("studio.audio.volume"), db, true, window, cx, move |v, _, cx| {
                        let _ = me.update(cx, |w, cx| {
                            w.desk.update(cx, |d, cx| d.edit(cx, |e| e.set_db(&name, v.max(QUIETEST))));
                            cx.notify();
                        });
                    })
                };
                let late = {
                    let (me, name) = (me.clone(), name.clone());
                    number_box(id("sync"), t("studio.audio.sync"), sync.into(), true, window, cx, move |v, _, cx| {
                        let _ = me.update(cx, |w, cx| {
                            w.desk.update(cx, |d, cx| d.edit(cx, |e| e.set_audio(&name, mono, v.round() as i32, monitoring, tracks)));
                            cx.notify();
                        });
                    })
                };
                let heard: Vec<_> = (0..3).map(|i| audio(mono, sync, i, tracks)).collect();
                let heard = choice(
                    id("mon"),
                    t("studio.audio.monitoring"),
                    (0..3).map(|i| t(&format!("studio.audio.mon{i}"))).collect(),
                    Some(monitoring.into()),
                    true,
                    window,
                    cx,
                    move |i, _, cx| heard[i](cx),
                );
                let one = audio(!mono, sync, monitoring, tracks);
                let track = |i: u8| {
                    let flip = audio(mono, sync, monitoring, tracks ^ 1 << i);
                    let on = tracks & 1 << i != 0;
                    div()
                        .id(id(&format!("track{i}")))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(6.))
                        .border_1()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .map(|d| if on { d.bg(rgb(PRIMARY)).border_color(rgb(PRIMARY)) } else { d.border_color(line_strong()).text_color(mute()) })
                        .role(Role::CheckBox)
                        .aria_label(format!("{} {}", t("studio.audio.tracks"), i + 1))
                        .aria_toggled(if on { Toggled::True } else { Toggled::False })
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(|s| s.border_color(rgb(ACCENT)))
                        .on_click(move |_, _, cx| flip(cx))
                        .child((i + 1).to_string())
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .py(px(5.))
                    .border_t_1()
                    .border_color(line())
                    .text_size(px(13.))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(cell(0).child(loud))
                    .child(cell(1).child(tick(id("mono"), SharedString::default(), mono, true, move |_, _, cx| one(cx))))
                    .child(cell(2).child(late))
                    .child(cell(3).child(heard))
                    .child(cell(4).flex().gap(px(4.)).children((0..6).map(track)))
            })
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().id("audio").flex_1().min_h_0().overflow_y_scroll().p(px(16.)).child(head).children(rows))
            .child(foot().child(ok(t("studio.ok"))))
    }
}

// ---- How it is going

struct Numbers {
    desk: Entity<Desk>,
}
impl Render for Numbers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.desk.read(cx);
        let s = &d.stats;
        const MB: f64 = 1_048_576.;
        let share = |(part, all): (u32, u32)| (format!("{part} / {all} ({:.1}%)", f64::from(part) / f64::from(all.max(1)) * 100.), part > 0);
        let sent = |on: bool, kbps: u32, bytes: u64| if on { format!("{kbps} kb/s · {:.1} MB", bytes as f64 / MB) } else { d.t("studio.st.inactive").to_string() };
        let fine = |text: String| (text, false);
        let rows = [
            ("cpu", fine(format!("{:.1}%", s.cpu))),
            ("memory", fine(format!("{:.1} MB", s.memory as f64 / MB))),
            ("disk", fine(if s.disk_free == 0 { "—".into() } else { format!("{:.1} GB", s.disk_free as f64 / MB / 1024.) })),
            ("fps", fine(format!("{:.2}", s.fps))),
            ("render", fine(format!("{:.1} ms", s.render_ms))),
            ("lagged", share(s.lagged)),
            ("skipped", share(s.skipped)),
            ("dropped", if d.live { share(s.dropped) } else { fine("—".into()) }),
            ("stream", fine(sent(d.live, s.stream_kbps, s.stream_bytes))),
            ("record", fine(sent(d.recording, s.record_kbps, s.record_bytes))),
        ];
        let rows = rows.into_iter().enumerate().map(|(i, (key, (text, bad)))| {
            div()
                .flex()
                .justify_between()
                .gap(px(10.))
                .py(px(8.))
                .text_size(px(13.))
                .line_height(px(18.))
                .when(i > 0, |r| r.border_t_1().border_color(line()))
                .child(div().text_color(mute()).child(d.t(&format!("studio.st.{key}"))))
                .child(div().flex_none().when(bad, |v| v.text_color(rgb(0xffb4b0))).child(text))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().id("stats").flex_1().min_h_0().overflow_y_scroll().px(px(16.)).py(px(8.)).children(rows))
            .child(foot().child(ok(d.t("studio.ok"))))
    }
}

// ---- Adding one

#[derive(Clone, Copy, PartialEq)]
enum Offer {
    Kind(&'static str),
    Scene,
    TrigglowScene,
    Overlay(Overlay),
}
impl Offer {
    fn drawing(self) -> &'static str {
        match self {
            Offer::Kind(k) => face(k).0,
            Offer::Overlay(o) => overlay_icon(o),
            _ => "scene",
        }
    }
    fn name(self, l: Locale) -> SharedString {
        match self {
            Offer::Kind(k) => tr(l, &format!("studio.src.{}", face(k).1)).into(),
            Offer::Scene => tr(l, "studio.src.scene").into(),
            Offer::TrigglowScene => tr(l, "studio.src.trigglowScene").into(),
            Offer::Overlay(o) => o.source_name().into(),
        }
    }
    fn about(self, l: Locale) -> SharedString {
        let key = match self {
            Offer::Kind(k) => face(k).1,
            Offer::Scene => "scene",
            Offer::TrigglowScene => "trigglowScene",
            Offer::Overlay(o) => o.id(),
        };
        tr(l, &format!("studio.desc.{key}")).into()
    }
}

struct Picker {
    desk: Entity<Desk>,
    locale: Locale,
    groups: [(SharedString, Vec<Offer>); 3],
    picked: Option<Offer>,
    search: Entity<Field>,
    name: Entity<Field>,
    /// One that is already in another scene, rather than a new one.
    again: bool,
    which: usize,
}
impl Picker {
    fn new(desk: Entity<Desk>, locale: Locale, groups: [(SharedString, Vec<Offer>); 3], window: &mut Window, cx: &mut Context<Self>) -> Picker {
        let search = cx.new(|cx| Field::new("", 80, window, cx));
        let name = cx.new(|cx| Field::new("", 80, window, cx));
        search.update(cx, |f, cx| {
            f.placeholder = tr(locale, "studio.pick.search").into();
            f.set_label(f.placeholder.clone());
            window.focus(&f.focus_handle(cx), cx);
        });
        name.update(cx, |f, _| f.set_label(tr(locale, "studio.sourceName").into()));
        for field in [&search, &name] {
            cx.subscribe_in(field, window, |w, _, e, window, cx| match e {
                FieldEvent::Entered => w.add(window, cx),
                FieldEvent::Typed => cx.notify(),
                FieldEvent::Done => {}
            })
            .detach();
        }
        Picker { desk, locale, groups, picked: None, search, name, again: false, which: 0 }
    }
    fn t(&self, key: &str) -> SharedString {
        tr(self.locale, key).into()
    }
    fn pick(&mut self, o: Offer, cx: &mut Context<Self>) {
        if self.picked != Some(o) {
            (self.picked, self.again, self.which) = (Some(o), false, 0);
            let name = o.name(self.locale);
            self.name.update(cx, |f, cx| f.put(&name, cx));
        }
        cx.notify();
    }
    /// Those there are already of what is picked.
    fn existing(&self, cx: &App) -> Vec<String> {
        let editor = &self.desk.read(cx).editor;
        let all = editor.existing().into_iter();
        let same = |n: &&str| match self.picked {
            Some(Offer::Kind(k)) => editor.source(n).is_some_and(|s| s.kind == k && s.trigglow.is_none()),
            Some(Offer::Scene) => editor.scene_named(n).is_some(),
            _ => false,
        };
        all.filter(same).map(str::to_owned).collect()
    }
    fn ready(&self, have: &[String]) -> bool {
        self.picked.is_some_and(|o| o != Offer::Scene || !have.is_empty())
    }
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let have = self.existing(cx);
        let Some(o) = self.picked.filter(|_| self.ready(&have)) else { return };
        let name = Some(self.name.read(cx).text().trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| o.name(self.locale).into());
        let again = have.get(self.which).filter(|_| self.again || o == Offer::Scene);
        let new = self.desk.update(cx, |d, cx| {
            d.edit(cx, |e| match (o, again) {
                (_, Some(old)) => {
                    e.add_existing(old);
                    None
                }
                (Offer::Kind(k), None) => e.add_source(k, &name),
                (Offer::Overlay(o), None) => {
                    e.add_overlay(o);
                    None
                }
                (Offer::TrigglowScene, None) => {
                    e.add_trigglow_scene(&name);
                    None
                }
                (Offer::Scene, None) => None,
            })
        });
        window.remove_window();
        // What it has to show comes next.
        if let Some(name) = new {
            let (desk, main) = (self.desk.clone(), self.desk.read(cx).window);
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| desk.update(cx, |d, cx| d.open_properties(&name, window, cx)));
            });
        }
    }

    fn tile(&self, o: Offer, cx: &mut Context<Self>) -> Stateful<Div> {
        let (on, name) = (self.picked == Some(o), o.name(self.locale));
        div()
            .id(name.clone())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .min_h(px(84.))
            .px(px(8.))
            .py(px(10.))
            .rounded(px(12.))
            .border_1()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(name.clone())
            .aria_selected(on)
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_color(rgb(ACCENT)))
            .map(|t| {
                if on {
                    t.bg(rgba(0x7452ee29)).border_color(rgb(ACCENT))
                } else {
                    t.bg(rgb(RAISED)).border_color(line()).hover(|s| s.border_color(line_strong()).bg(rgb(0x2d2933)))
                }
            })
            .on_click(cx.listener(move |w, e: &ClickEvent, window, cx| {
                let again = w.picked == Some(o) && matches!(e, ClickEvent::Keyboard(_));
                w.pick(o, cx);
                if e.click_count() == 2 || again {
                    w.add(window, cx);
                }
            }))
            .child(icon(o.drawing(), 22., rgb(ACCENT)))
            .child(div().w_full().text_center().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).child(name))
    }
    fn detail(&self, have: &[String], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let side = div().flex_none().w(px(300.)).flex().flex_col().gap(px(10.)).px(px(20.)).py(px(24.)).border_l_1().border_color(line()).bg(rgb(RAISED));
        let about = |text| div().text_size(px(13.)).line_height(px(20.)).text_color(mute()).child(text);
        let Some(o) = self.picked else { return side.child(about(self.t("studio.pick.empty"))) };
        let overlay = matches!(o, Offer::Overlay(_));
        let old = o == Offer::Scene || self.again && !have.is_empty();
        let half = |id: &'static str, key: &str, on: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .min_h(px(32.))
                .px(px(6.))
                .rounded(px(8.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_center()
                .font_weight(FontWeight::MEDIUM)
                .role(Role::RadioButton)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .focusable()
                .tab_stop(true)
                .focus_visible(|s| s.border_1().border_color(rgb(ACCENT)))
                .map(|d| if on { d.bg(rgb(PRIMARY)).text_color(rgb(0xffffff)) } else { d.text_color(mute()) })
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.again = id == "old";
                    cx.notify();
                }))
                .child(self.t(key))
        };
        let which = |window: &mut Window, cx: &mut Context<Self>| {
            let (me, called) = (cx.weak_entity(), self.t(if o == Offer::Scene { "studio.pick.whichScene" } else { "studio.audio.name" }));
            let names = have.iter().map(|n| n.clone().into()).collect();
            let list = choice("which", called.clone(), names, Some(self.which), !have.is_empty(), window, cx, move |i, _, cx| {
                let _ = me.update(cx, |w, cx| {
                    w.which = i;
                    cx.notify();
                });
            });
            div().mt(px(8.)).child(label(called)).child(list)
        };
        side.child(div().flex().items_center().justify_center().size(px(56.)).rounded(px(14.)).bg(rgba(0x7452ee24)).child(icon(o.drawing(), 28., rgb(ACCENT))))
            .child(div().text_size(px(17.)).line_height(px(23.)).font_weight(FontWeight::BOLD).child(o.name(self.locale)))
            .child(about(o.about(self.locale)))
            .when(!overlay && o != Offer::Scene && !have.is_empty(), |d| {
                let halves = [half("new", "studio.pick.new", !self.again, cx), half("old", "studio.pick.existing", self.again, cx)];
                d.child(div().mt(px(8.)).flex().gap(px(2.)).p(px(3.)).rounded(px(10.)).bg(rgb(DEEP)).border_1().border_color(line()).children(halves))
            })
            .when(old, |d| d.child(which(window, cx)))
            .when(!overlay && !old, |d| d.child(div().mt(px(8.)).child(label(self.t("studio.sourceName"))).child(self.name.clone())))
    }
}
impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let have = self.existing(cx);
        let wanted = self.search.read(cx).text().trim().to_lowercase();
        let found = |o: &Offer| wanted.is_empty() || format!("{} {}", o.name(self.locale), o.about(self.locale)).to_lowercase().contains(&wanted);
        let groups: Vec<_> = self
            .groups
            .iter()
            .filter_map(|(title, offers)| {
                let tiles: Vec<_> = offers.iter().copied().filter(found).map(|o| self.tile(o, cx)).collect();
                let title = div().mb(px(8.)).text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(mute()).child(title.clone());
                (!tiles.is_empty()).then(|| div().child(title).child(div().grid().grid_cols(4).gap(px(8.)).children(tiles)))
            })
            .collect();
        let nothing = groups.is_empty();
        let list = div().flex_1().min_w_0().flex().flex_col().child(div().flex_none().p(px(16.)).pb(px(12.)).child(self.search.clone())).child(
            div()
                .id("groups")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(16.))
                .pb(px(16.))
                .flex()
                .flex_col()
                .gap(px(18.))
                .children(groups)
                .when(nothing, |d| d.child(hint(self.t("studio.pick.none")))),
        );
        let ready = self.ready(&have);
        let detail = self.detail(&have, window, cx);
        div().size_full().flex().flex_col().child(div().flex_1().min_h_0().flex().child(list).child(detail)).child(
            foot()
                .child(btn("cancel", true).on_click(|_, window, _| window.remove_window()).child(self.t("studio.cancel")))
                .child(btn_primary("ok", ready).when(ready, |b| b.on_click(cx.listener(|w, _, window, cx| w.add(window, cx)))).child(self.t("studio.addSource"))),
        )
    }
}
