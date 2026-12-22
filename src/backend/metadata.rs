use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

use super::models::{MediaItem, MusicArtist, SeasonItem};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableItemMetadata {
    pub raw_dto: Value,
    pub id: String,
    pub item_type: String,
    pub name: String,
    pub original_title: String,
    pub sort_name: String,
    pub overview: String,
    pub tagline: String,
    pub production_year: String,
    pub premiere_date: String,
    pub index_number: String,
    pub parent_index_number: String,
    pub official_rating: String,
    pub community_rating: String,
    pub critic_rating: String,
    pub genres_csv: String,
    pub tags_csv: String,
    pub studios_csv: String,
    pub imdb_id: String,
    pub tmdb_id: String,
    pub tvdb_id: String,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub lock_data: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteMetadataSearchQuery {
    pub item_id: String,
    pub item_type: String,
    pub series_id: Option<String>,
    pub name: String,
    pub year: Option<i32>,
    pub imdb_id: String,
    pub tmdb_id: String,
    pub tvdb_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteMetadataSearchResult {
    pub name: String,
    pub production_year: Option<i32>,
    pub premiere_date: Option<String>,
    pub overview: Option<String>,
    pub image_url: Option<String>,
    pub search_provider_name: Option<String>,
    pub provider_ids: HashMap<String, String>,
    pub raw_json: Value,
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn join_string_array(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim()))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn join_studio_names(v: &Value) -> String {
    v.get("Studios")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    entry
                        .get("Name")
                        .and_then(|n| n.as_str())
                        .or_else(|| entry.as_str())
                })
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn provider_id_ci(v: &Value, target_key: &str) -> String {
    let Some(obj) = v.get("ProviderIds").and_then(|x| x.as_object()) else {
        return String::new();
    };
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target_key))
        .and_then(|(_, val)| val.as_str())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

pub(crate) fn format_date_ymd(raw: Option<&str>) -> String {
    let Some(s) = raw.map(|x| x.trim()).filter(|x| !x.is_empty()) else {
        return String::new();
    };
    let bytes = s.as_bytes();
    if bytes.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
        && s.is_char_boundary(10)
    {
        s[..10].to_string()
    } else {
        s.to_string()
    }
}

fn parse_csv_list(csv: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in csv.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn set_optional_str(map: &mut Map<String, Value>, key: &str, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        map.insert(key.to_string(), Value::Null);
    } else {
        map.insert(key.to_string(), Value::String(trimmed.to_string()));
    }
}

fn parse_optional_i32(raw: &str, label: &str) -> Result<Option<i32>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        trimmed
            .parse::<i32>()
            .map(Some)
            .map_err(|_| format!("{} must be a valid whole number", label))
    }
}

fn parse_optional_f32(raw: &str, label: &str) -> Result<Option<f32>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        trimmed
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{} must be a valid finite decimal number", label))
    }
}

impl EditableItemMetadata {
    pub fn from_dto(dto: Value) -> Self {
        let tagline = dto
            .get("Taglines")
            .and_then(|x| x.as_array())
            .and_then(|arr| arr.first())
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .unwrap_or_default();

        let sort_name = {
            let forced = str_field(&dto, "ForcedSortName");
            if !forced.is_empty() {
                forced
            } else {
                str_field(&dto, "SortName")
            }
        };

        let production_year = dto
            .get("ProductionYear")
            .and_then(|x| x.as_i64())
            .map(|y| y.to_string())
            .unwrap_or_default();

        let index_number = dto
            .get("IndexNumber")
            .and_then(|x| x.as_i64())
            .map(|n| n.to_string())
            .unwrap_or_default();

        let parent_index_number = dto
            .get("ParentIndexNumber")
            .and_then(|x| x.as_i64())
            .map(|n| n.to_string())
            .unwrap_or_default();

        let community_rating = dto
            .get("CommunityRating")
            .and_then(|x| x.as_f64())
            .map(|r| {
                if (r * 10.0).fract().abs() < 0.01 {
                    format!("{:.1}", r)
                } else {
                    format!("{:.2}", r)
                }
            })
            .unwrap_or_default();

        let critic_rating = dto
            .get("CriticRating")
            .and_then(|x| x.as_f64())
            .map(|r| format!("{:.0}", r))
            .unwrap_or_default();

        Self {
            id: str_field(&dto, "Id"),
            item_type: str_field(&dto, "Type"),
            name: str_field(&dto, "Name"),
            original_title: str_field(&dto, "OriginalTitle"),
            sort_name,
            overview: str_field(&dto, "Overview"),
            tagline,
            production_year,
            premiere_date: format_date_ymd(dto.get("PremiereDate").and_then(|x| x.as_str())),
            index_number,
            parent_index_number,
            official_rating: str_field(&dto, "OfficialRating"),
            community_rating,
            critic_rating,
            genres_csv: join_string_array(&dto, "Genres"),
            tags_csv: join_string_array(&dto, "Tags"),
            studios_csv: join_studio_names(&dto),
            imdb_id: provider_id_ci(&dto, "Imdb"),
            tmdb_id: provider_id_ci(&dto, "Tmdb"),
            tvdb_id: provider_id_ci(&dto, "Tvdb"),
            series_id: dto
                .get("SeriesId")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            series_name: dto
                .get("SeriesName")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            lock_data: dto
                .get("LockData")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            raw_dto: dto,
        }
    }

    pub fn to_patched_dto(&self) -> Result<Value, String> {
        let trimmed_name = self.name.trim();
        if trimmed_name.is_empty() {
            return Err("Title / Name cannot be empty".to_string());
        }

        let year = parse_optional_i32(&self.production_year, "Release year")?;
        let index_num = parse_optional_i32(&self.index_number, "Index number")?;
        let parent_index_num =
            parse_optional_i32(&self.parent_index_number, "Parent season number")?;
        let comm_rating = parse_optional_f32(&self.community_rating, "Community rating")?;
        let crit_rating = parse_optional_f32(&self.critic_rating, "Critic rating")?;

        let premiere_trimmed = self.premiere_date.trim();
        let premiere_val = if premiere_trimmed.is_empty() {
            Value::Null
        } else {
            let orig_raw = self
                .raw_dto
                .get("PremiereDate")
                .and_then(|x| x.as_str())
                .unwrap_or_default();
            if format_date_ymd(Some(orig_raw)) == premiere_trimmed && orig_raw.contains('T') {
                Value::String(orig_raw.to_string())
            } else if premiere_trimmed.len() == 10
                && premiere_trimmed.as_bytes()[4] == b'-'
                && premiere_trimmed.as_bytes()[7] == b'-'
                && chrono::NaiveDate::parse_from_str(premiere_trimmed, "%Y-%m-%d").is_ok()
            {
                Value::String(format!("{}T00:00:00.0000000Z", premiere_trimmed))
            } else if chrono::DateTime::parse_from_rfc3339(premiere_trimmed).is_ok() {
                Value::String(premiere_trimmed.to_string())
            } else {
                return Err("Release date must use YYYY-MM-DD format".to_string());
            }
        };

        let mut patched = self.raw_dto.clone();
        let Some(map) = patched.as_object_mut() else {
            return Err("Invalid item payload from Jellyfin".to_string());
        };

        map.insert("Name".to_string(), Value::String(trimmed_name.to_string()));
        set_optional_str(map, "OriginalTitle", &self.original_title);

        let sort_trimmed = self.sort_name.trim();
        if sort_trimmed.is_empty() {
            map.insert("ForcedSortName".to_string(), Value::Null);
        } else {
            map.insert(
                "ForcedSortName".to_string(),
                Value::String(sort_trimmed.to_string()),
            );
            map.insert(
                "SortName".to_string(),
                Value::String(sort_trimmed.to_string()),
            );
        }

        set_optional_str(map, "Overview", &self.overview);

        let tag_trimmed = self.tagline.trim();
        if tag_trimmed.is_empty() {
            map.insert("Taglines".to_string(), Value::Array(Vec::new()));
        } else {
            map.insert(
                "Taglines".to_string(),
                Value::Array(vec![Value::String(tag_trimmed.to_string())]),
            );
        }

        map.insert(
            "ProductionYear".to_string(),
            year.map(|y| Value::Number((y as i64).into()))
                .unwrap_or(Value::Null),
        );
        map.insert("PremiereDate".to_string(), premiere_val);

        if let Some(n) = index_num {
            map.insert("IndexNumber".to_string(), Value::Number((n as i64).into()));
        } else {
            map.insert("IndexNumber".to_string(), Value::Null);
        }
        if let Some(pn) = parent_index_num {
            map.insert(
                "ParentIndexNumber".to_string(),
                Value::Number((pn as i64).into()),
            );
        }

        set_optional_str(map, "OfficialRating", &self.official_rating);
        map.insert(
            "CommunityRating".to_string(),
            comm_rating
                .and_then(|r| serde_json::Number::from_f64(r as f64))
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
        map.insert(
            "CriticRating".to_string(),
            crit_rating
                .and_then(|r| serde_json::Number::from_f64(r as f64))
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );

        let genres = parse_csv_list(&self.genres_csv)
            .into_iter()
            .map(Value::String)
            .collect();
        map.insert("Genres".to_string(), Value::Array(genres));

        let tags = parse_csv_list(&self.tags_csv)
            .into_iter()
            .map(Value::String)
            .collect();
        map.insert("Tags".to_string(), Value::Array(tags));

        // Preserve any known Studio IDs from the fetched DTO when matching names
        let existing_studios: Vec<(String, Value)> = self
            .raw_dto
            .get("Studios")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        v.get("Name")
                            .and_then(|n| n.as_str())
                            .map(|name| (name.to_lowercase(), v.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let studios = parse_csv_list(&self.studios_csv)
            .into_iter()
            .map(|name| {
                if let Some((_, existing)) = existing_studios
                    .iter()
                    .find(|(k, _)| k == &name.to_lowercase())
                {
                    existing.clone()
                } else {
                    serde_json::json!({ "Name": name })
                }
            })
            .collect();
        map.insert("Studios".to_string(), Value::Array(studios));

        let mut provider_ids = map
            .get("ProviderIds")
            .and_then(|x| x.as_object())
            .cloned()
            .unwrap_or_default();

        for (key, val) in [
            ("Imdb", self.imdb_id.trim()),
            ("Tmdb", self.tmdb_id.trim()),
            ("Tvdb", self.tvdb_id.trim()),
        ] {
            let existing_key = provider_ids
                .keys()
                .find(|k| k.eq_ignore_ascii_case(key))
                .cloned();
            if let Some(ek) = existing_key {
                provider_ids.remove(&ek);
            }
            if !val.is_empty() {
                provider_ids.insert(key.to_string(), Value::String(val.to_string()));
            }
        }
        map.insert("ProviderIds".to_string(), Value::Object(provider_ids));
        map.insert("LockData".to_string(), Value::Bool(self.lock_data));

        Ok(patched)
    }
}

/// Maps a Jellyfin item type (and optional parent SeriesId) to the supported
/// `/Items/RemoteSearch/{Endpoint}` route and the target item ID that will
/// receive `/Items/RemoteSearch/Apply/{target_id}`.
///
/// Jellyfin OpenAPI supports RemoteSearch for:
/// Movie, Series, MusicAlbum, MusicArtist, MusicVideo, BoxSet, Book, Person, Trailer.
/// Seasons and Episodes do not have their own RemoteSearch endpoints, so when
/// `series_id` is available we identify the parent Series.
pub fn remote_search_target<'a>(
    item_id: &'a str,
    item_type: &str,
    series_id: Option<&'a str>,
) -> (&'static str, &'a str, bool) {
    match item_type.trim().to_ascii_lowercase().as_str() {
        "series" => ("Series", item_id, false),
        "season" | "episode" => {
            if let Some(sid) = series_id.filter(|s| !s.trim().is_empty()) {
                ("Series", sid, true)
            } else {
                ("Series", item_id, false)
            }
        }
        "musicalbum" => ("MusicAlbum", item_id, false),
        "musicartist" => ("MusicArtist", item_id, false),
        "musicvideo" => ("MusicVideo", item_id, false),
        "boxset" => ("BoxSet", item_id, false),
        "book" => ("Book", item_id, false),
        "person" => ("Person", item_id, false),
        "trailer" => ("Trailer", item_id, false),
        _ => ("Movie", item_id, false),
    }
}

/// Truncate prose cleanly at a word boundary with `...` so multi-line cards
/// show complete words without right-edge mid-glyph clipping.
pub fn truncate_text_at_word(text: &str, max_chars: usize) -> String {
    // Snippets are one paragraph: fold overview line breaks into spaces.
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = flat.as_str();
    if trimmed.chars().count() <= max_chars || max_chars < 8 {
        return trimmed.to_string();
    }
    let cutoff: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    let clean = match cutoff.rfind(char::is_whitespace) {
        Some(idx) if idx > cutoff.len() / 2 => cutoff[..idx].trim_end(),
        _ => cutoff.trim_end(),
    };
    format!(
        "{}…",
        clean.trim_end_matches(['.', ',', ';', ':', '-', ' '])
    )
}

pub fn parse_remote_search_results(arr: &[Value]) -> Vec<RemoteMetadataSearchResult> {
    arr.iter()
        .map(|v| {
            let mut provider_ids = HashMap::new();
            if let Some(obj) = v.get("ProviderIds").and_then(|p| p.as_object()) {
                for (k, val) in obj {
                    if let Some(s) = val.as_str()
                        && !s.trim().is_empty()
                    {
                        provider_ids.insert(k.clone(), s.to_string());
                    }
                }
            }
            RemoteMetadataSearchResult {
                name: v
                    .get("Name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("Unknown")
                    .to_string(),
                production_year: v
                    .get("ProductionYear")
                    .and_then(|x| x.as_i64())
                    .map(|y| y as i32),
                premiere_date: v
                    .get("PremiereDate")
                    .and_then(|x| x.as_str())
                    .map(|s| format_date_ymd(Some(s))),
                overview: v
                    .get("Overview")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
                image_url: v
                    .get("ImageUrl")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
                search_provider_name: v
                    .get("SearchProviderName")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
                provider_ids,
                raw_json: v.clone(),
            }
        })
        .collect()
}

fn normalize_search_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if matches!(ch, '\'' | '’' | '‘') {
            continue;
        }
        if ch == '&' {
            if !prev_space {
                out.push(' ');
            }
            out.push_str("and ");
            prev_space = true;
        } else if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim_end().to_string()
}

fn is_minor_query_word(word: &str) -> bool {
    matches!(
        word,
        "the"
            | "a"
            | "an"
            | "of"
            | "and"
            | "in"
            | "on"
            | "at"
            | "to"
            | "for"
            | "by"
            | "with"
            | "from"
    )
}

fn matches_provider_id(
    provider_ids: &HashMap<String, String>,
    key_name: &str,
    expected: &str,
) -> bool {
    let needle = expected.trim();
    if needle.is_empty() {
        return false;
    }
    provider_ids
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case(key_name) && v.trim().eq_ignore_ascii_case(needle))
}

/// Scores, ranks, and filters Jellyfin remote search results against the user's query.
///
/// Jellyfin returns matches concatenated in library fetcher order (e.g. `AniDB` before `TheTVDB`),
/// which can place unrelated fuzzy matches ahead of exact hits. When at least one candidate
/// matches explicit Provider IDs or meaningful title tokens, unrelated zero-match noise is
/// excluded; otherwise all results remain visible sorted by metadata quality.
pub fn rank_and_filter_remote_search_results(
    results: Vec<RemoteMetadataSearchResult>,
    query: &RemoteMetadataSearchQuery,
) -> Vec<RemoteMetadataSearchResult> {
    if results.is_empty() {
        return results;
    }

    let q_norm = normalize_search_text(&query.name);
    let q_tokens: Vec<String> = q_norm.split_whitespace().map(str::to_string).collect();
    let meaningful_q: Vec<String> = {
        let filtered: Vec<String> = q_tokens
            .iter()
            .filter(|w| !is_minor_query_word(w))
            .cloned()
            .collect();
        if filtered.is_empty() {
            q_tokens.clone()
        } else {
            filtered
        }
    };
    let has_query_name = !q_tokens.is_empty();
    let has_id_query = !query.imdb_id.trim().is_empty()
        || !query.tmdb_id.trim().is_empty()
        || !query.tvdb_id.trim().is_empty();

    struct ScoredResult {
        idx: usize,
        is_relevant: bool,
        score: i64,
        result: RemoteMetadataSearchResult,
    }

    let scored: Vec<ScoredResult> = results
        .into_iter()
        .enumerate()
        .map(|(idx, r)| {
            let id_match = matches_provider_id(&r.provider_ids, "Imdb", &query.imdb_id)
                || matches_provider_id(&r.provider_ids, "Tmdb", &query.tmdb_id)
                || matches_provider_id(&r.provider_ids, "Tvdb", &query.tvdb_id);

            let r_norm = normalize_search_text(&r.name);
            let r_tokens: Vec<String> = r_norm.split_whitespace().map(str::to_string).collect();

            let mut whole_hits = 0usize;
            let mut meaningful_whole_hits = 0usize;
            let mut meaningful_prefix_hits = 0usize;

            for qt in &q_tokens {
                if r_tokens.iter().any(|rt| rt == qt) {
                    whole_hits += 1;
                }
            }

            for qt in &meaningful_q {
                if r_tokens.iter().any(|rt| rt == qt) {
                    meaningful_whole_hits += 1;
                } else {
                    let allow_prefix =
                        qt.chars().count() >= 4 || (q_tokens.len() == 1 && qt.chars().count() >= 3);
                    if allow_prefix && r_tokens.iter().any(|rt| rt.starts_with(qt.as_str())) {
                        meaningful_prefix_hits += 1;
                    }
                }
            }

            let exact_title = has_query_name && r_norm == q_norm;
            let starts_phrase =
                has_query_name && (exact_title || r_norm.starts_with(&format!("{} ", q_norm)));
            let contains_phrase =
                has_query_name && format!(" {} ", r_norm).contains(&format!(" {} ", q_norm));

            let meaningful_hits = meaningful_whole_hits + meaningful_prefix_hits;
            let is_relevant = id_match || (has_query_name && meaningful_hits > 0);

            let mut score: i64 = 0;
            if id_match {
                score += 20_000;
            }
            if exact_title {
                score += 4_000;
            } else if starts_phrase {
                score += 2_400;
            } else if contains_phrase {
                score += 1_800;
            }

            if !meaningful_q.is_empty() {
                if meaningful_whole_hits == meaningful_q.len() {
                    score += 800;
                } else if meaningful_hits == meaningful_q.len() {
                    score += 450;
                }
                score += ((meaningful_whole_hits * 500 + meaningful_prefix_hits * 220)
                    / meaningful_q.len()) as i64;
            }
            score += (whole_hits as i64) * 120;

            if has_query_name && is_relevant {
                let extra_words = r_tokens.len().saturating_sub(q_tokens.len()) as i64;
                score -= extra_words * 15;
            }

            if let Some(target_year) = query.year {
                match r.production_year {
                    Some(y) if y == target_year => score += 600,
                    Some(y) if (y - target_year).abs() <= 1 => score += 200,
                    Some(_) => score -= 250,
                    None => {}
                }
            }

            // Reward rich canonical metadata cross-references so multi-ID canonical entries
            // outrank partial stub entries on exact title ties (e.g., 2007 Mad Men vs 2015 stub).
            let mut id_richness: i64 = 0;
            for k in r.provider_ids.keys() {
                if k.eq_ignore_ascii_case("Imdb")
                    || k.eq_ignore_ascii_case("Tmdb")
                    || k.eq_ignore_ascii_case("Tvdb")
                {
                    id_richness += 15;
                } else {
                    id_richness += 5;
                }
            }
            score += id_richness.min(60);

            if r.image_url.as_deref().is_some_and(|u| !u.trim().is_empty()) {
                score += 25;
            }
            if r.overview.as_deref().is_some_and(|o| !o.trim().is_empty()) {
                score += 15;
            }
            if let Some(prov) = r.search_provider_name.as_deref() {
                let lower = prov.to_ascii_lowercase();
                if lower.contains("tvdb") || lower.contains("moviedb") || lower.contains("tmdb") {
                    score += 20;
                } else if lower.contains("open movie") || lower.contains("omdb") {
                    score += 10;
                }
            }

            ScoredResult {
                idx,
                is_relevant,
                score,
                result: r,
            }
        })
        .collect();

    let any_relevant = scored.iter().any(|s| s.is_relevant);
    let mut kept: Vec<ScoredResult> = if any_relevant && (has_query_name || has_id_query) {
        scored.into_iter().filter(|s| s.is_relevant).collect()
    } else {
        scored
    };

    kept.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.idx.cmp(&b.idx)));
    kept.into_iter().map(|s| s.result).collect()
}

pub fn season_to_media_item(season: &SeasonItem, series: &MediaItem) -> MediaItem {
    let resolved_series_id = if season.series_id.is_empty() {
        series.id.clone()
    } else {
        season.series_id.clone()
    };
    MediaItem {
        origin_user_id: season.origin_user_id.clone(),
        id: season.id.clone(),
        title: season.name.clone(),
        series_title: season
            .series_name
            .clone()
            .or_else(|| Some(series.title.clone())),
        series_id: Some(resolved_series_id),
        season_id: Some(season.id.clone()),
        season_number: Some(season.season_number),
        episode_number: None,
        album_artist: None,
        year: series.year,
        rating: series.rating.clone(),
        resolution: String::new(),
        audio_codec: String::new(),
        duration_minutes: 0,
        playback_position_seconds: None,
        total_duration_seconds: None,
        overview: season.overview.clone().unwrap_or_default(),
        tagline: None,
        original_title: None,
        genres: series.genres.clone(),
        backdrop_url: season
            .backdrop_url
            .clone()
            .unwrap_or_else(|| series.backdrop_url.clone()),
        poster_url: season
            .poster_url
            .clone()
            .unwrap_or_else(|| series.poster_url.clone()),
        thumb_url: season.poster_url.clone(),
        logo_url: series.logo_url.clone(),
        parent_thumb_item_id: None,
        parent_thumb_image_tag: None,
        is_played: season.is_played,
        is_favorite: None,
        direct_play_supported: false,
        media_type: Some("Season".to_string()),
        stream_url: None,
        media_sources: None,
        media_streams: None,
        people: None,
        community_rating: None,
        official_rating: series.official_rating.clone(),
        production_locations: None,
        date_created: None,
        premiere_date: None,
        album: None,
        album_id: None,
        artists: None,
        child_count: season.episode_count,
        origin_server_id: season.origin_server_id.clone(),
        origin_server_name: series
            .merged_origins
            .iter()
            .find(|o| Some(&o.server_id) == season.origin_server_id.as_ref())
            .map(|o| o.server_name.clone())
            .or_else(|| series.origin_server_name.clone()),
        provider_ids: None,
        merged_origins: season.merged_origins.clone(),
        last_played_date: None,
    }
}

pub fn artist_to_media_item(artist: &MusicArtist) -> MediaItem {
    let poster = artist.poster_url.clone().unwrap_or_default();
    let backdrop = artist
        .backdrop_url
        .clone()
        .unwrap_or_else(|| poster.clone());
    MediaItem {
        origin_user_id: None,
        id: artist.id.clone(),
        title: artist.name.clone(),
        series_title: None,
        series_id: None,
        season_id: None,
        season_number: None,
        episode_number: None,
        album_artist: None,
        year: 0,
        rating: String::new(),
        resolution: String::new(),
        audio_codec: String::new(),
        duration_minutes: 0,
        playback_position_seconds: None,
        total_duration_seconds: None,
        overview: artist.overview.clone().unwrap_or_default(),
        tagline: None,
        original_title: None,
        genres: artist.genres.clone(),
        backdrop_url: backdrop,
        poster_url: poster,
        thumb_url: artist.poster_url.clone(),
        logo_url: None,
        parent_thumb_item_id: None,
        parent_thumb_image_tag: None,
        is_played: None,
        is_favorite: None,
        direct_play_supported: false,
        media_type: Some("MusicArtist".to_string()),
        stream_url: None,
        media_sources: None,
        media_streams: None,
        people: None,
        community_rating: None,
        official_rating: None,
        production_locations: None,
        date_created: None,
        premiere_date: None,
        album: None,
        album_id: None,
        artists: None,
        child_count: None,
        origin_server_id: artist.origin_server_id.clone(),
        origin_server_name: artist.origin_server_name.clone(),
        provider_ids: None,
        merged_origins: artist.merged_origins.clone(),
        last_played_date: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn metadata_roundtrip_preserves_untouched_fields_and_updates_edits() {
        let dto = json!({
            "Id": "item123",
            "Type": "Episode",
            "Name": "Day of Days",
            "OriginalTitle": "Day of Days",
            "SortName": "day of days",
            "Overview": "Original summary",
            "Taglines": ["First fight"],
            "ProductionYear": 2001,
            "PremiereDate": "2001-09-09T00:00:00.0000000Z",
            "IndexNumber": 2,
            "ParentIndexNumber": 1,
            "OfficialRating": "TV-MA",
            "CommunityRating": 9.4,
            "Genres": ["Drama", "War"],
            "Tags": ["ww2"],
            "Studios": [{"Name": "HBO", "Id": "studio1"}],
            "ProviderIds": {"Imdb": "tt1245384", "TvRage": "12345"},
            "SeriesId": "ser999",
            "SeriesName": "Band of Brothers",
            "People": [{"Name": "Damian Lewis", "Role": "Dick Winters"}],
            "LockData": false
        });

        let mut meta = EditableItemMetadata::from_dto(dto);
        assert_eq!(meta.premiere_date, "2001-09-09");
        assert_eq!(meta.index_number, "2");
        assert_eq!(meta.parent_index_number, "1");
        assert_eq!(meta.studios_csv, "HBO");
        assert_eq!(meta.imdb_id, "tt1245384");

        meta.name = "Day of Days (Edited)".to_string();
        meta.imdb_id = "tt9999999".to_string();
        meta.tvdb_id = "tvdb42".to_string();
        meta.studios_csv = "HBO, DreamWorks".to_string();
        meta.genres_csv = "Drama, History, War".to_string();
        meta.lock_data = true;

        let patched = meta.to_patched_dto().expect("patch succeeds");
        assert_eq!(patched["Name"], "Day of Days (Edited)");
        assert_eq!(patched["PremiereDate"], "2001-09-09T00:00:00.0000000Z");
        assert_eq!(patched["ProviderIds"]["Imdb"], "tt9999999");
        assert_eq!(patched["ProviderIds"]["Tvdb"], "tvdb42");
        assert_eq!(patched["ProviderIds"]["TvRage"], "12345");
        assert_eq!(patched["Studios"][0]["Id"], "studio1");
        assert_eq!(patched["Studios"][1]["Name"], "DreamWorks");
        assert_eq!(patched["People"][0]["Name"], "Damian Lewis");
        assert_eq!(patched["LockData"], true);
    }

    #[test]
    fn remote_search_target_maps_episode_and_season_to_parent_series() {
        assert_eq!(
            remote_search_target("mov1", "Movie", None),
            ("Movie", "mov1", false)
        );
        assert_eq!(
            remote_search_target("ep1", "Episode", Some("ser1")),
            ("Series", "ser1", true)
        );
        assert_eq!(
            remote_search_target("sea1", "Season", Some("ser1")),
            ("Series", "ser1", true)
        );
        assert_eq!(
            remote_search_target("alb1", "MusicAlbum", None),
            ("MusicAlbum", "alb1", false)
        );
    }

    #[test]
    fn truncate_text_at_word_keeps_complete_words() {
        assert_eq!(truncate_text_at_word("Short text.", 40), "Short text.");
        let s =
            "Easy Company is introduced to Captain Sobel, who has the group undergo hard training.";
        let out = truncate_text_at_word(s, 46);
        assert!(out.ends_with('…'));
        assert!(!out.contains("underg"));
        assert!(out.chars().count() <= 46);
    }

    fn make_search_result(
        name: &str,
        year: Option<i32>,
        provider: &str,
        ids: &[(&str, &str)],
        has_img: bool,
    ) -> RemoteMetadataSearchResult {
        RemoteMetadataSearchResult {
            name: name.to_string(),
            production_year: year,
            premiere_date: None,
            overview: None,
            image_url: if has_img {
                Some("https://example.com/poster.jpg".to_string())
            } else {
                None
            },
            search_provider_name: Some(provider.to_string()),
            provider_ids: ids
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            raw_json: json!({"Name": name}),
        }
    }

    #[test]
    fn rank_and_filter_remote_search_results_drops_unrelated_anidb_and_promotes_exact_matches() {
        let query = RemoteMetadataSearchQuery {
            item_id: "sea1".to_string(),
            item_type: "Season".to_string(),
            series_id: Some("ser1".to_string()),
            name: "Mad Men".to_string(),
            year: None,
            imdb_id: String::new(),
            tmdb_id: String::new(),
            tvdb_id: String::new(),
        };

        let raw = vec![
            make_search_result(
                "Mrs. Pepperpot",
                Some(1983),
                "AniDB",
                &[("AniDB", "2738")],
                true,
            ),
            make_search_result(
                "Nomad: Megalobox 2",
                Some(2021),
                "AniDB",
                &[("AniDB", "15271")],
                true,
            ),
            make_search_result(
                "An Archdemon's Dilemma: How to Love Your Elf Bride",
                Some(2024),
                "AniDB",
                &[("AniDB", "17686")],
                true,
            ),
            make_search_result(
                "Man Made",
                Some(2006),
                "TheTVDB",
                &[("Tvdb", "85188")],
                true,
            ),
            make_search_result(
                "Danske Mad Men",
                Some(2011),
                "TheTVDB",
                &[
                    ("Imdb", "tt2094263"),
                    ("Tmdb", "211241"),
                    ("Tvdb", "253258"),
                ],
                true,
            ),
            make_search_result(
                "Mad Men",
                Some(2015),
                "TheMovieDb",
                &[("Tmdb", "342193")],
                true,
            ),
            make_search_result(
                "Mad Men",
                Some(2007),
                "TheTVDB",
                &[("Imdb", "tt0804503"), ("Tmdb", "1104"), ("Tvdb", "80337")],
                true,
            ),
        ];

        let ranked = rank_and_filter_remote_search_results(raw, &query);
        let names: Vec<(&str, Option<i32>)> = ranked
            .iter()
            .map(|r| (r.name.as_str(), r.production_year))
            .collect();

        assert_eq!(
            names,
            vec![
                ("Mad Men", Some(2007)),
                ("Mad Men", Some(2015)),
                ("Danske Mad Men", Some(2011)),
            ]
        );
    }

    #[test]
    fn rank_and_filter_remote_search_results_keeps_provider_id_matches_and_prefix_queries() {
        let id_query = RemoteMetadataSearchQuery {
            item_id: "mov1".to_string(),
            item_type: "Movie".to_string(),
            series_id: None,
            name: "Totally Different Title".to_string(),
            year: None,
            imdb_id: "tt0804503".to_string(),
            tmdb_id: String::new(),
            tvdb_id: String::new(),
        };
        let raw_id = vec![
            make_search_result("Unrelated", Some(2020), "AniDB", &[("AniDB", "1")], true),
            make_search_result(
                "Mad Men",
                Some(2007),
                "TheTVDB",
                &[("Imdb", "tt0804503")],
                true,
            ),
        ];
        let ranked_id = rank_and_filter_remote_search_results(raw_id, &id_query);
        assert_eq!(ranked_id.len(), 1);
        assert_eq!(ranked_id[0].name, "Mad Men");

        let partial_query = RemoteMetadataSearchQuery {
            item_id: "ser2".to_string(),
            item_type: "Series".to_string(),
            series_id: None,
            name: "Break".to_string(),
            year: None,
            imdb_id: String::new(),
            tmdb_id: String::new(),
            tvdb_id: String::new(),
        };
        let raw_partial = vec![
            make_search_result(
                "Mrs. Pepperpot",
                Some(1983),
                "AniDB",
                &[("AniDB", "2738")],
                true,
            ),
            make_search_result(
                "Breaking Bad",
                Some(2008),
                "TheTVDB",
                &[("Tvdb", "81189")],
                true,
            ),
        ];
        let ranked_partial = rank_and_filter_remote_search_results(raw_partial, &partial_query);
        assert_eq!(ranked_partial.len(), 1);
        assert_eq!(ranked_partial[0].name, "Breaking Bad");
    }

    #[test]
    fn date_and_float_parsers_handle_utf8_and_non_finite_safely() {
        assert_eq!(format_date_ymd(Some("2024-05-12T10:00:00Z")), "2024-05-12");
        assert_eq!(format_date_ymd(Some("2024-01-ää")), "2024-01-ää");
        assert_eq!(format_date_ymd(Some("2024-01-01ää")), "2024-01-01");
        assert!(parse_optional_f32("NaN", "Community Rating").is_err());
        assert!(parse_optional_f32("inf", "Community Rating").is_err());
        assert_eq!(parse_optional_f32("8.5", "Community Rating"), Ok(Some(8.5)));
    }
}
