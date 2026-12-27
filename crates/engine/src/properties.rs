//! What can be changed in a source, a filter or an encoder, as the engine describes it.
use crate::ffi::*;
use serde_json::{Value, json};
use studio_core::studio::props::{Field, Property};
use studio_core::studio::scenes::own_brand;

/// Of `props`, with the values in `settings`; groups come flattened.
pub fn read(props: &Owned, settings: &Owned) -> Vec<Property> {
    let mut out = Vec::new();
    unsafe { walk(props.get(), settings.get(), &mut out) };
    out
}

unsafe fn walk(props: P, settings: P, out: &mut Vec<Property>) {
    unsafe {
        let mut p = obs_properties_first(props);
        while !p.is_null() && out.len() < 300 {
            if obs_property_visible(p) {
                if obs_property_get_type(p) == 12 {
                    walk(obs_property_group_content(p), settings, out);
                } else {
                    out.extend(one(p, settings));
                }
            }
            if !obs_property_next(&mut p) {
                break;
            }
        }
    }
}

unsafe fn one(p: P, settings: P) -> Option<Property> {
    unsafe {
        let kind = obs_property_get_type(p);
        let within = match kind {
            2 => obs_property_int_type(p),
            3 => obs_property_float_type(p),
            4 => obs_property_text_type(p),
            _ => 0,
        };
        let field = Field::of(kind, within)?;
        let name = text(obs_property_name(p));
        let key = c(&name);
        let key = key.as_ptr();
        let label = text(obs_property_description(p));
        let mut out = Property {
            label: own_brand(if label.is_empty() { &name } else { &label }),
            hint: own_brand(&text(obs_property_long_description(p))),
            field,
            enabled: obs_property_enabled(p),
            value: Value::Null,
            items: Vec::new(),
            range: (0., 0., 0.),
            folder: false,
            filter: String::new(),
            name,
        };
        out.value = match kind {
            1 => obs_data_get_bool(settings, key).into(),
            2 => {
                out.range = (obs_property_int_min(p).into(), obs_property_int_max(p).into(), obs_property_int_step(p).into());
                obs_data_get_int(settings, key).into()
            }
            3 => {
                out.range = (obs_property_float_min(p), obs_property_float_max(p), obs_property_float_step(p));
                obs_data_get_double(settings, key).into()
            }
            4 => text(obs_data_get_string(settings, key)).into(),
            5 => {
                out.folder = obs_property_path_type(p) == 2;
                out.filter = text(obs_property_path_filter(p));
                text(obs_data_get_string(settings, key)).into()
            }
            6 => {
                let format = obs_property_list_format(p);
                for i in 0..obs_property_list_item_count(p).min(500) {
                    let value = match format {
                        1 => obs_property_list_item_int(p, i).into(),
                        2 => obs_property_list_item_float(p, i).into(),
                        _ => text(obs_property_list_item_string(p, i)).into(),
                    };
                    out.items.push((value, own_brand(&text(obs_property_list_item_name(p, i)))));
                }
                match format {
                    1 => obs_data_get_int(settings, key).into(),
                    2 => obs_data_get_double(settings, key).into(),
                    _ => text(obs_data_get_string(settings, key)).into(),
                }
            }
            7 | 13 => obs_data_get_int(settings, key).into(),
            9 => Owned::new(obs_data_get_obj(settings, key), obs_data_release).map_or(json!({}), |d| Value::Object(read_data(d.get()))),
            10 => {
                out.filter = text(obs_property_editable_list_filter(p));
                read_data(settings).remove(&out.name).unwrap_or(json!([]))
            }
            _ => Value::Null,
        };
        Some(out)
    }
}

/// The devices a kind of capture can use: id and name.
pub fn devices(kind: &str) -> Vec<(String, String)> {
    choices(unsafe { obs_get_source_properties(c(kind).as_ptr()) }, "device_id")
}
/// What can be chosen for one of them.
pub(crate) fn choices(props: P, name: &str) -> Vec<(String, String)> {
    let Some(props) = Owned::new(props, obs_properties_destroy) else { return Vec::new() };
    let all = read(&props, &data(&json!({})));
    let list = all.into_iter().find(|p| p.name == name).map(|p| p.items).unwrap_or_default();
    list.into_iter().filter_map(|(id, name)| Some((id.as_str()?.to_owned(), name))).collect()
}
