//! A title's spoken and subtitle languages in words, for the card info on Home: which languages
//! it has, and whether that is its original language, a dub, or several.
//!
//! Jellyfin doesn't store a title's original language. Its countries and original title stand in
//! for it, as they do when the player picks an audio track; with neither, no claim is made.

use crate::backend::audio_ranker::{is_dub_indicator, known_native_language_codes, normalize_language_code};
use crate::backend::models::{MediaItem, MediaStreamTrack};
use crate::i18n::{Language, language, tr, trf};

/// What a card's info says about its languages.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LanguageSummary {
    /// Spoken languages, as codes, in the file's order, once each.
    pub audio: Vec<String>,
    /// Subtitle languages, as codes, in the file's order, once each.
    pub subtitles: Vec<String>,
    /// A short description, when one can be told.
    pub tag: Option<LanguageTag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageTag {
    /// Two or more spoken languages.
    Multi,
    /// The title's own language, with subtitles in this language when it has them.
    Original { subtitles: Option<String> },
    /// Dubbed into this language.
    Dub(String),
}

impl LanguageTag {
    pub fn label(&self) -> String {
        // French viewers know these as VF (French version) and VOSTFR (original, French
        // subtitles).
        if language() == Language::French {
            match self {
                Self::Original { subtitles: Some(lang) } if canonical_code(lang) == "fre" => {
                    return "VOSTFR".to_string();
                }
                Self::Dub(lang) if canonical_code(lang) == "fre" => return "VF".to_string(),
                _ => {}
            }
        }
        match self {
            Self::Multi => tr("Multi-language").to_string(),
            Self::Original { subtitles: None } => tr("Original language").to_string(),
            Self::Original { subtitles: Some(lang) } => {
                trf("Original language, {} subtitles", &[&name_in_sentence(lang)])
            }
            Self::Dub(lang) => trf("{} dub", &[&name_in_sentence(lang)]),
        }
    }
}

/// A language's name inside a phrase: French writes "sous-titres anglais", not "Anglais".
fn name_in_sentence(code: &str) -> String {
    let name = language_name(code);
    // A code shown as-is ("XYZ") stays in capitals.
    if language() == Language::French && name != name.to_uppercase() {
        name.to_lowercase()
    } else {
        name
    }
}

/// Codes that name no language.
fn is_unknown(code: &str) -> bool {
    matches!(code, "" | "und" | "unk" | "mis" | "zxx" | "mul" | "qaa" | "none")
}

/// One spelling per language: Jellyfin reports ISO 639-2 codes, in either the B or T form, and
/// sometimes two-letter ones.
pub fn canonical_code(raw: &str) -> String {
    let code = normalize_language_code(raw);
    match code.as_str() {
        "pt" | "por" | "portuguese" => "por",
        "nl" | "nld" | "dut" | "dutch" => "dut",
        "sv" | "swe" | "swedish" => "swe",
        "no" | "nb" | "nn" | "nor" | "nob" | "nno" | "norwegian" => "nor",
        "da" | "dan" | "danish" => "dan",
        "fi" | "fin" | "finnish" => "fin",
        "pl" | "pol" | "polish" => "pol",
        "tr" | "tur" | "turkish" => "tur",
        "he" | "heb" | "hebrew" => "heb",
        "th" | "tha" | "thai" => "tha",
        "vi" | "vie" | "vietnamese" => "vie",
        "id" | "ind" | "indonesian" => "ind",
        "uk" | "ukr" | "ukrainian" => "ukr",
        "cs" | "ces" | "cze" | "czech" => "cze",
        "hu" | "hun" | "hungarian" => "hun",
        "el" | "ell" | "gre" | "greek" => "gre",
        "ro" | "ron" | "rum" | "romanian" => "rum",
        "ms" | "msa" | "may" | "malay" => "may",
        _ => return code,
    }
    .to_string()
}

/// "French" for "fre"; the code itself, upper-cased, for a language not listed.
pub fn language_name(code: &str) -> String {
    let code = canonical_code(code);
    let name = match code.as_str() {
        "eng" => tr("English"),
        "fre" => tr("French"),
        "spa" => tr("Spanish"),
        "ger" => tr("German"),
        "ita" => tr("Italian"),
        "jpn" => tr("Japanese"),
        "kor" => tr("Korean"),
        "chi" => tr("Chinese"),
        "rus" => tr("Russian"),
        "por" => tr("Portuguese"),
        "dut" => tr("Dutch"),
        "swe" => tr("Swedish"),
        "nor" => tr("Norwegian"),
        "dan" => tr("Danish"),
        "fin" => tr("Finnish"),
        "pol" => tr("Polish"),
        "tur" => tr("Turkish"),
        "ara" => tr("Arabic"),
        "heb" => tr("Hebrew"),
        "hin" => tr("Hindi"),
        "mal" => tr("Malayalam"),
        "tam" => tr("Tamil"),
        "tel" => tr("Telugu"),
        "per" => tr("Persian"),
        "tha" => tr("Thai"),
        "vie" => tr("Vietnamese"),
        "ind" => tr("Indonesian"),
        "ukr" => tr("Ukrainian"),
        "cze" => tr("Czech"),
        "hun" => tr("Hungarian"),
        "gre" => tr("Greek"),
        "rum" => tr("Romanian"),
        "may" => tr("Malay"),
        _ => return code.to_uppercase(),
    };
    name.to_string()
}

fn langs_of<'a>(tracks: impl Iterator<Item = &'a MediaStreamTrack>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tracks {
        let code = canonical_code(t.language.as_deref().unwrap_or_default());
        if !is_unknown(&code) && !out.contains(&code) {
            out.push(code);
        }
    }
    out
}

/// The languages of `item`'s first version. `subtitle_pref` is the viewer's subtitle language,
/// named when the original-language audio comes with subtitles in it. `None` when the card
/// carries no streams (a show, or a server that didn't send them).
pub fn summarize(item: &MediaItem, subtitle_pref: &str) -> Option<LanguageSummary> {
    let streams: &[MediaStreamTrack] = item
        .media_sources
        .as_ref()
        .and_then(|s| s.first())
        .map(|s| s.media_streams.as_slice())
        .filter(|s| !s.is_empty())
        .or(item.media_streams.as_deref())?;
    let audio_tracks: Vec<&MediaStreamTrack> = streams
        .iter()
        .filter(|t| t.stream_type.eq_ignore_ascii_case("Audio"))
        .filter(|t| {
            let title = format!(
                "{} {}",
                t.title.as_deref().unwrap_or_default(),
                t.display_title.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            !(title.contains("commentary") || title.contains("description"))
        })
        .collect();
    let audio = langs_of(audio_tracks.iter().copied());
    let subtitles = langs_of(
        streams
            .iter()
            .filter(|t| t.stream_type.eq_ignore_ascii_case("Subtitle")),
    );
    if audio.is_empty() && subtitles.is_empty() {
        return None;
    }

    let tag = match audio.as_slice() {
        [] => None,
        [one] => {
            let marked_dub = audio_tracks.iter().any(|t| {
                is_dub_indicator(&format!(
                    "{} {}",
                    t.title.as_deref().unwrap_or_default(),
                    t.display_title.as_deref().unwrap_or_default()
                ))
            });
            let native: Vec<String> = known_native_language_codes(item)
                .iter()
                .map(|c| canonical_code(c))
                .collect();
            if marked_dub || (!native.is_empty() && !native.contains(one)) {
                Some(LanguageTag::Dub(one.clone()))
            } else if native.contains(one) {
                let pref = canonical_code(subtitle_pref);
                let subs = (!is_unknown(&pref) && pref != *one && subtitles.contains(&pref))
                    .then_some(pref);
                Some(LanguageTag::Original { subtitles: subs })
            } else {
                None
            }
        }
        _ => Some(LanguageTag::Multi),
    };
    Some(LanguageSummary { audio, subtitles, tag })
}

/// "French, English" for at most `max` names, then "+N".
pub fn name_list(codes: &[String], max: usize) -> String {
    let mut names: Vec<String> = codes.iter().take(max).map(|c| language_name(c)).collect();
    if codes.len() > max {
        names.push(format!("+{}", codes.len() - max));
    }
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::normalizer::normalize_jellyfin_item;

    fn movie(countries: &[&str], streams: serde_json::Value) -> MediaItem {
        normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "m1", "Name": "A Film", "Type": "Movie",
                "ProductionLocations": countries,
                "MediaSources": [{"Id": "m1", "MediaStreams": streams}],
            }),
            "http://server",
        )
    }

    fn audio(index: i32, lang: &str, title: &str) -> serde_json::Value {
        serde_json::json!({"Type": "Audio", "Index": index, "Codec": "aac", "Language": lang, "Title": title})
    }

    fn sub(index: i32, lang: &str) -> serde_json::Value {
        serde_json::json!({"Type": "Subtitle", "Index": index, "Codec": "srt", "Language": lang})
    }

    #[test]
    fn original_language_with_the_viewers_subtitles() {
        let m = movie(
            &["United States of America"],
            serde_json::json!([audio(1, "eng", ""), sub(2, "fra"), sub(3, "eng")]),
        );
        let s = summarize(&m, "fre").expect("has streams");
        assert_eq!(s.audio, ["eng"]);
        assert_eq!(s.subtitles, ["fre", "eng"]);
        assert_eq!(s.tag, Some(LanguageTag::Original { subtitles: Some("fre".into()) }));
        assert_eq!(s.tag.unwrap().label(), "Original language, French subtitles");
    }

    #[test]
    fn a_dub_by_country_or_by_track_title() {
        let by_country = movie(&["United States of America"], serde_json::json!([audio(1, "fre", "")]));
        assert_eq!(
            summarize(&by_country, "eng").unwrap().tag.unwrap().label(),
            "French dub"
        );
        let by_title = movie(&[], serde_json::json!([audio(1, "ger", "German Dub")]));
        assert_eq!(summarize(&by_title, "eng").unwrap().tag, Some(LanguageTag::Dub("ger".into())));
    }

    #[test]
    fn several_spoken_languages_are_multi_and_commentary_is_not_one() {
        let m = movie(
            &["France"],
            serde_json::json!([audio(1, "fre", ""), audio(2, "eng", ""), audio(3, "eng", "Director's Commentary")]),
        );
        let s = summarize(&m, "eng").unwrap();
        assert_eq!(s.audio, ["fre", "eng"]);
        assert_eq!(s.tag, Some(LanguageTag::Multi));

        let with_commentary = movie(
            &["France"],
            serde_json::json!([audio(1, "fre", ""), audio(2, "eng", "Commentary")]),
        );
        assert_eq!(
            summarize(&with_commentary, "eng").unwrap().tag,
            Some(LanguageTag::Original { subtitles: None })
        );
    }

    #[test]
    fn no_claim_without_a_country_and_nothing_without_streams() {
        let unknown_origin = movie(&[], serde_json::json!([audio(1, "eng", ""), sub(2, "und")]));
        let s = summarize(&unknown_origin, "eng").unwrap();
        assert_eq!(s.tag, None);
        assert!(s.subtitles.is_empty(), "undetermined languages are left out");

        let show = normalize_jellyfin_item(
            &serde_json::json!({"Id": "s1", "Name": "A Show", "Type": "Series"}),
            "http://server",
        );
        assert_eq!(summarize(&show, "eng"), None);
    }

    #[test]
    fn french_uses_vf_and_vostfr_and_lower_case_names() {
        crate::i18n::set_test_language(crate::i18n::Language::French);
        let original = |subs: Option<&str>| LanguageTag::Original { subtitles: subs.map(String::from) };
        assert_eq!(original(Some("fra")).label(), "VOSTFR");
        assert_eq!(LanguageTag::Dub("fre".into()).label(), "VF");
        assert_eq!(original(Some("eng")).label(), "VO, sous-titres anglais");
        assert_eq!(original(None).label(), "VO");
        assert_eq!(LanguageTag::Dub("ger".into()).label(), "Doublé en allemand");
        assert_eq!(LanguageTag::Dub("xyz".into()).label(), "Doublé en XYZ");
        assert_eq!(LanguageTag::Multi.label(), "Multi");
        let codes: Vec<String> = ["fre", "eng"].map(String::from).to_vec();
        assert_eq!(name_list(&codes, 3), "Français, Anglais");
    }

    #[test]
    fn names_for_both_code_forms_and_long_lists_are_cut() {
        assert_eq!(language_name("fra"), language_name("fre"));
        assert_eq!(language_name("deu"), "German");
        assert_eq!(language_name("nld"), "Dutch");
        assert_eq!(language_name("xyz"), "XYZ");
        let codes: Vec<String> = ["eng", "fre", "spa", "ger", "ita"].map(String::from).to_vec();
        assert_eq!(name_list(&codes, 3), "English, French, Spanish, +2");
    }
}
