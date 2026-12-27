//! Money the way each language writes it. The table comes from `scripts/money-table.mjs`.
use crate::locale::Locale;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Table {
    /// Decimals of the currencies that don't have two.
    digits: HashMap<String, usize>,
    locales: HashMap<String, Format>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Format {
    group: String,
    decimal: String,
    /// Fewest digits that get a thousands separator.
    min_group: usize,
    /// 12,34,567 instead of 1,234,567.
    indian: bool,
    /// "¤#" for a sign ("€") and for letters ("CHF").
    positive: [String; 2],
    negative: [String; 2],
    symbols: HashMap<String, String>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| serde_json::from_str(include_str!("money.json")).expect("money.json"));

fn grouped(digits: &str, f: &Format) -> String {
    if digits.len() < f.min_group {
        return digits.to_owned();
    }
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        let left = digits.len() - i;
        let cut = if f.indian { left == 3 || (left > 3 && (left - 3).is_multiple_of(2)) } else { left.is_multiple_of(3) };
        if i > 0 && cut {
            out.push_str(&f.group);
        }
        out.push(c);
    }
    out
}

/// `amount` in the currency's main unit (euros, not cents). An unknown code is shown as it is.
pub fn format_money(amount: f64, currency: &str, locale: Locale) -> String {
    let code = currency.to_uppercase();
    let f = &TABLE.locales[locale.tag()];
    let digits = TABLE.digits.get(&code).copied().unwrap_or(2);
    // Halves go up, as on the web (`format!` alone sends them to the even side).
    let scale = 10f64.powi(digits as i32);
    let number = format!("{:.digits$}", (amount.abs() * scale).round() / scale);
    let (whole, cents) = number.split_once('.').unwrap_or((&number, ""));
    let mut text = grouped(whole, f);
    if !cents.is_empty() {
        text.push_str(&f.decimal);
        text.push_str(cents);
    }
    let symbol = f.symbols.get(&code).unwrap_or(&code);
    let layout = if amount < 0.0 { &f.negative } else { &f.positive };
    // The side that touches the number decides whether a space is needed.
    let before = layout[0].find('¤') < layout[0].find('#');
    let touching = if before { symbol.chars().last() } else { symbol.chars().next() };
    let layout = &layout[usize::from(touching.is_some_and(char::is_alphabetic))];
    layout.replacen('#', &text, 1).replacen('¤', symbol, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_money_like_the_web() {
        let samples: Vec<(String, String, f64, String)> = serde_json::from_str(include_str!("money.samples.json")).unwrap();
        let wrong: Vec<_> =
            samples.iter().map(|(l, c, n, want)| (l, c, n, want, format_money(*n, c, Locale::from_tag(l).unwrap()))).filter(|(.., want, got)| *want != got).collect();
        assert!(samples.len() > 700 && wrong.is_empty(), "{} wrong: {:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
        assert_eq!(format_money(5.0, "zzz", Locale::En), "ZZZ\u{a0}5.00");
    }
}
