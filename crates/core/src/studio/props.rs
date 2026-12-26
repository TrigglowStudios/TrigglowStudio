//! The engine's properties, for the window that edits a source, a filter or an encoder: which field each one is, and
//! which values may go back.
use super::list;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Bool,
    Int,
    Float,
    Slider,
    Text,
    Password,
    TextArea,
    Info,
    Path,
    List,
    Color,
    ColorAlpha,
    Font,
    Button,
    Files,
}

/// One of them, to be drawn and changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: String,
    pub label: String,
    pub hint: String,
    pub field: Field,
    pub enabled: bool,
    pub value: Value,
    /// Of a list: each value and what it is called.
    pub items: Vec<(Value, String)>,
    /// Of a number: least, most and step.
    pub range: (f64, f64, f64),
    /// A path to a folder, not to a file.
    pub folder: bool,
    /// Which files, as [`file_filters`] reads it.
    pub filter: String,
}

impl Field {
    /// From `obs_property_type` and the kind within it; None: not shown.
    pub fn of(kind: u32, within: u32) -> Option<Field> {
        Some(match (kind, within) {
            (1, _) => Field::Bool,
            (2 | 3, 1) => Field::Slider,
            (2, _) => Field::Int,
            (3, _) => Field::Float,
            (4, 1) => Field::Password,
            (4, 2) => Field::TextArea,
            (4, 3) => Field::Info,
            (4, _) => Field::Text,
            (5, _) => Field::Path,
            (6, _) => Field::List,
            (7, _) => Field::Color,
            (8, _) => Field::Button,
            (9, _) => Field::Font,
            (10, _) => Field::Files,
            (13, _) => Field::ColorAlpha,
            _ => return None, // frame rate, group
        })
    }

    /// The value for the engine, if it has the shape this field needs.
    pub fn clean(self, v: &Value) -> Option<Value> {
        let text = |v: &Value, max| v.as_str().map(|s| super::cut16(s, max).to_owned());
        let whole = |v: &Value, min: f64, max: f64| v.as_f64().map(|n| n.clamp(min, max).round() as u64);
        match self {
            Field::Bool => v.as_bool().map(Value::from),
            Field::Int => v.as_f64().map(|n| json!(n.round() as i64)),
            Field::Float | Field::Slider => v.is_number().then(|| v.clone()),
            Field::Text | Field::Password | Field::TextArea | Field::Path => text(v, 10_000).map(Value::from),
            Field::List => (v.is_string() || v.is_number()).then(|| v.clone()),
            Field::Color | Field::ColorAlpha => whole(v, 0., u32::MAX as f64).map(Value::from),
            Field::Font => {
                let face = text(&v["face"], 100).filter(|f| !f.is_empty())?;
                let (style, flags) = (text(&v["style"], 50).unwrap_or_default(), whole(&v["flags"], 0., 15.).unwrap_or(0));
                Some(json!({ "face": face, "style": style, "size": whole(&v["size"], 4., 1000.)?, "flags": flags }))
            }
            Field::Files => {
                let files = v.as_array().map(|_| list(v))?.iter().take(1000);
                let files = files.filter_map(|f| Some(json!({ "value": text(&f["value"], 2000).filter(|p| !p.is_empty())?, "selected": false, "hidden": f["hidden"] == true })));
                Some(files.collect())
            }
            Field::Info | Field::Button => None,
        }
    }
}

/// "Images (*.png *.jpg);;All files (*.*)": each name with its endings, none meaning any.
pub fn file_filters(filter: &str) -> Vec<(String, Vec<String>)> {
    let one = |part: &str| {
        let (name, rest) = part.trim().strip_suffix(')')?.rsplit_once('(')?;
        let mut any = false;
        let endings = rest.split_whitespace().filter_map(|x| {
            any |= x == "*" || x == "*.*";
            x.strip_prefix("*.").filter(|e| (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        });
        let endings: Vec<_> = endings.map(str::to_owned).collect();
        let name = super::cut16(name.trim(), 80);
        (any || !endings.is_empty()).then(|| (name.to_owned(), if any { Vec::new() } else { endings }))
    };
    filter.split(";;").filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_of_each_property() {
        for (kind, within, field) in
            [(1, 0, Field::Bool), (2, 1, Field::Slider), (4, 2, Field::TextArea), (4, 3, Field::Info), (9, 0, Field::Font), (10, 0, Field::Files), (13, 0, Field::ColorAlpha)]
        {
            assert_eq!(Field::of(kind, within), Some(field));
        }
        assert_eq!((Field::of(11, 0), Field::of(12, 0)), (None, None));
    }

    #[test]
    fn only_values_of_the_right_shape() {
        let clean = |f: Field, v: Value| f.clean(&v);
        assert_eq!(clean(Field::Int, json!(3.6)), Some(json!(4)));
        assert_eq!(clean(Field::Int, json!("3")), None);
        assert_eq!(clean(Field::Color, json!(-5)), Some(json!(0)));
        assert_eq!(clean(Field::Color, json!(0x1_ffff_ffff_u64)), Some(json!(u32::MAX)));
        assert_eq!(
            clean(Field::Font, json!({ "face": "Arial", "size": 2, "style": "Bold", "flags": 99 })),
            Some(json!({ "face": "Arial", "style": "Bold", "size": 4, "flags": 15 }))
        );
        assert_eq!(clean(Field::Font, json!({ "size": 20 })), None);
        assert_eq!(
            clean(Field::Files, json!([{ "value": "C:/a.png", "selected": true }, { "value": "" }, "junk", { "value": "C:/b.png", "hidden": true }])),
            Some(json!([{ "value": "C:/a.png", "selected": false, "hidden": false }, { "value": "C:/b.png", "selected": false, "hidden": true }]))
        );
        assert_eq!((clean(Field::Info, json!("x")), clean(Field::Button, json!(true))), (None, None));
    }

    #[test]
    fn filters_of_files() {
        let read = file_filters("Image Files (*.bmp *.tga *.png);;All Files (*.*)");
        assert_eq!(read, [("Image Files".to_owned(), ["bmp", "tga", "png"].map(str::to_owned).to_vec()), ("All Files".to_owned(), Vec::new())]);
        assert!(file_filters("").is_empty());
    }
}
