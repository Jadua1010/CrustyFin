//! The interface's language. Text is written in English in the code, wrapped in [`tr`] or
//! [`trf`], and looked up here when another language is chosen; text with no translation shows
//! in English. Server data (titles, synopses, names) is never translated.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

mod fr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    French,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::English, Language::French];

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::French => "fr",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code.trim())
    }

    /// The language's name in that language, as a language menu shows it.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::French => "Français",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(lang: Language) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    #[cfg(test)]
    if let Some(lang) = TEST_LANGUAGE.with(|l| l.get()) {
        return lang;
    }
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::French,
        _ => Language::English,
    }
}

// Tests run side by side in threads, so one test's language must not reach the others.
#[cfg(test)]
thread_local! {
    static TEST_LANGUAGE: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) };
}

/// The interface language for the calling test's thread only.
#[cfg(test)]
pub fn set_test_language(lang: Language) {
    TEST_LANGUAGE.with(|l| l.set(Some(lang)));
}

static FRENCH: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| fr::STRINGS.iter().copied().collect());

fn translate(lang: Language, en: &'static str) -> &'static str {
    match lang {
        Language::English => en,
        Language::French => FRENCH.get(en).copied().unwrap_or(en),
    }
}

/// `en` in the interface language.
pub fn tr(en: &'static str) -> &'static str {
    translate(language(), en)
}

/// `template` in the interface language, with each `{}` replaced by the next of `args`.
pub fn trf(template: &'static str, args: &[&dyn Display]) -> String {
    fill(tr(template), args)
}

fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut args = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = args.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn fill_puts_values_in_order() {
        assert_eq!(fill("{} of {}", &[&3, &"ten"]), "3 of ten");
        assert_eq!(fill("no slots", &[&1]), "no slots");
        assert_eq!(fill("{} and {}", &[&1]), "1 and ");
    }

    #[test]
    fn english_is_the_text_itself_and_unknown_text_stays_english() {
        assert_eq!(translate(Language::English, "Home"), "Home");
        assert_eq!(translate(Language::French, "Home"), "Accueil");
        assert_eq!(translate(Language::French, "zz not a ui string"), "zz not a ui string");
        assert_eq!(Language::from_code("fr"), Some(Language::French));
        assert_eq!(Language::from_code("xx"), None);
    }

    #[test]
    fn french_has_one_entry_per_text_with_the_same_slots() {
        let mut seen = HashSet::new();
        for (en, fr) in fr::STRINGS {
            assert!(seen.insert(*en), "twice in fr.rs: {en:?}");
            assert_eq!(
                en.matches("{}").count(),
                fr.matches("{}").count(),
                "slots differ: {en:?} / {fr:?}"
            );
            assert!(!fr.trim().is_empty(), "empty translation for {en:?}");
        }
    }

    /// Every literal passed to `tr` or `trf` in the source has a French translation.
    #[test]
    fn every_wrapped_text_has_a_french_translation() {
        let mut missing = Vec::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&root, &mut files);
        for file in files {
            // This module talks about `tr(` itself.
            if file.ends_with("i18n.rs") || file.parent().is_some_and(|p| p.ends_with("i18n")) {
                continue;
            }
            let src = std::fs::read_to_string(&file).unwrap();
            for key in wrapped_texts(&src) {
                if !FRENCH.contains_key(key.as_str()) {
                    missing.push(format!("{}: {key:?}", file.display()));
                }
            }
        }
        assert!(missing.is_empty(), "no French for:\n{}", missing.join("\n"));
    }

    fn collect_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// The string literals right after `tr(` or `trf(`, unescaped.
    fn wrapped_texts(src: &str) -> Vec<String> {
        let mut keys = Vec::new();
        for start in ["tr(", "trf("] {
            let mut from = 0;
            while let Some(i) = src[from..].find(start) {
                let at = from + i;
                from = at + start.len();
                // A whole word: not `str(` or `attr(`.
                if src[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
                {
                    continue;
                }
                let rest = src[from..].trim_start();
                let Some(body) = rest.strip_prefix('"') else {
                    continue;
                };
                let mut key = String::new();
                let mut chars = body.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => key.push('\n'),
                            Some('t') => key.push('\t'),
                            Some(other) => key.push(other),
                            None => break,
                        },
                        c => key.push(c),
                    }
                }
                keys.push(key);
            }
        }
        keys
    }
}
