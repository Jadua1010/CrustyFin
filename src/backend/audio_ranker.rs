#![allow(dead_code)]

use super::models::{MediaItem, MediaStreamTrack};

#[derive(Debug, Clone)]
pub struct RankedAudioTrack {
    pub track: MediaStreamTrack,
    pub score: i32,
    pub reason: String,
    pub is_dub: bool,
    pub is_original: bool,
}

pub fn normalize_language_code(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    match lower.as_str() {
        "en" | "eng" | "english" => "eng".to_string(),
        "ja" | "jpn" | "japanese" => "jpn".to_string(),
        "fr" | "fre" | "fra" | "french" => "fre".to_string(),
        "es" | "spa" | "spanish" => "spa".to_string(),
        "de" | "ger" | "deu" | "german" => "ger".to_string(),
        "it" | "ita" | "italian" => "ita".to_string(),
        "ko" | "kor" | "korean" => "kor".to_string(),
        "zh" | "zho" | "chi" | "chinese" => "chi".to_string(),
        "ru" | "rus" | "russian" => "rus".to_string(),
        "ml" | "mal" | "malayalam" => "mal".to_string(),
        "hi" | "hin" | "hindi" => "hin".to_string(),
        "ta" | "tam" | "tamil" => "tam".to_string(),
        "te" | "tel" | "telugu" => "tel".to_string(),
        "fa" | "fas" | "per" | "persian" => "per".to_string(),
        "ar" | "ara" | "arabic" => "ara".to_string(),
        _ => lower,
    }
}

pub fn detect_native_language_codes(item: &MediaItem) -> Vec<String> {
    let mut codes = known_native_language_codes(item);
    if codes.is_empty() {
        codes.push("eng".to_string());
    }
    codes
}

/// The title's original languages as far as its countries and original title tell, or nothing
/// when they don't.
pub fn known_native_language_codes(item: &MediaItem) -> Vec<String> {
    let mut codes = Vec::new();
    let locations = item.production_locations.as_deref().unwrap_or(&[]);
    for loc in locations {
        let loc_l = loc.to_lowercase();
        if loc_l.contains("japan") {
            codes.push("jpn".to_string());
        } else if loc_l.contains("france") {
            codes.push("fre".to_string());
        } else if loc_l.contains("germany") {
            codes.push("ger".to_string());
        } else if loc_l.contains("spain") || loc_l.contains("mexico") || loc_l.contains("argentina")
        {
            codes.push("spa".to_string());
        } else if loc_l.contains("italy") {
            codes.push("ita".to_string());
        } else if loc_l.contains("korea") {
            codes.push("kor".to_string());
        } else if loc_l.contains("china") || loc_l.contains("hong kong") || loc_l.contains("taiwan")
        {
            codes.push("chi".to_string());
        } else if loc_l.contains("russia") {
            codes.push("rus".to_string());
        } else if loc_l.contains("iran") {
            codes.push("per".to_string());
        } else if loc_l.contains("india") {
            codes.push("hin".to_string());
            codes.push("mal".to_string());
            codes.push("tam".to_string());
            codes.push("tel".to_string());
        } else if loc_l.contains("united states")
            || loc_l.contains("united kingdom")
            || loc_l.contains("canada")
            || loc_l.contains("australia")
        {
            codes.push("eng".to_string());
        }
    }

    if let Some(orig) = item.original_title.as_deref() {
        let has_jp = orig.chars().any(|c| ('\u{3040}'..='\u{30FF}').contains(&c));
        let has_kr = orig.chars().any(|c| ('\u{AC00}'..='\u{D7AF}').contains(&c));
        let has_cjk = orig.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
        let has_cyrillic = orig.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
        let has_arabic = orig.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));

        if has_jp && !codes.iter().any(|c| c == "jpn") {
            codes.push("jpn".to_string());
        } else if has_kr && !codes.iter().any(|c| c == "kor") {
            codes.push("kor".to_string());
        } else if has_cjk && !has_jp && !codes.iter().any(|c| c == "chi" || c == "jpn") {
            codes.push("chi".to_string());
        } else if has_cyrillic && !codes.iter().any(|c| c == "rus") {
            codes.push("rus".to_string());
        } else if has_arabic && !codes.iter().any(|c| c == "ara" || c == "per") {
            codes.push("ara".to_string());
        }
    }
    codes
}

pub fn is_dub_indicator(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("dub")
        || lower.contains("mvo")
        || lower.contains("dvo")
        || lower.contains("avo")
        || lower.contains("lostfilm")
        || lower.contains("kubik")
        || lower.contains("kurazh")
        || lower.contains("rhs")
        || lower.contains("hdrezka")
        || lower.contains("red head")
        || lower.contains("baibako")
        || lower.contains("newstudio")
        || lower.contains("jaskier")
        || lower.contains("alexfilm")
        || lower.contains("anilibria")
        || lower.contains("ani dub")
        || lower.contains("dubbing")
        || lower.contains("voiceover")
        || lower.contains("рутр")
        || lower.contains("дубляж")
        || lower.contains("закадр")
        || lower.contains("перевод")
        || lower.contains("озвучка")
}

pub fn score_and_rank_audio_tracks(
    item: &MediaItem,
    tracks: &[MediaStreamTrack],
    preferred_lang: &str,
) -> Vec<RankedAudioTrack> {
    let native_codes = detect_native_language_codes(item);
    let pref_norm = normalize_language_code(preferred_lang);
    let mut ranked: Vec<RankedAudioTrack> = tracks
        .iter()
        .filter(|t| t.stream_type.eq_ignore_ascii_case("Audio"))
        .map(|track| {
            let track_lang = track
                .language
                .as_deref()
                .map(normalize_language_code)
                .unwrap_or_default();
            let title_text = format!(
                "{} {}",
                track.title.as_deref().unwrap_or(""),
                track.display_title.as_deref().unwrap_or("")
            );
            let title_l = title_text.to_lowercase();

            let is_dub = is_dub_indicator(&title_text);
            let is_commentary = title_l.contains("commentary") || title_l.contains("description");
            let is_native = !track_lang.is_empty() && native_codes.iter().any(|c| c == &track_lang);
            let is_original = is_native && !is_dub && !is_commentary;

            let mut score = 0;
            let mut reasons = Vec::new();

            if is_commentary {
                score -= 5000;
                reasons.push("Commentary");
            }

            if is_dub && pref_norm != track_lang {
                score -= 1200;
                reasons.push("Fan/Studio Dub");
            }

            if pref_norm == "original" || pref_norm == "auto" {
                if is_original {
                    score += 2000;
                    reasons.push("Original Audio");
                } else if is_native {
                    score += 1100;
                    reasons.push("Native Language");
                } else if track_lang == "eng" && !is_dub {
                    score += 400;
                    reasons.push("English");
                }
            } else if pref_norm != "any" && !pref_norm.is_empty() && track_lang == pref_norm {
                score += 1800;
                reasons.push("Preferred Language");
            } else if is_original {
                score += 900;
                reasons.push("Original Audio");
            }

            let channels = track.channels.unwrap_or(2);
            if channels >= 8 {
                score += 300;
                reasons.push("7.1");
            } else if channels >= 6 {
                score += 250;
                reasons.push("5.1");
            } else if channels >= 2 {
                score += 50;
            }

            let codec_l = track.codec.to_lowercase();
            if codec_l.contains("truehd") || codec_l.contains("dts-hd") || codec_l.contains("flac")
            {
                score += 80;
            } else if codec_l.contains("eac3") || codec_l.contains("atmos") {
                score += 60;
            } else if codec_l.contains("ac3") || codec_l.contains("dts") {
                score += 40;
            } else if codec_l.contains("aac") {
                score += 20;
            }

            if track.is_default.unwrap_or(false) && !is_dub {
                score += 25;
            }

            let reason = if reasons.is_empty() {
                track
                    .display_title
                    .clone()
                    .unwrap_or_else(|| track.codec.to_uppercase())
            } else {
                reasons.join(" • ")
            };

            RankedAudioTrack {
                track: track.clone(),
                score,
                reason,
                is_dub,
                is_original,
            }
        })
        .collect();

    ranked.sort_by_key(|r| std::cmp::Reverse(r.score));
    ranked
}

pub fn get_mpv_audio_lang_arg(pref_lang: &str) -> &'static str {
    match normalize_language_code(pref_lang).as_str() {
        "eng" => "eng,en",
        "jpn" => "jpn,ja,eng,en",
        "fre" => "fre,fra,fr,eng,en",
        "spa" => "spa,es,eng,en",
        "ger" => "ger,deu,de,eng,en",
        "ita" => "ita,it,eng,en",
        "kor" => "kor,ko,eng,en",
        "chi" => "chi,zho,zh,eng,en",
        "rus" => "rus,ru,eng,en",
        "mal" => "mal,ml,eng,en",
        "hin" => "hin,hi,eng,en",
        "tam" => "tam,ta,eng,en",
        "tel" => "tel,te,eng,en",
        "per" => "per,fas,fa,eng,en",
        "ara" => "ara,ar,eng,en",
        _ => "",
    }
}

pub fn score_audio_track(
    track: &MediaStreamTrack,
    preferred_lang: &str,
    native_codes: &[String],
) -> i32 {
    let mut score = 0;
    let track_lang = track
        .language
        .as_deref()
        .map(normalize_language_code)
        .unwrap_or_default();
    let pref_norm = normalize_language_code(preferred_lang);

    // 1. Language matching
    if pref_norm == "original" {
        if native_codes.contains(&track_lang) {
            score += 1000;
        }
    } else if pref_norm != "any" && !pref_norm.is_empty() && track_lang == pref_norm {
        score += 1200;
    }

    // 2. Channel count (surround sound priority)
    let channels = track.channels.unwrap_or(2);
    if channels >= 8 {
        score += 300; // 7.1
    } else if channels >= 6 {
        score += 200; // 5.1
    } else if channels >= 2 {
        score += 50; // Stereo
    }

    // 3. Codec fidelity
    let codec_l = track.codec.to_lowercase();
    if codec_l.contains("truehd") || codec_l.contains("dts-hd") || codec_l.contains("flac") {
        score += 150;
    } else if codec_l.contains("eac3") || codec_l.contains("atmos") {
        score += 100;
    } else if codec_l.contains("ac3") || codec_l.contains("dts") {
        score += 80;
    } else if codec_l.contains("aac") {
        score += 60;
    }

    // 4. Default flag bonus
    if track.is_default.unwrap_or(false) {
        score += 20;
    }

    // Penalty for commentary
    let title_l = track.display_title.as_deref().unwrap_or("").to_lowercase();
    if title_l.contains("commentary") || title_l.contains("description") {
        score -= 800;
    }

    score
}

pub fn select_preferred_audio_track(
    tracks: &[MediaStreamTrack],
    preferred_lang: &str,
    native_codes: &[String],
) -> Option<i32> {
    let audio_tracks: Vec<&MediaStreamTrack> = tracks
        .iter()
        .filter(|t| t.stream_type.eq_ignore_ascii_case("Audio"))
        .collect();

    if audio_tracks.is_empty() {
        return None;
    }

    let mut best_track = audio_tracks[0];
    let mut best_score = score_audio_track(best_track, preferred_lang, native_codes);

    for &t in audio_tracks.iter().skip(1) {
        let s = score_audio_track(t, preferred_lang, native_codes);
        if s > best_score {
            best_score = s;
            best_track = t;
        }
    }

    Some(best_track.index)
}

pub fn select_preferred_subtitle_track(
    tracks: &[MediaStreamTrack],
    mode: &str,
    preferred_lang: &str,
    selected_audio_lang: Option<&str>,
) -> Option<i32> {
    if mode == "off" {
        return None;
    }

    let sub_tracks: Vec<&MediaStreamTrack> = tracks
        .iter()
        .filter(|t| t.stream_type.eq_ignore_ascii_case("Subtitle"))
        .collect();

    if sub_tracks.is_empty() {
        return None;
    }

    let pref_norm = normalize_language_code(preferred_lang);
    let audio_lang_norm = selected_audio_lang.map(normalize_language_code);

    // If mode is forced, look for forced subtitle matching preferred language
    if mode == "forced" {
        for t in &sub_tracks {
            let t_lang = t
                .language
                .as_deref()
                .map(normalize_language_code)
                .unwrap_or_default();
            if t.is_forced.unwrap_or(false) && (t_lang == pref_norm || pref_norm == "any") {
                return Some(t.index);
            }
        }
        return None;
    }

    // Mode is "always": prefer non-forced subtitles in preferred language
    for t in &sub_tracks {
        let t_lang = t
            .language
            .as_deref()
            .map(normalize_language_code)
            .unwrap_or_default();
        if !t.is_forced.unwrap_or(false) && t_lang == pref_norm {
            return Some(t.index);
        }
    }

    // Fallback: any subtitle in preferred language
    for t in &sub_tracks {
        let t_lang = t
            .language
            .as_deref()
            .map(normalize_language_code)
            .unwrap_or_default();
        if t_lang == pref_norm {
            return Some(t.index);
        }
    }

    // If audio is in a foreign language and user prefers English/native, pick first default sub
    if let Some(alang) = audio_lang_norm
        && alang != pref_norm
    {
        for t in &sub_tracks {
            if t.is_default.unwrap_or(false) {
                return Some(t.index);
            }
        }
        return Some(sub_tracks[0].index);
    }

    // "Always" means always: a subtitle file without a language tag (common for an `.srt` saved
    // next to the video) is most likely in the viewer's language, so show it, as Jellyfin does.
    sub_tracks
        .iter()
        .find(|t| {
            !t.is_forced.unwrap_or(false)
                && t.language
                    .as_deref()
                    .map(|l| l.trim().is_empty() || l.eq_ignore_ascii_case("und"))
                    .unwrap_or(true)
        })
        .map(|t| t.index)
}

/// The subtitle track inside the stream to load hidden when playback starts with subtitles off,
/// so turning them on later only shows it: switching a track on makes mpv read the stream again
/// for it, which is a rebuffer. Prefers a full (not forced) track in `preferred_lang`, then any
/// full track, then the first. Files stored next to the video are left out: they are not part of
/// the stream, so turning one on costs nothing.
pub fn select_hidden_subtitle_track(
    tracks: &[MediaStreamTrack],
    preferred_lang: &str,
) -> Option<i32> {
    let embedded: Vec<&MediaStreamTrack> = tracks
        .iter()
        .filter(|t| t.stream_type.eq_ignore_ascii_case("Subtitle") && !t.is_external)
        .collect();
    let pref_norm = normalize_language_code(preferred_lang);
    let full = |t: &&&MediaStreamTrack| !t.is_forced.unwrap_or(false);
    let in_language = |t: &&&MediaStreamTrack| {
        t.language
            .as_deref()
            .map(normalize_language_code)
            .is_some_and(|l| l == pref_norm)
    };
    embedded
        .iter()
        .filter(full)
        .find(in_language)
        .or_else(|| embedded.iter().find(full))
        .or_else(|| embedded.first())
        .map(|t| t.index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(index: i32, lang: Option<&str>, forced: bool, external: bool) -> MediaStreamTrack {
        MediaStreamTrack {
            index,
            stream_type: "Subtitle".into(),
            codec: "subrip".into(),
            language: lang.map(str::to_string),
            display_title: None,
            title: None,
            is_default: None,
            is_forced: Some(forced),
            channels: None,
            channel_layout: None,
            bit_rate: None,
            width: None,
            height: None,
            is_external: external,
        }
    }

    #[test]
    fn always_mode_falls_back_to_an_untagged_subtitle_file() {
        // An `.srt` next to the video with no language tag, like a downloaded subtitle.
        let tracks = vec![sub(0, None, false, true)];
        assert_eq!(
            select_preferred_subtitle_track(&tracks, "always", "eng", Some("eng")),
            Some(0)
        );
        // A track in the preferred language still wins over the untagged one.
        let tracks = vec![sub(0, None, false, true), sub(3, Some("eng"), false, false)];
        assert_eq!(
            select_preferred_subtitle_track(&tracks, "always", "eng", Some("eng")),
            Some(3)
        );
        // Other languages and forced-only tracks are not shown by the fallback.
        let tracks = vec![sub(2, Some("fra"), false, false), sub(3, None, true, false)];
        assert_eq!(
            select_preferred_subtitle_track(&tracks, "always", "eng", Some("eng")),
            None
        );
        // Off stays off.
        let tracks = vec![sub(0, None, false, true)];
        assert_eq!(
            select_preferred_subtitle_track(&tracks, "off", "eng", Some("eng")),
            None
        );
    }

    #[test]
    fn hidden_subtitle_is_a_full_track_inside_the_stream() {
        // The preferred language wins, but not a forced track or a file next to the video.
        let tracks = vec![
            sub(0, Some("eng"), false, true),
            sub(3, Some("eng"), true, false),
            sub(4, Some("fra"), false, false),
            sub(5, Some("eng"), false, false),
        ];
        assert_eq!(select_hidden_subtitle_track(&tracks, "eng"), Some(5));
        // No track in that language: the first full one.
        let tracks = vec![
            sub(3, Some("eng"), true, false),
            sub(4, Some("fra"), false, false),
        ];
        assert_eq!(select_hidden_subtitle_track(&tracks, "deu"), Some(4));
        // Only forced tracks: the first one.
        let tracks = vec![sub(3, Some("eng"), true, false)];
        assert_eq!(select_hidden_subtitle_track(&tracks, "deu"), Some(3));
        // Only files next to the video: nothing to load.
        let tracks = vec![sub(0, Some("eng"), false, true)];
        assert_eq!(select_hidden_subtitle_track(&tracks, "eng"), None);
    }
}
