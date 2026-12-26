//! Trigglow data written straight into OBS text sources (latest follower/sub/donation, quest and goal progress): no
//! browser source, no overlay.
use crate::locale::Locale;
use crate::money::format_money;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BindingId {
    LatestFollower,
    LatestSub,
    LatestDonation,
    /// A quest or community goal, by its id.
    Widget(String),
}

impl BindingId {
    pub fn parse(raw: &str) -> Option<BindingId> {
        Some(match raw {
            "latest_follower" => BindingId::LatestFollower,
            "latest_sub" => BindingId::LatestSub,
            "latest_donation" => BindingId::LatestDonation,
            _ => BindingId::Widget(raw.strip_prefix("widget:").filter(|id| is_widget_id(id))?.to_owned()),
        })
    }

    pub fn default_template(&self) -> &'static str {
        match self {
            BindingId::LatestDonation => "{name} · {amount}",
            BindingId::Widget(_) => "{title}: {current}/{target} ({percent}%)",
            _ => "{name}",
        }
    }

    pub fn default_source_name(&self, widget_title: Option<&str>) -> String {
        match self {
            BindingId::LatestFollower => "Trigglow Latest Follower".into(),
            BindingId::LatestSub => "Trigglow Latest Subscriber".into(),
            BindingId::LatestDonation => "Trigglow Latest Donation".into(),
            BindingId::Widget(_) => {
                let name: String = format!("Trigglow {}", widget_title.unwrap_or("Progress")).chars().take(60).collect();
                clean_source_name(&name).unwrap_or_else(|| "Trigglow Progress".into())
            }
        }
    }
}

fn is_widget_id(id: &str) -> bool {
    (1..=80).contains(&id.len()) && crate::is_token(id, "", id.len())
}

impl std::fmt::Display for BindingId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            BindingId::LatestFollower => f.write_str("latest_follower"),
            BindingId::LatestSub => f.write_str("latest_sub"),
            BindingId::LatestDonation => f.write_str("latest_donation"),
            BindingId::Widget(id) => write!(f, "widget:{id}"),
        }
    }
}

/// OBS input names: printable, trimmed, 1 to 100 characters.
pub fn clean_source_name(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| !c.is_ascii_control()).collect();
    let s = s.trim();
    (!s.is_empty() && crate::len16(s) <= 100).then(|| s.to_owned())
}

pub fn is_valid_template(raw: &str) -> bool {
    !raw.is_empty() && crate::len16(raw) <= 200
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextBinding {
    pub id: BindingId,
    /// Name of the OBS text input that gets the text.
    pub source: String,
    pub template: String,
}

/// Reads the saved bindings, dropping anything invalid; one per id.
pub fn normalize_bindings(raw: &Value) -> Vec<TextBinding> {
    let mut out: Vec<TextBinding> = Vec::new();
    for b in raw.as_array().into_iter().flatten() {
        let text = |key: &str| b.get(key).and_then(Value::as_str);
        let (Some(id), Some(source), Some(template)) =
            (text("id").and_then(BindingId::parse), text("source").and_then(clean_source_name), text("template").filter(|t| is_valid_template(t)))
        else {
            continue;
        };
        if out.len() < 30 && !out.iter().any(|o| o.id == id) {
            out.push(TextBinding { id, source, template: template.to_owned() });
        }
    }
    out
}

/// A quest or community goal, as the overlay widgets endpoint reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Widget {
    pub widget_id: String,
    pub kind: String,
    pub title: String,
    pub current: f64,
    pub target: f64,
    pub ratio: f64,
    pub metric: String,
    pub currency: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextData {
    pub follower: Option<String>,
    pub sub: Option<String>,
    /// (name, amount already written as money)
    pub donation: Option<(String, String)>,
    pub widgets: Vec<Widget>,
}

/// The name of a donor who gave none.
pub fn anonymous(locale: Locale) -> &'static str {
    match locale {
        Locale::Es | Locale::Gl => "Anónimo",
        Locale::PtBr => "Anônimo",
        Locale::Fr => "Anonyme",
        Locale::De => "Anonym",
        Locale::It => "Anonimo",
        Locale::Zh | Locale::Ja => "匿名",
        Locale::Ru => "Аноним",
        Locale::Uk => "Анонім",
        Locale::Ko => "익명",
        Locale::Hi => "अनाम",
        Locale::Ca | Locale::CaValencia => "Anònim",
        Locale::Eu => "Anonimoa",
        Locale::En => "Anonymous",
    }
}

/// `{key}` → value; unknown keys become empty so a typo never leaks braces onto the stream.
pub fn render_template(template: &str, vars: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let key_len = after[1..].find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(after.len() - 1);
        if key_len > 0 && after[1 + key_len..].starts_with('}') {
            let key = &after[1..=key_len];
            out.push_str(vars.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| v));
            rest = &after[key_len + 2..];
        } else {
            out.push('{');
            rest = &after[1..];
        }
    }
    out + rest
}

/// Values for a binding, or None while there is no data yet (nothing is written then).
pub fn vars_for(id: &BindingId, data: &TextData, locale: Locale) -> Option<Vec<(&'static str, String)>> {
    let name = |n: &Option<String>| n.clone().map(|n| vec![("name", n)]);
    let id = match id {
        BindingId::LatestFollower => return name(&data.follower),
        BindingId::LatestSub => return name(&data.sub),
        BindingId::LatestDonation => return data.donation.clone().map(|(n, amount)| vec![("name", n), ("amount", amount)]),
        BindingId::Widget(id) => id,
    };
    let w = data.widgets.iter().find(|w| w.widget_id == *id)?;
    let show = |n: f64| {
        if w.metric == "donations" { format_money(n / 100.0, w.currency.as_deref().unwrap_or("eur"), locale) } else { format!("{:.0}", n.round()) }
    };
    let ratio = w.ratio.clamp(0.0, 1.0);
    let filled = (ratio * 10.0).round() as usize;
    Some(vec![
        ("title", w.title.clone()),
        ("current", show(w.current)),
        ("target", show(w.target)),
        ("remaining", show((w.target - w.current).max(0.0))),
        ("percent", format!("{:.0}", (ratio * 100.0).round())),
        ("bar", "█".repeat(filled) + &"░".repeat(10 - filled)),
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStatus {
    Ok,
    /// OBS has no source with that name.
    Missing,
    NoData,
    Offline,
    Error,
}

/// One text to write into OBS; the answer goes to [`TextSources::wrote`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextWrite {
    pub id: BindingId,
    pub source: String,
    pub text: String,
}

/// The bindings and what OBS already shows. It decides what to write; the app does the asking and the writing.
#[derive(Default)]
pub struct TextSources {
    pub bindings: Vec<TextBinding>,
    pub widgets: Vec<Widget>,
    status: HashMap<BindingId, TextStatus>,
    values: HashMap<BindingId, String>,
    /// OBS source → text last written there.
    last: HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKind {
    Latest,
    Quest,
    Goal,
}

impl TextSources {
    pub fn new(bindings: Vec<TextBinding>) -> TextSources {
        TextSources { bindings, ..Default::default() }
    }
    pub fn status(&self, id: &BindingId) -> Option<TextStatus> {
        self.status.get(id).copied()
    }
    pub fn value(&self, id: &BindingId) -> Option<&str> {
        self.values.get(id).map(String::as_str)
    }

    pub fn add(&mut self, binding: TextBinding) {
        if !self.bindings.iter().any(|b| b.id == binding.id) {
            self.bindings.push(binding);
        }
    }
    pub fn update(&mut self, id: &BindingId, source: Option<String>, template: Option<String>) {
        if let Some(b) = self.bindings.iter_mut().find(|b| b.id == *id) {
            b.source = source.unwrap_or_else(|| std::mem::take(&mut b.source));
            b.template = template.unwrap_or_else(|| std::mem::take(&mut b.template));
        }
        self.forget_written();
    }
    pub fn remove(&mut self, id: &BindingId) {
        self.bindings.retain(|b| b.id != *id);
        self.status.remove(id);
        self.values.remove(id);
    }
    /// The sources in OBS may have changed: write everything again.
    pub fn forget_written(&mut self) {
        self.last.clear();
    }

    /// The server could not be asked.
    pub fn fetch_failed(&mut self) {
        self.status = self.bindings.iter().map(|b| (b.id.clone(), TextStatus::Error)).collect();
    }

    /// New data: what has to be written into OBS. `force` also writes what hasn't changed.
    pub fn refresh(&mut self, data: TextData, connected: bool, force: bool, locale: Locale) -> Vec<TextWrite> {
        let mut writes = Vec::new();
        for b in &self.bindings {
            let Some(vars) = vars_for(&b.id, &data, locale) else {
                self.status.insert(b.id.clone(), TextStatus::NoData);
                continue;
            };
            let text = render_template(&b.template, &vars);
            self.values.insert(b.id.clone(), text.clone());
            if !connected {
                self.status.insert(b.id.clone(), TextStatus::Offline);
            } else if force || self.last.get(&b.source) != Some(&text) || self.status.get(&b.id) != Some(&TextStatus::Ok) {
                writes.push(TextWrite { id: b.id.clone(), source: b.source.clone(), text });
            }
        }
        self.widgets = data.widgets;
        writes
    }

    pub fn wrote(&mut self, write: TextWrite, result: TextStatus) {
        if result == TextStatus::Ok {
            self.last.insert(write.source, write.text);
        } else {
            self.last.remove(&write.source);
        }
        self.status.insert(write.id, result);
    }

    /// What can be added: the three latest values (the app names them) plus every quest and goal, with its title.
    pub fn available(&self) -> Vec<(BindingId, BindingKind, Option<&str>)> {
        let latest = [BindingId::LatestFollower, BindingId::LatestSub, BindingId::LatestDonation].map(|id| (id, BindingKind::Latest, None));
        let widgets = self.widgets.iter().filter(|w| is_widget_id(&w.widget_id)).map(|w| {
            let kind = if w.kind == "goal" { BindingKind::Goal } else { BindingKind::Quest };
            (BindingId::Widget(w.widget_id.clone()), kind, Some(w.title.as_str()))
        });
        latest.into_iter().chain(widgets).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data(widgets: Vec<Widget>) -> TextData {
        TextData { follower: Some("Ana".into()), sub: None, donation: Some(("Bo".into(), "5,00 €".into())), widgets }
    }
    fn widget(id: &str, kind: &str, title: &str, current: f64, target: f64, metric: &str) -> Widget {
        Widget { widget_id: id.into(), kind: kind.into(), title: title.into(), current, target, ratio: current / target, metric: metric.into(), currency: Some("eur".into()) }
    }
    fn goal(id: &str) -> BindingId {
        BindingId::Widget(id.into())
    }
    fn binding(id: BindingId, source: &str) -> TextBinding {
        TextBinding { id, source: source.into(), template: "{name}".into() }
    }

    #[test]
    fn templates_fill_known_placeholders_and_blank_unknown_ones() {
        let vars = [("name", "Bo".to_owned()), ("amount", "5 €".to_owned())];
        assert_eq!(render_template("{name} · {amount}", &vars), "Bo · 5 €");
        assert_eq!(render_template("{name} {oops}!", &vars), "Bo !");
        assert_eq!(render_template("{ {name {} {{name}} ñ{", &vars), "{ {name {} {Bo} ñ{");
    }

    #[test]
    fn ids_and_source_names_are_validated() {
        for ok in ["latest_follower", "latest_sub", "latest_donation", "widget:abc-123"] {
            assert_eq!(BindingId::parse(ok).unwrap().to_string(), ok);
        }
        for bad in ["widget:", "widget:a b", "x", &format!("widget:{}", "a".repeat(90))] {
            assert_eq!(BindingId::parse(bad), None, "{bad}");
        }
        assert_eq!(clean_source_name("  Mi texto\n").as_deref(), Some("Mi texto"));
        assert_eq!(clean_source_name(""), None);
        assert_eq!(clean_source_name(&"x".repeat(101)), None);
        assert_eq!(goal("g").default_source_name(Some("Meta de subs")), "Trigglow Meta de subs");
    }

    #[test]
    fn goals_have_counts_percent_bar_and_remaining_and_money_for_donations() {
        let d = data(vec![widget("g1", "goal", "Sub goal", 7.0, 20.0, "subs"), widget("g2", "goal", "Tips", 2500.0, 10000.0, "donations")]);
        let all = "{title}|{current}|{target}|{remaining}|{percent}|{bar}";
        let show = |id: &str| render_template(all, &vars_for(&goal(id), &d, Locale::En).unwrap());
        assert_eq!(show("g1"), "Sub goal|7|20|13|35|████░░░░░░");
        assert_eq!(show("g2"), "Tips|€25.00|€100.00|€75.00|25|███░░░░░░░");
        assert_eq!(vars_for(&goal("nope"), &d, Locale::En), None);
        assert_eq!(vars_for(&BindingId::LatestSub, &d, Locale::En), None); // no subscriber yet: nothing to write
    }

    #[test]
    fn writes_a_binding_once_and_again_only_when_the_text_changes() {
        let mut ts = TextSources::new(vec![binding(BindingId::LatestFollower, "Follower")]);
        ts.add(binding(BindingId::LatestFollower, "Twice"));
        let writes = ts.refresh(data(vec![]), true, false, Locale::En);
        assert_eq!(writes, [TextWrite { id: BindingId::LatestFollower, source: "Follower".into(), text: "Ana".into() }]);
        ts.wrote(writes[0].clone(), TextStatus::Ok);
        assert_eq!((ts.status(&BindingId::LatestFollower), ts.value(&BindingId::LatestFollower)), (Some(TextStatus::Ok), Some("Ana")));
        assert!(ts.refresh(data(vec![]), true, false, Locale::En).is_empty());
        assert_eq!(ts.refresh(data(vec![]), true, true, Locale::En).len(), 1); // forced
        assert_eq!(ts.refresh(TextData { follower: Some("Eva".into()), ..data(vec![]) }, true, false, Locale::En)[0].text, "Eva");
        ts.update(&BindingId::LatestFollower, None, Some("¡{name}!".into()));
        let again = ts.refresh(data(vec![]), true, false, Locale::En);
        assert_eq!((again[0].source.as_str(), again[0].text.as_str()), ("Follower", "¡Ana!"));
    }

    #[test]
    fn reports_missing_sources_no_data_offline_and_errors() {
        let mut ts = TextSources::new(vec![binding(BindingId::LatestFollower, "Nope"), binding(BindingId::LatestSub, "Subs")]);
        let writes = ts.refresh(data(vec![]), true, true, Locale::En);
        assert_eq!(writes.len(), 1);
        ts.wrote(writes[0].clone(), TextStatus::Missing);
        assert_eq!(ts.status(&BindingId::LatestFollower), Some(TextStatus::Missing));
        assert_eq!(ts.status(&BindingId::LatestSub), Some(TextStatus::NoData));
        assert_eq!(ts.refresh(data(vec![]), true, false, Locale::En).len(), 1); // tried again
        assert!(ts.refresh(data(vec![]), false, true, Locale::En).is_empty());
        assert_eq!(ts.status(&BindingId::LatestFollower), Some(TextStatus::Offline));
        ts.fetch_failed();
        assert_eq!(ts.status(&BindingId::LatestSub), Some(TextStatus::Error));
    }

    #[test]
    fn offers_the_latest_values_plus_quests_and_goals() {
        let mut ts = TextSources::default();
        ts.refresh(data(vec![widget("q1", "quest", "Chat 100", 1.0, 100.0, "messages"), widget("g1", "goal", "Goal", 1.0, 2.0, "subs")]), true, true, Locale::En);
        let got: Vec<_> = ts.available().into_iter().map(|(id, kind, title)| (id.to_string(), kind, title.map(str::to_owned))).collect();
        use BindingKind::*;
        assert_eq!(
            got,
            [
                ("latest_follower".into(), Latest, None),
                ("latest_sub".into(), Latest, None),
                ("latest_donation".into(), Latest, None),
                ("widget:q1".into(), Quest, Some("Chat 100".into())),
                ("widget:g1".into(), Goal, Some("Goal".into())),
            ]
        );
    }

    #[test]
    fn saved_bindings_keep_valid_ones_and_drop_junk_and_duplicates() {
        let out = normalize_bindings(&json!([
            { "id": "latest_follower", "source": " Followers ", "template": "{name}" },
            { "id": "latest_follower", "source": "Dup", "template": "{name}" },
            { "id": "nope", "source": "X", "template": "{name}" },
            { "id": "latest_sub", "source": "", "template": "{name}" },
            { "id": "widget:g1", "source": "Goal", "template": "{percent}%" },
            null,
        ]));
        assert_eq!(out, [binding(BindingId::LatestFollower, "Followers"), TextBinding { id: goal("g1"), source: "Goal".into(), template: "{percent}%".into() }]);
        assert!(normalize_bindings(&json!("x")).is_empty());
    }
}
