//! The app's language.

/// Languages the app ships (the same as the web).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Locale {
    En,
    Es,
    PtBr,
    Zh,
    Fr,
    It,
    De,
    Ru,
    Ko,
    Ja,
    Hi,
    Ca,
    Uk,
    CaValencia,
    Eu,
    Gl,
}

use Locale::*;

impl Locale {
    pub const ALL: [Locale; 16] = [En, Es, PtBr, Zh, Fr, It, De, Ru, Ko, Ja, Hi, Ca, Uk, CaValencia, Eu, Gl];

    pub fn tag(self) -> &'static str {
        match self {
            En => "en",
            Es => "es",
            PtBr => "pt-BR",
            Zh => "zh",
            Fr => "fr",
            It => "it",
            De => "de",
            Ru => "ru",
            Ko => "ko",
            Ja => "ja",
            Hi => "hi",
            Ca => "ca",
            Uk => "uk",
            CaValencia => "ca-valencia",
            Eu => "eu",
            Gl => "gl",
        }
    }

    /// Any language tag ("fr-CA", "pt_PT", "zh-Hans", "EN") → one the app ships; None when it is none of them.
    pub fn from_tag(raw: &str) -> Option<Locale> {
        let s = raw.trim().to_lowercase();
        if s.starts_with("ca") && s.contains("valencia") {
            return Some(CaValencia);
        }
        let two = s.get(..2)?;
        Locale::ALL.into_iter().find(|l| &l.tag()[..2] == two)
    }
}

/// What the saved settings keep about the language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalePrefs {
    /// Last language picked in the app or known for the account; None: never, follow the system.
    pub locale: Option<Locale>,
    /// `locale` was picked here and has not reached the account yet (signed out, or the save failed).
    pub pending: bool,
}

impl LocalePrefs {
    fn waiting(self) -> Option<Locale> {
        self.locale.filter(|_| self.pending)
    }

    /// The app's language, strongest first: a pick made here that the account has not got yet; the signed-in account's;
    /// the last one picked or seen here (what the signed-out screens keep showing); the system's; English.
    pub fn pick(self, account: Option<Locale>, os: Option<&str>) -> Locale {
        self.waiting().or(account).or(self.locale).or_else(|| Locale::from_tag(os?)).unwrap_or(En)
    }

    /// Signed in and the account's language just became known: the new prefs, and the language to save to the account
    /// (clear `pending` once that worked). `just_changed`: the user changed it right now in the dashboard, so it beats
    /// a waiting pick.
    pub fn reconcile(self, account: Option<Locale>, just_changed: bool) -> (LocalePrefs, Option<Locale>) {
        match (self.waiting(), account) {
            (Some(pick), a) if !just_changed && a != Some(pick) => (self, Some(pick)),
            (_, Some(a)) => (LocalePrefs { locale: Some(a), pending: false }, None),
            _ => (self, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: LocalePrefs = LocalePrefs { locale: None, pending: false };
    const SAVED: LocalePrefs = LocalePrefs { locale: Some(Fr), pending: false };
    const WAITING: LocalePrefs = LocalePrefs { locale: Some(Fr), pending: true };

    #[test]
    fn maps_language_tags_to_the_shipped_set() {
        for (tag, want) in [("fr-CA", Fr), ("pt_PT", PtBr), ("zh-Hans-CN", Zh), (" DE ", De), ("en-GB", En)] {
            assert_eq!(Locale::from_tag(tag), Some(want), "{tag}");
        }
        for l in Locale::ALL {
            assert_eq!(Locale::from_tag(l.tag()), Some(l));
        }
        for bad in ["ar", "nl-NL", "", "日本"] {
            assert_eq!(Locale::from_tag(bad), None, "{bad}");
        }
    }

    #[test]
    fn with_nothing_picked_the_system_decides() {
        for (os, want) in [("es-MX", Es), ("ar-SA", En), ("ja-JP", Ja), ("uk-UA", Uk), ("ca-ES-valencia", CaValencia), ("eu-ES", Eu), ("gl-ES", Gl)] {
            assert_eq!(NONE.pick(None, Some(os)), want, "{os}");
        }
        assert_eq!(NONE.pick(None, None), En);
    }

    #[test]
    fn a_pick_beats_the_system_the_account_beats_an_old_pick_and_a_new_pick_beats_the_account() {
        assert_eq!(WAITING.pick(None, Some("en-US")), Fr);
        assert_eq!(SAVED.pick(None, Some("en-US")), Fr);
        assert_eq!(SAVED.pick(Some(De), Some("en-US")), De);
        assert_eq!(NONE.pick(Some(It), Some("en-US")), It);
        assert_eq!(WAITING.pick(Some(De), Some("en-US")), Fr);
    }

    #[test]
    fn a_waiting_pick_is_pushed_until_the_account_has_it() {
        assert_eq!(WAITING.reconcile(Some(En), false), (WAITING, Some(Fr)));
        assert_eq!(WAITING.reconcile(None, false), (WAITING, Some(Fr)));
        assert_eq!(WAITING.reconcile(Some(Fr), false), (SAVED, None));
    }

    #[test]
    fn otherwise_the_account_language_is_remembered_and_never_pushed() {
        let de = LocalePrefs { locale: Some(De), pending: false };
        assert_eq!(SAVED.reconcile(Some(De), false), (de, None));
        assert_eq!(NONE.reconcile(Some(De), false), (de, None));
        assert_eq!(SAVED.reconcile(None, false), (SAVED, None));
        assert_eq!(NONE.reconcile(None, false), (NONE, None));
        // Just changed in the dashboard: beats a pick still waiting.
        assert_eq!(WAITING.reconcile(Some(De), true), (de, None));
    }
}
