//! Lightweight embedded internationalization (`i18n`) module for `kanban_viewer`.
//!
//! Uses flat JSON catalogs (`locales/en.json` and `locales/es.json`) embedded at
//! compile time via `include_str!` and cached once per process via `OnceLock`.
//! English (`Language::En`) is the default language and canonical fallback.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::OnceLock;

const EN_JSON: &str = include_str!("../locales/en.json");
const ES_JSON: &str = include_str!("../locales/es.json");

static EN_CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();
static ES_CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Supported UI and CLI languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// English (default canonical language).
    #[default]
    En,
    /// Spanish.
    Es,
}

impl Language {
    /// Returns the short lowercase ISO 639-1 code (`"en"` or `"es"`).
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Es => "es",
        }
    }

    /// Returns the human-readable native name of the language.
    pub fn display_name(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Es => "Español",
        }
    }
}

/// Error returned when parsing an unsupported language code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedLanguageError(pub String);

impl fmt::Display for UnsupportedLanguageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Unsupported language '{}'. Supported values: en, es.",
            self.0
        )
    }
}

impl std::error::Error for UnsupportedLanguageError {}

impl FromStr for Language {
    type Err = UnsupportedLanguageError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "english" => Ok(Language::En),
            "es" | "spanish" | "español" => Ok(Language::Es),
            _ => Err(UnsupportedLanguageError(s.trim().to_string())),
        }
    }
}

fn catalog_for(lang: Language) -> &'static HashMap<String, String> {
    match lang {
        Language::En => EN_CATALOG.get_or_init(|| {
            serde_json::from_str(EN_JSON).expect("Embedded locales/en.json must be valid JSON")
        }),
        Language::Es => ES_CATALOG.get_or_init(|| {
            serde_json::from_str(ES_JSON).expect("Embedded locales/es.json must be valid JSON")
        }),
    }
}

/// Translates `key` into the target `lang`, falling back to English and then to `key`.
pub fn t(lang: Language, key: &str) -> String {
    if let Some(val) = catalog_for(lang).get(key) {
        return val.clone();
    }
    if lang != Language::En
        && let Some(val) = catalog_for(Language::En).get(key)
    {
        return val.clone();
    }
    key.to_string()
}

/// Translates `key` into `lang` and interpolates `{placeholder}` tokens with `args`.
pub fn t_args(lang: Language, key: &str, args: &[(&str, &str)]) -> String {
    let mut text = t(lang, key);
    for (name, value) in args {
        let token = format!("{{{name}}}");
        text = text.replace(&token, value);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn extract_placeholders(s: &str) -> BTreeSet<String> {
        let mut placeholders = BTreeSet::new();
        let mut rest = s;
        while let Some(start) = rest.find('{') {
            let after_start = &rest[start + 1..];
            if let Some(end) = after_start.find('}') {
                let name = &after_start[..end];
                if !name.is_empty() && !name.contains('{') {
                    placeholders.insert(name.to_string());
                }
                rest = &after_start[end + 1..];
            } else {
                break;
            }
        }
        placeholders
    }

    #[test]
    fn test_catalog_key_parity() {
        let en = catalog_for(Language::En);
        let es = catalog_for(Language::Es);

        let en_keys: BTreeSet<&String> = en.keys().collect();
        let es_keys: BTreeSet<&String> = es.keys().collect();

        let missing_in_es: Vec<&&String> = en_keys.difference(&es_keys).collect();
        let extra_in_es: Vec<&&String> = es_keys.difference(&en_keys).collect();

        assert!(
            missing_in_es.is_empty(),
            "Keys present in en.json but missing in es.json: {missing_in_es:?}"
        );
        assert!(
            extra_in_es.is_empty(),
            "Keys present in es.json but missing in en.json: {extra_in_es:?}"
        );
    }

    #[test]
    fn test_catalog_placeholder_parity() {
        let en = catalog_for(Language::En);
        let es = catalog_for(Language::Es);

        for (key, en_val) in en {
            let es_val = es
                .get(key)
                .unwrap_or_else(|| panic!("Missing key in es.json: {key}"));
            let en_ph = extract_placeholders(en_val);
            let es_ph = extract_placeholders(es_val);
            assert_eq!(
                en_ph, es_ph,
                "Placeholder mismatch for key '{key}': en={en_ph:?}, es={es_ph:?}"
            );
        }
    }

    #[test]
    fn test_translate_and_fallback() {
        assert_eq!(t(Language::En, "language.code"), "EN");
        assert_eq!(t(Language::Es, "language.code"), "ES");
        assert_eq!(t(Language::En, "nonexistent.key"), "nonexistent.key");
        assert_eq!(t(Language::Es, "nonexistent.key"), "nonexistent.key");
    }

    #[test]
    fn test_t_args_interpolation() {
        assert_eq!(
            t_args(Language::En, "missing.{name}", &[("name", "value")]),
            "missing.value"
        );
    }

    #[test]
    fn test_language_from_str() {
        assert_eq!(Language::from_str("en").unwrap(), Language::En);
        assert_eq!(Language::from_str("ES").unwrap(), Language::Es);
        assert_eq!(Language::from_str("  english ").unwrap(), Language::En);
        assert!(Language::from_str("fr").is_err());
    }
}
