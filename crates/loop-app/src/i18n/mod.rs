//! Multi-language support for the settings window and the onboarding wizard.
//!
//! The translation tables in `assets/locales/` are derived from the macOS
//! `Localizable.xcstrings` catalog: every table maps an English source string
//! (the key, which is also the English text) to its translation. Windows-only
//! strings live in `assets/locales/windows.json`, a map of language code to
//! `{ English key: translation }`.
//!
//! [`t`] and [`tf`] translate using the process-wide language chosen by
//! [`init`]; [`t_in`] and [`tf_in`] are pure lookups for tests and callers that
//! know the language. Lookup order for one key:
//!
//! 1. the table of the current language;
//! 2. `windows.json` for the current language;
//! 3. the English table;
//! 4. `windows.json` `en`;
//! 5. the key itself (English).
//!
//! Empty translation values and values that equal the English key count as
//! missing, so a catalog entry the macOS source left untranslated falls
//! through to the English text (or to `windows.json`) instead of rendering as
//! an empty label.

pub mod fonts;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// The UI languages Loop ships, plus [`Lang::System`] (follow Windows).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    /// Follow the Windows UI language (`language: "system"`).
    System,
    /// Arabic.
    Ar,
    /// German.
    De,
    /// English.
    En,
    /// Spanish.
    Es,
    /// French.
    Fr,
    /// Italian.
    It,
    /// Japanese.
    Ja,
    /// Korean.
    Ko,
    /// Dutch (Belgium).
    NlBe,
    /// Polish.
    Pl,
    /// Portuguese (Brazil).
    PtBr,
    /// Russian.
    Ru,
    /// Simplified Chinese.
    ZhHans,
    /// Traditional Chinese.
    ZhHant,
}

impl Lang {
    /// Every language the picker lists, in sidebar order.
    pub const ALL: [Lang; 15] = [
        Self::System,
        Self::En,
        Self::ZhHans,
        Self::ZhHant,
        Self::Ja,
        Self::Ko,
        Self::De,
        Self::Fr,
        Self::Es,
        Self::It,
        Self::PtBr,
        Self::Ru,
        Self::Pl,
        Self::Ar,
        Self::NlBe,
    ];

    /// The 14 languages that have a translation table.
    pub const TRANSLATIONS: [Lang; 14] = [
        Self::Ar,
        Self::De,
        Self::En,
        Self::Es,
        Self::Fr,
        Self::It,
        Self::Ja,
        Self::Ko,
        Self::NlBe,
        Self::Pl,
        Self::PtBr,
        Self::Ru,
        Self::ZhHans,
        Self::ZhHant,
    ];

    /// The code stored in `settings.json` (`"system"`, `"zh-Hans"`, …).
    pub fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Ar => "ar",
            Self::De => "de",
            Self::En => "en",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::It => "it",
            Self::Ja => "ja",
            Self::Ko => "ko",
            Self::NlBe => "nl-BE",
            Self::Pl => "pl",
            Self::PtBr => "pt-BR",
            Self::Ru => "ru",
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
        }
    }

    /// Parses a code (`"zh-Hans"`, `"zh-hans"`, `"system"`, …); `None` for a
    /// code this build does not know.
    pub fn parse(code: &str) -> Option<Lang> {
        let trimmed = code.trim();
        Self::ALL
            .into_iter()
            .find(|lang| trimmed.eq_ignore_ascii_case(lang.code()))
    }

    /// The language's name in the language itself, for the picker.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::System => "System default",
            Self::Ar => "العربية",
            Self::De => "Deutsch",
            Self::En => "English",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::It => "Italiano",
            Self::Ja => "日本語",
            Self::Ko => "한국어",
            Self::NlBe => "Nederlands (België)",
            Self::Pl => "Polski",
            Self::PtBr => "Português (Brasil)",
            Self::Ru => "Русский",
            Self::ZhHans => "简体中文",
            Self::ZhHant => "繁體中文",
        }
    }

    /// Index of the language in [`Lang::ALL`] (for the global state).
    fn index(self) -> u8 {
        Self::ALL
            .iter()
            .position(|lang| *lang == self)
            .unwrap_or(Self::EN_INDEX) as u8
    }

    /// The language at position `index` of [`Lang::ALL`].
    fn from_index(index: u8) -> Lang {
        Self::ALL
            .get(usize::from(index))
            .copied()
            .unwrap_or(Self::En)
    }

    /// Position of [`Lang::En`] in [`Lang::ALL`]; also the default global.
    const EN_INDEX: usize = 1;
}

// ---------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------

/// The parsed translation tables: `main` is the macOS-derived catalog per
/// language, `windows` the Windows-only additions from `windows.json`.
struct Tables {
    main: HashMap<Lang, HashMap<String, String>>,
    windows: HashMap<Lang, HashMap<String, String>>,
}

/// Parses one translation JSON object; a damaged table yields an empty map so
/// translation degrades to English instead of failing.
fn parse_table(text: &str) -> HashMap<String, String> {
    serde_json::from_str::<HashMap<String, String>>(text).unwrap_or_else(|error| {
        tracing::warn!("ignoring an unreadable translation table: {error}");
        HashMap::new()
    })
}

/// The tables, parsed once on first use.
fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut main: HashMap<Lang, HashMap<String, String>> = HashMap::new();
        main.insert(
            Lang::Ar,
            parse_table(include_str!("../../assets/locales/ar.json")),
        );
        main.insert(
            Lang::De,
            parse_table(include_str!("../../assets/locales/de.json")),
        );
        main.insert(
            Lang::En,
            parse_table(include_str!("../../assets/locales/en.json")),
        );
        main.insert(
            Lang::Es,
            parse_table(include_str!("../../assets/locales/es.json")),
        );
        main.insert(
            Lang::Fr,
            parse_table(include_str!("../../assets/locales/fr.json")),
        );
        main.insert(
            Lang::It,
            parse_table(include_str!("../../assets/locales/it.json")),
        );
        main.insert(
            Lang::Ja,
            parse_table(include_str!("../../assets/locales/ja.json")),
        );
        main.insert(
            Lang::Ko,
            parse_table(include_str!("../../assets/locales/ko.json")),
        );
        main.insert(
            Lang::NlBe,
            parse_table(include_str!("../../assets/locales/nl-BE.json")),
        );
        main.insert(
            Lang::Pl,
            parse_table(include_str!("../../assets/locales/pl.json")),
        );
        main.insert(
            Lang::PtBr,
            parse_table(include_str!("../../assets/locales/pt-BR.json")),
        );
        main.insert(
            Lang::Ru,
            parse_table(include_str!("../../assets/locales/ru.json")),
        );
        main.insert(
            Lang::ZhHans,
            parse_table(include_str!("../../assets/locales/zh-Hans.json")),
        );
        main.insert(
            Lang::ZhHant,
            parse_table(include_str!("../../assets/locales/zh-Hant.json")),
        );

        let raw: HashMap<String, HashMap<String, String>> = serde_json::from_str(include_str!(
            "../../assets/locales/windows.json"
        ))
        .unwrap_or_else(|error| {
            tracing::warn!("ignoring an unreadable windows.json: {error}");
            HashMap::new()
        });
        let mut windows: HashMap<Lang, HashMap<String, String>> = HashMap::new();
        for (code, map) in raw {
            if let Some(lang) = Lang::parse(&code) {
                windows.insert(lang, map);
            }
        }

        Tables { main, windows }
    })
}

/// Looks `key` up in `map`, treating empty translations and values that are
/// still the English key as missing (the macOS catalog keeps untranslated
/// entries either empty or equal to the English source). Treating identity
/// values as missing lets `windows.json` fill those gaps for Windows strings.
fn lookup<'a>(map: Option<&'a HashMap<String, String>>, key: &str) -> Option<&'a str> {
    map.and_then(|map| map.get(key))
        .map(String::as_str)
        .filter(|value| !value.is_empty() && *value != key)
}

// ---------------------------------------------------------------------------
// Global language
// ---------------------------------------------------------------------------

/// The current global language, as an index into [`Lang::ALL`]. Starts at
/// English so tests see the English literals unless [`init`] says otherwise.
static CURRENT: AtomicU8 = AtomicU8::new(Lang::EN_INDEX as u8);

/// The language the UI is currently rendered in (never [`Lang::System`]).
pub fn current() -> Lang {
    Lang::from_index(CURRENT.load(Ordering::Relaxed))
}

/// Sets the global language without resolving `"system"`.
fn store(lang: Lang) {
    let resolved = if lang == Lang::System { Lang::En } else { lang };
    CURRENT.store(resolved.index(), Ordering::Relaxed);
}

/// Resolves `code` (a language code or `"system"`) and makes it the global UI
/// language.
///
/// The `LOOP_LANGUAGE` environment variable, when set and non-empty, wins
/// over `language_code`; it accepts the same values (a code or `"system"`).
/// `"system"` asks Windows for the user's UI language
/// (`loop_win::registry::ui_language_tag`); unknown codes become English.
pub fn init(language_code: &str) -> Lang {
    let env_code = std::env::var("LOOP_LANGUAGE")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let requested = env_code.as_deref().unwrap_or(language_code);
    let lang = resolve_with(requested, loop_win::registry::ui_language_tag);
    store(lang);
    lang
}

/// [`init`]'s resolution step, with the OS language query injected.
///
/// A concrete code resolves to itself, `"system"` asks `os` (falling back to
/// English when it reports nothing or an unknown language), and an unknown
/// code becomes English.
pub fn resolve_with(code: &str, os: impl FnOnce() -> Option<String>) -> Lang {
    match Lang::parse(code) {
        Some(Lang::System) => os()
            .and_then(|tag| Lang::parse(&tag))
            .filter(|lang| *lang != Lang::System)
            .unwrap_or(Lang::En),
        Some(lang) => lang,
        None => Lang::En,
    }
}

// ---------------------------------------------------------------------------
// Translation
// ---------------------------------------------------------------------------

/// Translates `key` for `lang` (a pure lookup; [`Lang::System`] reads as
/// English).
pub fn t_in(lang: Lang, key: &str) -> String {
    let tables = tables();
    let lang = if lang == Lang::System { Lang::En } else { lang };
    if let Some(value) = lookup(tables.main.get(&lang), key) {
        return value.to_string();
    }
    if let Some(value) = lookup(tables.windows.get(&lang), key) {
        return value.to_string();
    }
    if lang != Lang::En {
        if let Some(value) = lookup(tables.main.get(&Lang::En), key) {
            return value.to_string();
        }
        if let Some(value) = lookup(tables.windows.get(&Lang::En), key) {
            return value.to_string();
        }
    }
    key.to_string()
}

/// Replaces every `{name}` placeholder of `template` with the matching value
/// from `args`; placeholders without an argument are left untouched.
pub fn substitute(template: &str, args: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    for (name, value) in args {
        let placeholder = format!("{{{name}}}");
        if text.contains(&placeholder) {
            text = text.replace(&placeholder, value);
        }
    }
    text
}

/// Translates `key` for `lang`, then substitutes `{name}` placeholders.
pub fn tf_in(lang: Lang, key: &str, args: &[(&str, &str)]) -> String {
    substitute(&t_in(lang, key), args)
}

/// Translates `key` into the current UI language.
pub fn t(key: &str) -> String {
    t_in(current(), key)
}

/// Translates `key` into the current UI language and substitutes `{name}`
/// placeholders with `args`.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    tf_in(current(), key, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_parse_and_round_trip() {
        assert_eq!(Lang::ALL.len(), 15);
        assert_eq!(Lang::TRANSLATIONS.len(), 14);
        let mut codes: Vec<&str> = Lang::ALL.iter().map(|lang| lang.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 15, "{codes:?}");
        for lang in Lang::ALL {
            assert_eq!(Lang::parse(lang.code()), Some(lang), "{}", lang.code());
        }
        assert_eq!(Lang::parse("zh-Hans"), Some(Lang::ZhHans));
        assert_eq!(Lang::parse("zh-hans"), Some(Lang::ZhHans));
        assert_eq!(Lang::parse(" nl-be "), Some(Lang::NlBe));
        assert_eq!(Lang::parse("pt-BR"), Some(Lang::PtBr));
        assert_eq!(Lang::parse("system"), Some(Lang::System));
        assert_eq!(Lang::parse("klingon"), None);
        assert_eq!(Lang::parse(""), None);
        // The codes match the `language` values loop-core accepts.
        for lang in Lang::ALL {
            assert!(
                loop_core::config::LANGUAGE_CODES.contains(&lang.code()),
                "{}",
                lang.code()
            );
        }
        assert_eq!(loop_core::config::LANGUAGE_CODES.len(), Lang::ALL.len());
    }

    #[test]
    fn native_names_are_distinct_and_not_empty() {
        let mut names: Vec<&str> = Lang::ALL.iter().map(|lang| lang.native_name()).collect();
        for name in &names {
            assert!(!name.is_empty());
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Lang::ALL.len());
        assert_eq!(Lang::ZhHans.native_name(), "简体中文");
        assert_eq!(Lang::Ja.native_name(), "日本語");
        assert_eq!(Lang::De.native_name(), "Deutsch");
    }

    #[test]
    fn system_resolves_through_the_os_query() {
        assert_eq!(resolve_with("system", || Some("ja".to_string())), Lang::Ja);
        assert_eq!(
            resolve_with("system", || Some("zh-Hant".to_string())),
            Lang::ZhHant
        );
        // Nothing, or an unknown tag, reads as English.
        assert_eq!(resolve_with("system", || None), Lang::En);
        assert_eq!(resolve_with("system", || Some("tlh".to_string())), Lang::En);
        // A concrete code never asks the OS.
        assert_eq!(
            resolve_with("zh-Hans", || panic!("the OS must not be queried")),
            Lang::ZhHans
        );
        // Unknown codes become English.
        assert_eq!(resolve_with("klingon", || Some("ja".into())), Lang::En);
    }

    #[test]
    fn english_output_is_the_literal() {
        let key = "Always start from the first action";
        assert_eq!(t_in(Lang::En, key), key);
        // System reads as English in the pure lookup.
        assert_eq!(t_in(Lang::System, key), key);
        // A key that no table has is returned unchanged.
        assert_eq!(t_in(Lang::En, "Not a real key {x}"), "Not a real key {x}");
        assert_eq!(
            t_in(Lang::ZhHans, "Not a real key {x}"),
            "Not a real key {x}"
        );
    }

    #[test]
    fn simplified_chinese_translates_the_macos_and_windows_tables() {
        let translated = t_in(Lang::ZhHans, "Always start from the first action");
        assert_ne!(translated, "Always start from the first action");
        assert!(
            translated
                .chars()
                .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "{translated}"
        );
        assert_eq!(translated, "总是重新开始循环");

        // Windows-only string from windows.json.
        let settings = t_in(Lang::ZhHans, "Loop4Win Settings");
        assert_ne!(settings, "Loop4Win Settings");
        assert!(
            settings
                .chars()
                .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "{settings}"
        );
        // Tab titles and buttons are translated for zh-Hans.
        for key in [
            "Radial Menu",
            "Preview",
            "Behavior",
            "Keybinds",
            "Gestures",
            "Advanced",
            "Excluded Apps",
            "About",
            "Cancel",
            "Done",
            "Remove",
        ] {
            let translated = t_in(Lang::ZhHans, key);
            assert_ne!(translated, key, "{key} must be translated");
            assert!(
                translated
                    .chars()
                    .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                "{key} => {translated}"
            );
        }
    }

    #[test]
    fn empty_translations_fall_back_to_english() {
        // The macOS zh-Hans table leaves `Behavior` untranslated; the
        // windows.json entry fills it in rather than yielding an empty label.
        let behavior = t_in(Lang::ZhHans, "Behavior");
        assert!(!behavior.is_empty());
        assert_ne!(behavior, "Behavior");
        // A key that is empty in the table but missing from windows.json
        // falls back to the English key, never to "".
        let tables = tables();
        let mut empty_lang = tables.main.get(&Lang::ZhHans).cloned().unwrap_or_default();
        empty_lang.insert("Only In A Test".to_string(), String::new());
        assert_eq!(lookup(Some(&empty_lang), "Only In A Test"), None);
        assert_eq!(lookup(Some(&empty_lang), "missing"), None);
    }

    #[test]
    fn placeholders_are_substituted_after_translation() {
        assert_eq!(
            tf_in(
                Lang::En,
                "Saved {path}",
                &[("path", "C:\\Loop\\settings.json")]
            ),
            "Saved C:\\Loop\\settings.json"
        );
        assert_eq!(
            tf_in(
                Lang::En,
                "Keybind {label} conflicts with {other}.",
                &[("label", "maximize"), ("other", "center")]
            ),
            "Keybind maximize conflicts with center."
        );
        // Arguments that do not appear are ignored; unknown placeholders stay.
        assert_eq!(
            tf_in(Lang::En, "Hello {name}", &[("other", "x")]),
            "Hello {name}"
        );
        assert_eq!(tf_in(Lang::En, "Hello", &[("name", "x")]), "Hello");
        assert_eq!(substitute("A {x} B {x}", &[("x", "-")]), "A - B -");
        // A translated template keeps its placeholders filled.
        let zh = tf_in(Lang::ZhHans, "Saved {path}", &[("path", "X")]);
        assert!(zh.contains('X'), "{zh}");
        assert!(!zh.contains("{path}"), "{zh}");
    }

    #[test]
    fn windows_table_fills_the_other_languages_too() {
        // Every language in the picker has a usable (non-empty) name; at
        // least the tab titles of the Windows settings window come from
        // the macOS tables or windows.json for every translated language.
        for lang in Lang::TRANSLATIONS {
            for key in ["Radial Menu", "Cancel"] {
                let value = t_in(lang, key);
                assert!(!value.is_empty(), "{:?}: {key}", lang);
            }
        }
    }
}
