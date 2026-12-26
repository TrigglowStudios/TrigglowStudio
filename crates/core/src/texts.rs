//! Every text of the app, one file per language in `texts/`.
use crate::locale::Locale;
use std::collections::HashMap;
use std::sync::OnceLock;

fn raw(locale: Locale) -> &'static str {
    macro_rules! texts {
        ($($name:ident $file:literal),*) => { match locale { $(Locale::$name => include_str!(concat!("../texts/", $file, ".json"))),* } };
    }
    texts!(En "en", Es "es", PtBr "pt-BR", Zh "zh", Fr "fr", It "it", De "de", Ru "ru", Ko "ko", Ja "ja", Hi "hi", Ca "ca", Uk "uk", CaValencia "ca-valencia", Eu "eu", Gl "gl")
}

fn all(locale: Locale) -> &'static HashMap<String, String> {
    static TEXTS: [OnceLock<HashMap<String, String>>; Locale::ALL.len()] = [const { OnceLock::new() }; Locale::ALL.len()];
    TEXTS[locale as usize].get_or_init(|| serde_json::from_str(raw(locale)).expect("texts"))
}

/// The text in that language, else in English; a key that doesn't exist shows itself.
pub fn tr(locale: Locale, key: &str) -> &str {
    let found = |l| all(l).get(key).map(String::as_str);
    found(locale).or_else(|| found(Locale::En)).unwrap_or(key)
}

/// With its `{name}`s filled in.
pub fn tr_with(locale: Locale, key: &str, vars: &[(&str, &str)]) -> String {
    let text = tr(locale, key);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        match after.split_once('}').and_then(|(name, tail)| Some((vars.iter().find(|(n, _)| *n == name)?.1, tail))) {
            Some((value, tail)) => {
                out.push_str(value);
                rest = tail;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text_with_the_same_gaps() {
        let gaps = |s: &str| {
            let mut names: Vec<String> = s.split('{').skip(1).filter_map(|p| Some(p.split_once('}')?.0.to_owned())).collect();
            names.sort();
            names.dedup();
            names
        };
        let en = all(Locale::En);
        for l in Locale::ALL {
            assert_eq!(all(l).len(), en.len(), "{l:?}");
            for (key, text) in en {
                assert_eq!(gaps(&all(l)[key]), gaps(text), "{l:?} {key}");
            }
        }
    }

    #[test]
    fn fills_what_it_knows() {
        assert_eq!(tr_with(Locale::Es, "app.clip.title", &[]), tr(Locale::Es, "app.clip.title"));
        assert_eq!(tr_with(Locale::Es, "{a} {b", &[("a", "{b}")]), "{b} {b");
        assert_eq!(tr(Locale::Es, "nope"), "nope");
    }
}
