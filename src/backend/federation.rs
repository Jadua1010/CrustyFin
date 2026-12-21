//! Unified Library: one library built from several Jellyfin servers.
//!
//! Every item, version, season, library and channel is tagged with the server it came from,
//! because ids and tokens only mean something to the server that issued them. Titles that
//! are on more than one server (matched by TMDb / IMDb / TVDB id, else by title and year)
//! become one card whose versions list every server's files.
//!
//! These functions are pure: they take what each server returned and build the combined
//! lists, so they are tested without a server. The one setting they read is "Best quality
//! only", kept here because titles are combined in many places, some off the UI thread.

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use super::models::{
    FederatedItemRef, FederatedViewSource, LibraryView, LiveTvChannel, MediaItem, MediaSourceItem,
    MusicArtist, MusicGenreItem, SeasonItem,
};
use super::normalizer::resolution_rank;

/// The server something came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginTag {
    pub user_id: String,
    /// `JellyfinServer::id` of the saved server.
    pub server_id: String,
    pub server_name: String,
}

/// Stamp `item` (and its versions) with the server it came from.
pub fn tag_item(item: &mut MediaItem, tag: &OriginTag) {
    item.origin_user_id = Some(tag.user_id.clone());
    item.origin_server_id = Some(tag.server_id.clone());
    item.origin_server_name = Some(tag.server_name.clone());
    if let Some(sources) = item.media_sources.as_mut() {
        for src in sources {
            tag_source(src, tag, &item.id, &item.title);
        }
    }
}

pub fn tag_items(items: &mut [MediaItem], tag: &OriginTag) {
    for item in items {
        tag_item(item, tag);
    }
}

fn tag_source(src: &mut MediaSourceItem, tag: &OriginTag, item_id: &str, item_title: &str) {
    src.origin_user_id = Some(tag.user_id.clone());
    src.origin_server_id = Some(tag.server_id.clone());
    src.origin_server_name = Some(tag.server_name.clone());
    if src.origin_item_id.is_none() {
        src.origin_item_id = Some(item_id.to_string());
    }
    if src.origin_item_title.is_none() && !item_title.trim().is_empty() {
        src.origin_item_title = Some(item_title.to_string());
    }
}

pub fn tag_seasons(seasons: &mut [SeasonItem], tag: &OriginTag) {
    for s in seasons {
        s.origin_user_id = Some(tag.user_id.clone());
        s.origin_server_id = Some(tag.server_id.clone());
    }
}

pub fn tag_views(views: &mut [LibraryView], tag: &OriginTag) {
    for v in views {
        v.origin_server_id = Some(tag.server_id.clone());
        v.origin_server_name = Some(tag.server_name.clone());
    }
}

pub fn tag_channels(channels: &mut [LiveTvChannel], tag: &OriginTag) {
    for c in channels {
        c.origin_server_id = Some(tag.server_id.clone());
        c.origin_server_name = Some(tag.server_name.clone());
    }
}

pub fn tag_artists(artists: &mut [MusicArtist], tag: &OriginTag) {
    for a in artists {
        a.origin_server_id = Some(tag.server_id.clone());
        a.origin_server_name = Some(tag.server_name.clone());
    }
}

/// Where this item lives, as a reference another server's copy can be listed beside.
pub fn item_ref(item: &MediaItem) -> FederatedItemRef {
    FederatedItemRef {
        user_id: item.origin_user_id.clone(),
        state: item.copy_state(),
        server_id: item.origin_server_id.clone().unwrap_or_default(),
        server_name: item.origin_server_name.clone().unwrap_or_default(),
        item_id: item.id.clone(),
        series_id: item.series_id.clone(),
        season_id: item.season_id.clone(),
    }
}

/// Every server's copy of `item`: its merged copies, or just itself.
pub fn item_origins(item: &MediaItem) -> Vec<FederatedItemRef> {
    if item.merged_origins.is_empty() {
        vec![item_ref(item)]
    } else {
        item.merged_origins.clone()
    }
}

/// Every server's copy of a season.
pub fn season_origins(season: &SeasonItem) -> Vec<FederatedItemRef> {
    if season.merged_origins.is_empty() {
        vec![season_ref(season)]
    } else {
        season.merged_origins.clone()
    }
}

fn season_ref(season: &SeasonItem) -> FederatedItemRef {
    FederatedItemRef {
        user_id: season.origin_user_id.clone(),
        state: super::models::CopyState {
            played: season.is_played,
            ..Default::default()
        },
        server_id: season.origin_server_id.clone().unwrap_or_default(),
        server_name: String::new(),
        item_id: season.id.clone(),
        series_id: Some(season.series_id.clone()).filter(|s| !s.is_empty()),
        season_id: Some(season.id.clone()),
    }
}

/// Lowercase letters and digits with single spaces, so "Spider-Man: No Way Home" and
/// "Spider Man No Way Home" compare equal. Non-Latin letters are kept.
pub fn normalize_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.replace('&', " and ").chars() {
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.extend(ch.to_lowercase());
        } else if !matches!(ch, '\'' | '’') {
            pending_space = true;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleKind {
    Movie,
    Series,
    Episode,
    Album,
}

fn title_kind(item: &MediaItem) -> Option<TitleKind> {
    let t = item.media_type.as_deref()?.to_ascii_lowercase();
    match t.as_str() {
        "movie" => Some(TitleKind::Movie),
        "series" => Some(TitleKind::Series),
        "episode" => Some(TitleKind::Episode),
        "musicalbum" => Some(TitleKind::Album),
        _ => None,
    }
}

/// Provider ids that identify a title, most trusted first.
fn providers_for(kind: TitleKind) -> &'static [&'static str] {
    match kind {
        TitleKind::Movie => &["Tmdb", "Imdb"],
        TitleKind::Series => &["Tvdb", "Tmdb", "Imdb"],
        TitleKind::Episode => &["Tvdb", "Imdb", "Tmdb"],
        TitleKind::Album => &["MusicBrainzAlbum", "MusicBrainzReleaseGroup"],
    }
}

fn kind_prefix(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Movie => "movie",
        TitleKind::Series => "series",
        TitleKind::Episode => "episode",
        TitleKind::Album => "album",
    }
}

/// Lookup keys for finding the same title on another server: one per provider id, plus the
/// title-and-year fallback. Matching keys still require compatible provider evidence.
fn identity_keys(item: &MediaItem, season_scope: bool) -> Vec<String> {
    let Some(kind) = title_kind(item) else {
        return Vec::new();
    };
    let prefix = kind_prefix(kind);
    let mut keys: Vec<String> = providers_for(kind)
        .iter()
        .filter_map(|p| {
            item.provider_id(p).map(|v| {
                format!(
                    "{prefix}::{}:{}",
                    p.to_ascii_lowercase(),
                    v.to_ascii_lowercase()
                )
            })
        })
        .collect();
    if !season_scope && let Some(fallback) = fallback_key(item, kind) {
        keys.push(format!("{prefix}::{fallback}"));
    }
    keys
}

fn fallback_key(item: &MediaItem, kind: TitleKind) -> Option<String> {
    match kind {
        TitleKind::Movie | TitleKind::Series => {
            let title = normalize_title(&item.title);
            (!title.is_empty() && item.year > 0)
                .then(|| format!("title_year:{title}::{}", item.year))
        }
        TitleKind::Episode => {
            let series = normalize_title(item.series_title.as_deref()?);
            let (s, e) = (item.season_number?, item.episode_number?);
            (!series.is_empty()).then(|| format!("{series}::S{s}E{e}"))
        }
        TitleKind::Album => {
            let title = normalize_title(&item.title);
            let artist = normalize_title(item.album_artist.as_deref().unwrap_or_default());
            (!title.is_empty()).then(|| format!("{artist}::{title}"))
        }
    }
}

/// A key can be ambiguous even if the first item we saw had no provider IDs.
/// Collect conflicting evidence before assigning any copies to cards.
fn ambiguous_keys(rows: &[(MediaItem, Vec<String>)]) -> HashSet<String> {
    let mut evidence = HashMap::new();
    let mut ambiguous = HashSet::new();
    for (item, keys) in rows {
        let Some(kind) = title_kind(item) else {
            continue;
        };
        for key in keys {
            for &provider in providers_for(kind) {
                let Some(id) = item.provider_id(provider) else {
                    continue;
                };
                let first = evidence.entry((key.as_str(), provider)).or_insert(id);
                if !first.eq_ignore_ascii_case(id) {
                    ambiguous.insert(key.clone());
                }
            }
        }
    }
    ambiguous
}

fn compatible(a: &MediaItem, b: &MediaItem, season_scope: bool) -> bool {
    let Some(kind) = title_kind(a) else {
        return false;
    };
    if title_kind(b) != Some(kind) {
        return false;
    }
    let mut shared = false;
    for p in providers_for(kind) {
        if let (Some(x), Some(y)) = (a.provider_id(p), b.provider_id(p)) {
            if !x.eq_ignore_ascii_case(y) {
                return false;
            }
            shared = true;
        }
    }
    if kind == TitleKind::Episode {
        let numbers = |m: &MediaItem| m.season_number.zip(m.episode_number);
        if let (Some(x), Some(y)) = (numbers(a), numbers(b))
            && x != y
        {
            return false;
        }
        if !season_scope && !shared && a.year > 0 && b.year > 0 && a.year != b.year {
            return false;
        }
    }
    true
}

/// Which copy's metadata a merged card shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeBase {
    /// The first server's (the signed-in server comes first).
    First,
    /// The copy with the best picture; ties go to the earlier server.
    BestResolution,
    /// The copy furthest into playback (Continue Watching).
    FurthestProgress,
}

static BEST_COPY_ONLY: AtomicBool = AtomicBool::new(false);

/// Turn "Best quality only" on or off for every title combined from now on.
pub fn set_best_copy_only(on: bool) {
    BEST_COPY_ONLY.store(on, Ordering::Relaxed);
}

fn best_copy_only() -> bool {
    BEST_COPY_ONLY.load(Ordering::Relaxed)
}

/// Group items so distinct media items with the same title/metadata land in one group —
/// across servers as well as separate items on the same server (for example across libraries
/// or unmerged cuts). Exact duplicate `(server_id, item_id)` entries are skipped.
pub fn group_items(per_server: Vec<Vec<MediaItem>>) -> Vec<Vec<MediaItem>> {
    group_copies(per_server, false)
}

fn group_copies(per_server: Vec<Vec<MediaItem>>, season_scope: bool) -> Vec<Vec<MediaItem>> {
    let mut seen = HashSet::new();
    let rows: Vec<_> = per_server
        .into_iter()
        .flatten()
        .filter(|m| m.id.is_empty() || seen.insert((m.origin_server_id.clone(), m.id.clone())))
        .map(|item| {
            let mut keys = identity_keys(&item, season_scope);
            if season_scope {
                if let Some((s, e)) = item.season_number.zip(item.episode_number) {
                    keys.push(format!("season::{s}::{e}"));
                } else {
                    keys.clear();
                }
            }
            (item, keys)
        })
        .collect();
    let ambiguous = ambiguous_keys(&rows);
    let mut groups: Vec<Vec<MediaItem>> = Vec::new();
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for (item, keys) in rows {
        let target = keys
            .iter()
            .filter(|k| !ambiguous.contains(*k))
            .find_map(|k| {
                index.get(k)?.iter().copied().find(|&g| {
                    groups[g]
                        .iter()
                        .all(|other| compatible(other, &item, season_scope))
                })
            });
        let g = target.unwrap_or_else(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        for k in keys {
            let entry = index.entry(k).or_default();
            if !entry.contains(&g) {
                entry.push(g);
            }
        }
        groups[g].push(item);
    }
    groups
}

/// One card for a group of copies of the same title. With "Best quality only" on, the card
/// offers only the best of its versions.
pub fn merge_group(group: Vec<MediaItem>, base: MergeBase) -> MediaItem {
    merge_group_with(group, base, best_copy_only())
}

fn merge_group_with(mut group: Vec<MediaItem>, base: MergeBase, best_only: bool) -> MediaItem {
    if group.len() == 1 {
        let mut item = group.pop().expect("one item");
        if best_only && let Some(list) = item.media_sources.as_mut() {
            keep_best(list, None);
        }
        return item;
    }
    let base_idx = match base {
        MergeBase::First => 0,
        MergeBase::BestResolution => group
            .iter()
            .enumerate()
            .max_by_key(|(i, m)| (resolution_rank(&m.resolution), std::cmp::Reverse(*i)))
            .map(|(i, _)| i)
            .unwrap_or(0),
        MergeBase::FurthestProgress => group
            .iter()
            .enumerate()
            .max_by_key(|(i, m)| {
                (
                    m.playback_position_seconds.unwrap_or(0),
                    std::cmp::Reverse(*i),
                )
            })
            .map(|(i, _)| i)
            .unwrap_or(0),
    };
    // The base copy goes first: its server and id are the card's.
    let base_item = group.remove(base_idx);
    group.insert(0, base_item);

    let origins: Vec<FederatedItemRef> = group.iter().map(item_ref).collect();
    let item_order: HashMap<(String, String), usize> = origins
        .iter()
        .enumerate()
        .map(|(i, o)| ((o.server_id.clone(), o.item_id.clone()), i))
        .collect();

    let mut sources: Vec<MediaSourceItem> = Vec::new();
    for item in &group {
        sources.extend(sources_of(item));
    }
    // Best picture first, then the base item's copy before the others.
    sources.sort_by_key(|s| {
        let key = (
            s.origin_server_id.clone().unwrap_or_default(),
            s.origin_item_id.clone().unwrap_or_default(),
        );
        (
            std::cmp::Reverse(source_rank(s)),
            item_order.get(&key).copied().unwrap_or(usize::MAX),
        )
    });

    let mut merged = group[0].clone();
    // "Continue Watching" and Next Up should play the copy carrying the resume point,
    // even when a higher resolution alternate has never been started.
    if base == MergeBase::FurthestProgress
        && group[0].playback_position_seconds.is_some_and(|p| p > 0)
    {
        sources.sort_by_key(|s| {
            s.origin_server_id != merged.origin_server_id
                || s.origin_item_id.as_ref() != Some(&merged.id)
        });
    }
    if best_only {
        // Continue Watching resumes the copy it was watched on, whatever its quality.
        let resumed = (base == MergeBase::FurthestProgress
            && merged.playback_position_seconds.is_some_and(|p| p > 0))
        .then_some((&merged.origin_server_id, merged.id.as_str()));
        keep_best(&mut sources, resumed);
    }
    if let Some(best) = group
        .iter()
        .map(|m| m.resolution.as_str())
        .max_by_key(|r| resolution_rank(r))
        .filter(|r| resolution_rank(r) > resolution_rank(&merged.resolution))
    {
        merged.resolution = best.to_string();
    }
    merged.date_created = group
        .iter()
        .filter_map(|m| m.date_created.clone())
        .max_by(|a, b| cmp_dates(a, b));
    merged.last_played_date = group
        .iter()
        .filter_map(|m| m.last_played_date.clone())
        .max_by(|a, b| cmp_dates(a, b));
    if merged.community_rating.is_none() {
        merged.community_rating = group.iter().find_map(|m| m.community_rating);
    }
    let mut providers = merged.provider_ids.clone().unwrap_or_default();
    for m in &group[1..] {
        for (k, v) in m.provider_ids.iter().flatten() {
            if !providers.keys().any(|e| e.eq_ignore_ascii_case(k)) {
                providers.insert(k.clone(), v.clone());
            }
        }
    }
    merged.provider_ids = (!providers.is_empty()).then_some(providers);
    if !sources.is_empty() {
        merged.media_sources = Some(sources);
    }
    merged.merged_origins = origins;
    merged.aggregate_copy_state();
    merged
}

/// A copy's versions, tagged with its server. A playable copy listing no versions gets one
/// standing for the item itself (Jellyfin's default version id is the item id), so every
/// server's copy can be picked.
fn sources_of(item: &MediaItem) -> Vec<MediaSourceItem> {
    if let Some(list) = item.media_sources.as_ref().filter(|l| !l.is_empty()) {
        let mut out = list.clone();
        for src in &mut out {
            if src.origin_user_id.is_none() {
                src.origin_user_id = item.origin_user_id.clone();
            }
            if src.origin_server_id.is_none() {
                src.origin_server_id = item.origin_server_id.clone();
            }
            if src.origin_server_name.is_none() {
                src.origin_server_name = item.origin_server_name.clone();
            }
            if src.origin_item_id.is_none() {
                src.origin_item_id = Some(item.id.clone());
            }
            if src.origin_item_title.is_none() && !item.title.trim().is_empty() {
                src.origin_item_title = Some(item.title.clone());
            }
        }
        return out;
    }
    let playable = matches!(
        title_kind(item),
        Some(TitleKind::Movie | TitleKind::Episode)
    );
    if !playable {
        return Vec::new();
    }
    vec![MediaSourceItem {
        origin_user_id: item.origin_user_id.clone(),
        id: item.id.clone(),
        name: item.resolution.clone(),
        path: None,
        container: None,
        size: None,
        bitrate: None,
        video_type: None,
        media_streams: item.media_streams.clone().unwrap_or_default(),
        origin_server_id: item.origin_server_id.clone(),
        origin_server_name: item.origin_server_name.clone(),
        origin_item_id: Some(item.id.clone()),
        origin_item_title: (!item.title.trim().is_empty()).then(|| item.title.clone()),
    }]
}

/// Picture size rank of a version, from its video stream.
fn source_rank(src: &MediaSourceItem) -> i32 {
    let video = src
        .media_streams
        .iter()
        .find(|t| t.stream_type.eq_ignore_ascii_case("Video"));
    let (w, h) = video
        .map(|v| (v.width.unwrap_or(0), v.height.unwrap_or(0)))
        .unwrap_or((0, 0));
    if w >= 3200 || h >= 1800 {
        5
    } else if w >= 2400 || h >= 1350 {
        3
    } else if w >= 1600 || h >= 900 {
        1
    } else if w >= 1100 || h >= 650 {
        0
    } else {
        -1
    }
}

/// A version's bitrate, from the file or else its picture.
fn source_bitrate(src: &MediaSourceItem) -> Option<i64> {
    src.bitrate
        .or_else(|| {
            src.media_streams
                .iter()
                .find(|t| t.stream_type.eq_ignore_ascii_case("Video"))
                .and_then(|v| v.bit_rate)
        })
        .filter(|b| *b > 0)
}

/// Drop the versions worse than the best: a smaller picture, or the same picture at a lower
/// bitrate when every version of that picture size reports one. `keep`, a copy's server and
/// item id, stays whatever its quality.
fn keep_best(sources: &mut Vec<MediaSourceItem>, keep: Option<(&Option<String>, &str)>) {
    let Some(top) = sources.iter().map(source_rank).max() else {
        return;
    };
    let rates: Vec<Option<i64>> = sources
        .iter()
        .filter(|s| source_rank(s) == top)
        .map(source_bitrate)
        .collect();
    let top_rate = rates
        .iter()
        .all(Option::is_some)
        .then(|| rates.iter().flatten().max().copied())
        .flatten();
    sources.retain(|s| {
        let kept = keep.is_some_and(|(server, id)| {
            &s.origin_server_id == server && s.origin_item_id.as_deref() == Some(id)
        });
        kept || (source_rank(s) == top && top_rate.is_none_or(|r| source_bitrate(s) == Some(r)))
    });
}

/// Compare Jellyfin dates (RFC 3339), parsing them where possible.
fn cmp_dates(a: &str, b: &str) -> std::cmp::Ordering {
    match (
        chrono::DateTime::parse_from_rfc3339(a),
        chrono::DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => std::cmp::Ordering::Greater,
        (Err(_), Ok(_)) => std::cmp::Ordering::Less,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

/// Movies or shows from every server, one card per title, in first-seen order.
pub fn merge_catalog(per_server: Vec<Vec<MediaItem>>) -> Vec<MediaItem> {
    group_items(per_server)
        .into_iter()
        .map(|g| merge_group(g, MergeBase::First))
        .collect()
}

/// Continue Watching from every server: the copy furthest in is kept (other servers' copies
/// become extra versions), newest-played first.
pub fn merge_resume(per_server: Vec<Vec<MediaItem>>) -> Vec<MediaItem> {
    let mut merged: Vec<MediaItem> = group_items(interleave(per_server))
        .into_iter()
        .map(|g| merge_group(g, MergeBase::FurthestProgress))
        .collect();
    // Servers order their lists by last play; dates (when known) order the combined list.
    merged.sort_by(|a, b| match (&a.last_played_date, &b.last_played_date) {
        (Some(x), Some(y)) => cmp_dates(y, x),
        _ => b
            .last_played_date
            .is_some()
            .cmp(&a.last_played_date.is_some()),
    });
    merged
}

/// Next Up from every server, alternating between servers so none crowds the others out.
pub fn merge_next_up(per_server: Vec<Vec<MediaItem>>) -> Vec<MediaItem> {
    group_items(interleave(per_server))
        .into_iter()
        .map(|g| merge_group(g, MergeBase::FurthestProgress))
        .collect()
}

/// Recently Added from every server: newest first, `limit` at most. A title on several servers
/// shows the best-quality copy's details.
pub fn merge_recent(per_server: Vec<Vec<MediaItem>>, limit: usize) -> Vec<MediaItem> {
    let mut merged: Vec<MediaItem> = group_items(per_server)
        .into_iter()
        .map(|g| merge_group(g, MergeBase::BestResolution))
        .collect();
    merged.sort_by(|a, b| match (&a.date_created, &b.date_created) {
        (Some(x), Some(y)) => cmp_dates(y, x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    merged.truncate(limit);
    merged
}

/// Take the first of each list, then the second of each, and so on.
fn interleave(per_server: Vec<Vec<MediaItem>>) -> Vec<Vec<MediaItem>> {
    let mut iters: Vec<std::vec::IntoIter<MediaItem>> =
        per_server.into_iter().map(|l| l.into_iter()).collect();
    let mut out = Vec::new();
    loop {
        let mut any = false;
        for it in iters.iter_mut() {
            if let Some(m) = it.next() {
                out.push(m);
                any = true;
            }
        }
        if !any {
            break;
        }
    }
    vec![out]
}

/// A show's seasons from every copy holding it (across servers or separate show items on one
/// server), matched by season number. Each merged season lists every copy's season id, so its
/// episodes can be fetched from all of them.
pub fn merge_seasons(per_server: Vec<Vec<SeasonItem>>) -> Vec<SeasonItem> {
    let multi = per_server.iter().filter(|l| !l.is_empty()).count() > 1;
    let mut seen_seasons: HashSet<(String, String)> = HashSet::new();
    let mut out: Vec<SeasonItem> = Vec::new();
    for list in per_server {
        for season in list {
            let origin = season.origin_server_id.clone().unwrap_or_default();
            if !seen_seasons.insert((origin, season.id.clone())) {
                continue;
            }
            let existing = out
                .iter_mut()
                .find(|s| season.season_number >= 0 && s.season_number == season.season_number);
            match existing {
                Some(s) => {
                    if s.merged_origins.is_empty() {
                        s.merged_origins = vec![season_ref(s)];
                    }
                    s.merged_origins.push(season_ref(&season));
                    s.episode_count = match (s.episode_count, season.episode_count) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    if s.overview.as_deref().is_none_or(str::is_empty) {
                        s.overview = season.overview;
                    }
                }
                None => out.push(season),
            }
        }
    }
    if multi || out.iter().any(|s| !s.merged_origins.is_empty()) {
        // Specials (season 0) last, the way they read in a merged list.
        out.sort_by_key(|s| (s.season_number <= 0, s.season_number));
    }
    out
}

/// A season's episodes from every copy holding it, matched by season and episode number.
pub fn merge_episodes(per_server: Vec<Vec<MediaItem>>) -> Vec<MediaItem> {
    let multi = per_server.iter().filter(|l| !l.is_empty()).count() > 1;
    let groups = group_copies(per_server, true);
    let any_merged = groups.iter().any(|g| g.len() > 1);
    let mut merged: Vec<MediaItem> = groups
        .into_iter()
        .map(|g| merge_group(g, MergeBase::First))
        .collect();
    if multi || any_merged {
        merged.sort_by_key(|e| {
            (
                e.season_number.unwrap_or(i32::MAX),
                e.episode_number.unwrap_or(i32::MAX),
            )
        });
    }
    merged
}

/// Prefer Jellyfin's Next Up from any linked profile to a fallback episode list.
/// When servers disagree, start with the earliest recommended episode and its own copy.
pub fn choose_series_episode(copies: Vec<(bool, Vec<MediaItem>)>) -> Option<MediaItem> {
    let next: HashSet<_> = copies
        .iter()
        .filter(|(recommended, _)| *recommended)
        .flat_map(|(_, rows)| rows.iter())
        .map(|m| (m.origin_server_id.clone(), m.id.clone()))
        .collect();
    let groups = group_copies(copies.into_iter().map(|(_, rows)| rows).collect(), true);
    let rank = |item: &MediaItem| {
        let priority = if next.contains(&(item.origin_server_id.clone(), item.id.clone())) {
            0
        } else if item.is_played != Some(true) {
            1
        } else {
            2
        };
        (
            priority,
            item.season_number == Some(0),
            item.season_number.unwrap_or(i32::MAX),
            item.episode_number.unwrap_or(i32::MAX),
        )
    };
    let mut best = groups
        .into_iter()
        .min_by_key(|g| g.iter().map(rank).min())?;
    let pick = best.iter().enumerate().min_by_key(|(_, m)| rank(m))?.0;
    best.swap(0, pick);
    let mut card = merge_group(best, MergeBase::First);
    if let Some(sources) = card.media_sources.as_mut() {
        sources.sort_by_key(|s| {
            s.origin_server_id != card.origin_server_id
                || s.origin_item_id.as_ref() != Some(&card.id)
        });
    }
    Some(card)
}

/// Libraries from every server. Same-named libraries of the same kind become one tab listing
/// each server's library; with `by_type`, every movie library becomes one tab, and every show
/// library another, whatever their names, on any server. The signed-in server's libraries keep
/// their ids, so tab order and hidden tabs saved for it still apply; another server's library
/// gets `"{server}::{id}"`.
pub fn merge_views(
    per_server: Vec<(OriginTag, Vec<LibraryView>)>,
    primary_server_id: &str,
    by_type: bool,
) -> Vec<LibraryView> {
    let mut out: Vec<LibraryView> = Vec::new();
    // Whether a tab gathers libraries of different names, so is named by its kind.
    let mut mixed_names: Vec<bool> = Vec::new();
    for (tag, views) in per_server {
        let is_primary = tag.server_id == primary_server_id;
        for mut view in views {
            let source = FederatedViewSource {
                server_id: tag.server_id.clone(),
                server_name: tag.server_name.clone(),
                view_id: view.id.clone(),
                collection_type: view.collection_type.clone(),
            };
            let by_kind = by_type && kind_tab_name(&view).is_some();
            let key = view_key(&view, by_type);
            if let Some(i) = out.iter().position(|v| {
                view_key(v, by_type) == key
                    && (by_kind
                        || !v
                            .federated_sources
                            .iter()
                            .any(|s| s.server_id == tag.server_id))
            }) {
                if normalize_title(&out[i].name) != normalize_title(&view.name) {
                    mixed_names[i] = true;
                }
                out[i].federated_sources.push(source);
                continue;
            }
            if !is_primary {
                view.id = format!("{}::{}", tag.server_id, view.id);
            }
            view.origin_server_id = Some(tag.server_id.clone());
            view.origin_server_name = Some(tag.server_name.clone());
            view.federated_sources = vec![source];
            out.push(view);
            mixed_names.push(false);
        }
    }
    for (view, mixed) in out.iter_mut().zip(mixed_names) {
        if let Some(name) = kind_tab_name(view).filter(|_| mixed) {
            view.name = name.to_string();
        }
    }
    // Two different libraries with the same name ("Movies" of films and "Movies" of home
    // videos) are told apart by server: the signed-in server's keeps its plain name.
    let names: Vec<String> = out.iter().map(|v| normalize_title(&v.name)).collect();
    for (i, view) in out.iter_mut().enumerate() {
        let duplicate = names.iter().filter(|n| **n == names[i]).count() > 1;
        if duplicate
            && view.origin_server_id.as_deref() != Some(primary_server_id)
            && let Some(server) = view.origin_server_name.clone().filter(|n| !n.is_empty())
        {
            view.name = format!("{} · {server}", view.name);
        }
    }
    out
}

fn view_key(v: &LibraryView, by_type: bool) -> (String, String) {
    let kind = v
        .collection_type
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = if by_type && kind_tab_name(v).is_some() {
        String::new()
    } else {
        normalize_title(&v.name)
    };
    (kind, name)
}

/// The tab name for a kind of library that can be combined by kind: movies and shows.
fn kind_tab_name(v: &LibraryView) -> Option<&'static str> {
    match v.collection_type.as_deref()?.to_ascii_lowercase().as_str() {
        "movies" => Some(tr("Movies")),
        "tvshows" => Some(tr("Shows")),
        _ => None,
    }
}

/// Artists from every server, one per name.
pub fn merge_artists(per_server: Vec<Vec<MusicArtist>>) -> Vec<MusicArtist> {
    let mut out: Vec<MusicArtist> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for list in per_server {
        for artist in list {
            let key = normalize_title(&artist.name);
            let artist_ref = FederatedItemRef {
                user_id: None,
                state: Default::default(),
                server_id: artist.origin_server_id.clone().unwrap_or_default(),
                server_name: artist.origin_server_name.clone().unwrap_or_default(),
                item_id: artist.id.clone(),
                series_id: None,
                season_id: None,
            };
            match by_name.get(&key).copied() {
                Some(i)
                    if !key.is_empty()
                        && !artist_origins(&out[i])
                            .iter()
                            .any(|o| o.server_id == artist_ref.server_id) =>
                {
                    let existing = &mut out[i];
                    if existing.merged_origins.is_empty() {
                        existing.merged_origins = artist_origins(existing);
                    }
                    existing.merged_origins.push(artist_ref);
                    existing.albums_count = match (existing.albums_count, artist.albums_count) {
                        (Some(a), Some(b)) => Some(a + b),
                        (a, b) => a.or(b),
                    };
                }
                _ => {
                    by_name.entry(key).or_insert(out.len());
                    out.push(artist);
                }
            }
        }
    }
    out
}

/// Every server's id for an artist.
pub fn artist_origins(artist: &MusicArtist) -> Vec<FederatedItemRef> {
    if !artist.merged_origins.is_empty() {
        return artist.merged_origins.clone();
    }
    vec![FederatedItemRef {
        user_id: None,
        state: Default::default(),
        server_id: artist.origin_server_id.clone().unwrap_or_default(),
        server_name: artist.origin_server_name.clone().unwrap_or_default(),
        item_id: artist.id.clone(),
        series_id: None,
        season_id: None,
    }]
}

/// Music genres from every server, one per name, with their counts added up.
pub fn merge_genres(per_server: Vec<Vec<MusicGenreItem>>) -> Vec<MusicGenreItem> {
    let mut out: Vec<MusicGenreItem> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for genre in per_server.into_iter().flatten() {
        let key = normalize_title(&genre.name);
        match by_name.get(&key).copied() {
            Some(i) => {
                let g = &mut out[i];
                g.album_count = sum_opt(g.album_count, genre.album_count);
                g.song_count = sum_opt(g.song_count, genre.song_count);
            }
            None => {
                by_name.insert(key, out.len());
                out.push(genre);
            }
        }
    }
    out.sort_by_key(|g| g.name.to_lowercase());
    out
}

fn sum_opt(a: Option<i32>, b: Option<i32>) -> Option<i32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        (x, y) => x.or(y),
    }
}

/// Music tracks from several servers: a track another server already listed (same album, disc,
/// track number and title) is left out, so an album held twice plays once. A server's own
/// duplicates are kept.
pub fn merge_tracks(per_server: Vec<Vec<MediaItem>>) -> Vec<MediaItem> {
    let key = |t: &MediaItem| {
        format!(
            "{}::{}::{}::{}::{}",
            normalize_title(
                t.album_artist
                    .as_deref()
                    .or_else(|| t.artists.as_ref()?.first().map(String::as_str))
                    .unwrap_or_default()
            ),
            normalize_title(t.album.as_deref().unwrap_or_default()),
            t.season_number.unwrap_or(1),
            t.episode_number.unwrap_or(0),
            normalize_title(&t.title)
        )
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for list in per_server {
        let mut mine: HashSet<String> = HashSet::new();
        for track in list {
            let k = key(&track);
            if seen.contains(&k) {
                continue;
            }
            mine.insert(k);
            out.push(track);
        }
        seen.extend(mine);
    }
    out
}

/// Order a combined list by title, the way each server orders its own library.
pub fn sort_by_title(items: &mut [MediaItem]) {
    items.sort_by_cached_key(|m| normalize_title(m.title.trim_start_matches("The ")));
}

/// Order a combined filmography newest first: by year, then release date, then title. Titles
/// with no year go last.
pub fn sort_newest_first(items: &mut [MediaItem]) {
    items.sort_by(|a, b| {
        b.year
            .cmp(&a.year)
            .then_with(|| match (&a.premiere_date, &b.premiere_date) {
                (Some(x), Some(y)) => cmp_dates(y, x),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| {
                normalize_title(a.title.trim_start_matches("The "))
                    .cmp(&normalize_title(b.title.trim_start_matches("The ")))
            })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::normalizer::normalize_jellyfin_item;

    fn tag(id: &str) -> OriginTag {
        OriginTag {
            user_id: format!("user-{id}"),
            server_id: id.into(),
            server_name: format!("{id} name"),
        }
    }

    fn movie(
        server: &str,
        id: &str,
        title: &str,
        year: i32,
        providers: serde_json::Value,
        height: i64,
    ) -> MediaItem {
        let mut m = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": id,
                "Name": title,
                "Type": "Movie",
                "ProductionYear": year,
                "ProviderIds": providers,
                "MediaSources": [{
                    "Id": format!("{id}-src"),
                    "Name": format!("{title} {height}p"),
                    "MediaStreams": [{"Index": 0, "Type": "Video", "Codec": "hevc", "Height": height, "Width": height * 16 / 9}]
                }]
            }),
            &format!("http://{server}.local:8096"),
        );
        tag_item(&mut m, &tag(server));
        m
    }

    fn series(
        server: &str,
        id: &str,
        title: &str,
        year: i32,
        providers: serde_json::Value,
    ) -> MediaItem {
        let mut m = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": id, "Name": title, "Type": "Series", "ProductionYear": year, "ProviderIds": providers
            }),
            "http://x:8096",
        );
        tag_item(&mut m, &tag(server));
        m
    }

    fn episode(server: &str, id: &str, series_title: &str, s: i32, e: i32) -> MediaItem {
        let mut m = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": id, "Name": format!("Ep {e}"), "Type": "Episode", "SeriesName": series_title,
                "SeriesId": format!("{server}-series"), "SeasonId": format!("{server}-s{s}"),
                "ParentIndexNumber": s, "IndexNumber": e
            }),
            "http://x:8096",
        );
        tag_item(&mut m, &tag(server));
        m
    }

    fn season(server: &str, id: &str, number: i32) -> SeasonItem {
        let mut s = crate::backend::normalizer::normalize_season_item(
            &serde_json::json!({"Id": id, "Name": format!("Season {number}"), "SeriesId": format!("{server}-series"), "IndexNumber": number}),
            "http://x:8096",
        );
        s.origin_server_id = Some(server.into());
        s
    }

    #[test]
    fn continue_watching_defaults_to_the_copy_that_has_progress() {
        let mut a = movie("a", "theatrical", "Heat", 1995, serde_json::json!({}), 1080);
        a.playback_position_seconds = Some(1234);
        let b = movie("b", "other", "Heat", 1995, serde_json::json!({}), 2160);
        let card = merge_resume(vec![vec![a], vec![b]]).pop().unwrap();
        assert_eq!(
            card.media_sources.as_ref().unwrap()[0]
                .origin_item_id
                .as_deref(),
            Some("theatrical")
        );
        assert_eq!(card.state_for(Some("a"), "theatrical").progress, Some(1234));
        assert_eq!(card.state_for(Some("b"), "other").progress.unwrap_or(0), 0);
    }

    #[test]
    fn ambiguous_fallback_cannot_bridge_conflicting_ids_in_any_order() {
        let rows = [
            movie("a", "a", "Heat", 1995, serde_json::json!({}), 1080),
            movie(
                "b",
                "b",
                "Heat",
                1995,
                serde_json::json!({"Tmdb":"949"}),
                1080,
            ),
            movie(
                "c",
                "c",
                "Heat",
                1995,
                serde_json::json!({"Tmdb":"11111"}),
                1080,
            ),
        ];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let cards = merge_catalog(
                order
                    .into_iter()
                    .map(|i: usize| vec![rows[i].clone()])
                    .collect(),
            );
            assert_eq!(cards.len(), 3, "{order:?}");
        }
    }

    #[test]
    fn one_agreeing_provider_does_not_override_a_conflict() {
        let a = movie(
            "a",
            "a",
            "Heat",
            1995,
            serde_json::json!({"Tmdb":"949","Imdb":"tt1"}),
            1080,
        );
        let b = movie(
            "b",
            "b",
            "Heat",
            1995,
            serde_json::json!({"Tmdb":"949","Imdb":"tt2"}),
            1080,
        );
        assert_eq!(merge_catalog(vec![vec![a, b]]).len(), 2);
    }

    #[test]
    fn episode_and_unknown_season_conflicts_stay_separate() {
        let mut a = episode("a", "a", "Show", 1, 1);
        let mut b = episode("b", "b", "Show", 1, 1);
        a.provider_ids = Some([("Tvdb".into(), "1".into())].into());
        b.provider_ids = Some([("Tvdb".into(), "2".into())].into());
        assert_eq!(merge_episodes(vec![vec![a], vec![b]]).len(), 2);
        assert_eq!(
            merge_seasons(vec![vec![season("a", "a", -1)], vec![season("b", "b", -1)]]).len(),
            2
        );
    }

    #[test]
    fn split_seasons_with_identical_jellyfin_ids_keep_distinct_ui_keys() {
        let a = season("a", "shared", 1);
        let b = season("b", "shared", 2);
        let second = b.key();
        let seasons = merge_seasons(vec![vec![a], vec![b]]);
        assert!(!seasons[0].contains_key(&second));
        assert!(seasons[1].contains_key(&second));
        assert_eq!(season_origins(&seasons[1])[0].item_id, "shared");
        let show = series("a", "series", "Show", 2000, serde_json::json!({}));
        let menu = crate::backend::metadata::season_to_media_item(&seasons[1], &show);
        assert_eq!(menu.origin_server_id.as_deref(), Some("b"));
    }

    #[test]
    fn next_up_beats_fallback_and_preserves_recommended_copy() {
        let fallback = vec![
            episode("a", "early", "Show", 1, 1),
            episode("a", "dup", "Show", 1, 4),
        ];
        let next = episode("b", "chosen", "Show", 1, 4);
        let chosen = choose_series_episode(vec![(false, fallback), (true, vec![next])]).unwrap();
        assert_eq!(chosen.id, "chosen");
        assert_eq!(chosen.merged_origins.len(), 2);
        assert_eq!(
            chosen.media_sources.unwrap()[0].origin_item_id.as_deref(),
            Some("chosen")
        );
    }

    #[test]
    fn a_filmography_from_two_servers_is_one_list_newest_first() {
        let nas = vec![
            movie("nas", "a1", "Old One", 1999, serde_json::json!({"Tmdb": "1"}), 1080),
            movie("nas", "a2", "Shared", 2015, serde_json::json!({"Tmdb": "2"}), 720),
        ];
        let cloud = vec![
            movie("cloud", "b1", "Shared", 2015, serde_json::json!({"Tmdb": "2"}), 2160),
            movie("cloud", "b2", "Newest", 2023, serde_json::json!({"Tmdb": "3"}), 1080),
            movie("cloud", "b3", "Undated", 0, serde_json::json!({"Tmdb": "4"}), 1080),
            movie("cloud", "b4", "Also 2015", 2015, serde_json::json!({"Tmdb": "5"}), 1080),
        ];
        let mut all = merge_catalog(vec![nas, cloud]);
        sort_newest_first(&mut all);
        let titles: Vec<&str> = all.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["Newest", "Also 2015", "Shared", "Old One", "Undated"]);
        let shared = all.iter().find(|m| m.title == "Shared").unwrap();
        assert_eq!(shared.server_count(), 2);
    }

    #[test]
    fn movies_with_the_same_tmdb_id_merge_across_servers() {
        let nas = movie(
            "nas",
            "a1",
            "The Matrix",
            1999,
            serde_json::json!({"Tmdb": "603"}),
            1080,
        );
        let cloud = movie(
            "cloud",
            "b7",
            "Matrix",
            1999,
            serde_json::json!({"tmdb": "603", "Imdb": "tt0133093"}),
            2160,
        );
        let merged = merge_catalog(vec![vec![nas], vec![cloud]]);
        assert_eq!(merged.len(), 1);
        let m = &merged[0];
        // The first server's copy is the card; both servers' files are versions.
        assert_eq!(m.id, "a1");
        assert_eq!(m.origin_server_id.as_deref(), Some("nas"));
        assert_eq!(m.server_count(), 2);
        assert!(m.has_id("b7"));
        let sources = m.media_sources.as_ref().unwrap();
        assert_eq!(sources.len(), 2);
        // Best picture first, each version keeping its own server and item id.
        assert_eq!(sources[0].origin_server_id.as_deref(), Some("cloud"));
        assert_eq!(sources[0].origin_item_id.as_deref(), Some("b7"));
        assert_eq!(sources[1].origin_item_id.as_deref(), Some("a1"));
        assert_eq!(m.provider_id("imdb"), Some("tt0133093"));
    }

    #[test]
    fn movies_match_on_imdb_or_title_and_year_when_tmdb_is_missing() {
        let a = movie(
            "nas",
            "a1",
            "Heat",
            1995,
            serde_json::json!({"Imdb": "tt0113277"}),
            1080,
        );
        let b = movie(
            "cloud",
            "b1",
            "Heat",
            1995,
            serde_json::json!({"Imdb": "TT0113277"}),
            1080,
        );
        assert_eq!(merge_catalog(vec![vec![a], vec![b]]).len(), 1);

        let a = movie(
            "nas",
            "a2",
            "Spider-Man: No Way Home",
            2021,
            serde_json::json!({}),
            1080,
        );
        let b = movie(
            "cloud",
            "b2",
            "Spider Man No Way Home",
            2021,
            serde_json::json!({}),
            720,
        );
        assert_eq!(merge_catalog(vec![vec![a], vec![b]]).len(), 1);
    }

    #[test]
    fn different_titles_years_or_provider_ids_stay_apart() {
        // Remake: same title, different year.
        let a = movie("nas", "a1", "Dune", 1984, serde_json::json!({}), 1080);
        let b = movie("cloud", "b1", "Dune", 2021, serde_json::json!({}), 1080);
        assert_eq!(merge_catalog(vec![vec![a], vec![b]]).len(), 2);
        // Same title and year but different TMDb ids: the ids win.
        let a = movie(
            "nas",
            "a2",
            "Twins",
            2000,
            serde_json::json!({"Tmdb": "1"}),
            1080,
        );
        let b = movie(
            "cloud",
            "b2",
            "Twins",
            2000,
            serde_json::json!({"Tmdb": "2"}),
            1080,
        );
        assert_eq!(merge_catalog(vec![vec![a], vec![b]]).len(), 2);
        // No year: never matched on title alone.
        let a = movie("nas", "a3", "Untitled", 0, serde_json::json!({}), 1080);
        let b = movie("cloud", "b3", "Untitled", 0, serde_json::json!({}), 1080);
        assert_eq!(merge_catalog(vec![vec![a], vec![b]]).len(), 2);
    }

    #[test]
    fn distinct_items_with_same_title_on_one_server_merge_into_one_card_with_all_versions() {
        let a = movie(
            "nas",
            "a1",
            "Alien",
            1979,
            serde_json::json!({"Tmdb": "348"}),
            1080,
        );
        let b = movie(
            "nas",
            "a2",
            "Alien",
            1979,
            serde_json::json!({"Tmdb": "348"}),
            2160,
        );
        let merged = merge_catalog(vec![vec![a, b]]);
        assert_eq!(merged.len(), 1);
        let m = &merged[0];
        assert_eq!(m.server_count(), 1);
        assert_eq!(m.merged_origins.len(), 2);
        assert!(m.has_id("a1") && m.has_id("a2"));
        let sources = m.media_sources.as_ref().unwrap();
        assert_eq!(sources.len(), 2);
        // Best picture first, each version keeping its own item id on the same server.
        assert_eq!(sources[0].origin_item_id.as_deref(), Some("a2"));
        assert_eq!(sources[1].origin_item_id.as_deref(), Some("a1"));
    }

    #[test]
    fn exact_same_item_id_on_one_server_is_not_duplicated() {
        let a = movie(
            "nas",
            "a1",
            "Alien",
            1979,
            serde_json::json!({"Tmdb": "348"}),
            1080,
        );
        let merged = merge_catalog(vec![vec![a.clone(), a]]);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].merged_origins.is_empty());
        assert_eq!(merged[0].media_sources.as_ref().map(Vec::len), Some(1));
    }

    #[test]
    fn same_server_and_multi_server_copies_combine_into_one_card_and_series_seasons() {
        let a1 = movie(
            "nas",
            "a1",
            "Heat",
            1995,
            serde_json::json!({"Tmdb": "949"}),
            1080,
        );
        let a2 = movie(
            "nas",
            "a2",
            "Heat",
            1995,
            serde_json::json!({"Tmdb": "949"}),
            2160,
        );
        let b1 = movie(
            "cloud",
            "b1",
            "Heat",
            1995,
            serde_json::json!({"Tmdb": "949"}),
            720,
        );
        let merged = merge_catalog(vec![vec![a1, a2], vec![b1]]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].server_count(), 2);
        assert_eq!(merged[0].merged_origins.len(), 3);
        assert_eq!(merged[0].media_sources.as_ref().map(Vec::len), Some(3));

        // Two separate Series entries on the same server (e.g. TV Shows + 4K TV Shows).
        let s1 = series(
            "nas",
            "s-1080",
            "Severance",
            2022,
            serde_json::json!({"Tvdb": "371980"}),
        );
        let s2 = series(
            "nas",
            "s-4k",
            "Severance",
            2022,
            serde_json::json!({"Tvdb": "371980"}),
        );
        let merged_shows = merge_catalog(vec![vec![s1, s2]]);
        assert_eq!(merged_shows.len(), 1);
        assert_eq!(merged_shows[0].merged_origins.len(), 2);

        let seasons = merge_seasons(vec![
            vec![season("nas", "sn-1080", 1)],
            vec![season("nas", "sn-4k", 1)],
        ]);
        assert_eq!(seasons.len(), 1);
        assert_eq!(season_origins(&seasons[0]).len(), 2);

        let eps = merge_episodes(vec![
            vec![episode("nas", "ep-1080", "Severance", 1, 1)],
            vec![episode("nas", "ep-4k", "Severance", 1, 1)],
        ]);
        assert_eq!(eps.len(), 1);
        assert_eq!(eps[0].media_sources.as_ref().map(Vec::len), Some(2));
    }

    #[test]
    fn a_third_server_joins_an_existing_group_once() {
        let a = movie(
            "nas",
            "a1",
            "Up",
            2009,
            serde_json::json!({"Tmdb": "14160"}),
            1080,
        );
        let b = movie(
            "cloud",
            "b1",
            "Up",
            2009,
            serde_json::json!({"Imdb": "tt1049413"}),
            1080,
        );
        let c = movie(
            "box",
            "c1",
            "Up",
            2009,
            serde_json::json!({"Tmdb": "14160", "Imdb": "tt1049413"}),
            720,
        );
        let merged = merge_catalog(vec![vec![a], vec![b], vec![c]]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].server_count(), 3);
    }

    #[test]
    fn played_and_favourite_flags_combine_and_progress_keeps_the_furthest() {
        let mut a = movie(
            "nas",
            "a1",
            "Up",
            2009,
            serde_json::json!({"Tmdb": "1"}),
            1080,
        );
        let mut b = movie(
            "cloud",
            "b1",
            "Up",
            2009,
            serde_json::json!({"Tmdb": "1"}),
            1080,
        );
        a.is_played = Some(false);
        b.is_played = Some(true);
        a.is_favorite = Some(true);
        b.is_favorite = Some(false);
        a.playback_position_seconds = Some(100);
        b.playback_position_seconds = Some(900);
        a.last_played_date = Some("2026-01-01T10:00:00.0000000Z".into());
        b.last_played_date = Some("2026-02-01T10:00:00.0000000Z".into());
        let resume = merge_resume(vec![vec![a.clone()], vec![b.clone()]]);
        assert_eq!(resume.len(), 1);
        // Continue Watching keeps the copy furthest in.
        assert_eq!(resume[0].id, "b1");
        assert_eq!(resume[0].playback_position_seconds, Some(900));
        let card = merge_catalog(vec![vec![a], vec![b]]).remove(0);
        assert_eq!(card.is_played, Some(true));
        assert_eq!(card.is_favorite, Some(true));
        assert_eq!(
            card.last_played_date.as_deref(),
            Some("2026-02-01T10:00:00.0000000Z")
        );
    }

    #[test]
    fn continue_watching_orders_by_last_play_across_servers() {
        let mut old = movie("nas", "a1", "Old", 2001, serde_json::json!({}), 1080);
        let mut new = movie("cloud", "b1", "New", 2002, serde_json::json!({}), 1080);
        old.last_played_date = Some("2026-01-01T00:00:00Z".into());
        new.last_played_date = Some("2026-03-01T00:00:00Z".into());
        let merged = merge_resume(vec![vec![old], vec![new]]);
        assert_eq!(
            merged.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["b1", "a1"]
        );
    }

    #[test]
    fn recently_added_is_newest_first_and_capped() {
        let mut a = movie("nas", "a1", "A", 2001, serde_json::json!({}), 1080);
        let mut b = movie("cloud", "b1", "B", 2002, serde_json::json!({}), 1080);
        let mut c = movie("cloud", "b2", "C", 2003, serde_json::json!({}), 1080);
        a.date_created = Some("2026-01-02T00:00:00.0000000Z".into());
        b.date_created = Some("2026-01-03T00:00:00.0000000Z".into());
        c.date_created = Some("2026-01-01T00:00:00.0000000Z".into());
        let merged = merge_recent(vec![vec![a], vec![b, c]], 2);
        assert_eq!(
            merged.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["b1", "a1"]
        );
    }

    #[test]
    fn series_merge_by_tvdb_and_seasons_split_across_servers_combine() {
        let a = series(
            "nas",
            "s-a",
            "Severance",
            2022,
            serde_json::json!({"Tvdb": "371980"}),
        );
        let b = series(
            "cloud",
            "s-b",
            "Severance",
            2022,
            serde_json::json!({"Tvdb": "371980"}),
        );
        let merged = merge_catalog(vec![vec![a], vec![b]]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].merged_origins.len(), 2);
        assert_eq!(merged[0].merged_origins[1].item_id, "s-b");

        // Season 1 on the NAS, seasons 1 and 2 on the cloud box.
        let seasons = merge_seasons(vec![
            vec![season("nas", "nas-s1", 1)],
            vec![
                season("cloud", "cloud-s1", 1),
                season("cloud", "cloud-s2", 2),
            ],
        ]);
        assert_eq!(seasons.len(), 2);
        assert_eq!(seasons[0].id, "nas-s1");
        let s1: Vec<_> = season_origins(&seasons[0])
            .into_iter()
            .map(|o| o.item_id)
            .collect();
        assert_eq!(s1, ["nas-s1", "cloud-s1"]);
        assert_eq!(season_origins(&seasons[1])[0].server_id, "cloud");
        assert_eq!(
            season_origins(&seasons[1])[0].series_id.as_deref(),
            Some("cloud-series")
        );

        let eps = merge_episodes(vec![
            vec![
                episode("nas", "n1", "Severance", 1, 1),
                episode("nas", "n2", "Severance", 1, 2),
            ],
            vec![
                episode("cloud", "c2", "Severance", 1, 2),
                episode("cloud", "c3", "Severance", 1, 3),
            ],
        ]);
        assert_eq!(
            eps.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["n1", "n2", "c3"]
        );
        let both = &eps[1];
        assert_eq!(both.server_count(), 2);
        // Each server's copy can be played from its own server.
        let ids: Vec<_> = both
            .media_sources
            .as_ref()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s.origin_server_id.clone().unwrap(),
                    s.origin_item_id.clone().unwrap(),
                )
            })
            .collect();
        assert!(ids.contains(&("nas".into(), "n2".into())));
        assert!(ids.contains(&("cloud".into(), "c2".into())));
    }

    #[test]
    fn one_server_seasons_and_episodes_pass_through_unchanged() {
        let seasons = merge_seasons(vec![vec![season("nas", "x0", 0), season("nas", "x1", 1)]]);
        assert_eq!(
            seasons.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["x0", "x1"]
        );
        assert!(seasons.iter().all(|s| s.merged_origins.is_empty()));
        let eps = merge_episodes(vec![vec![
            episode("nas", "e2", "S", 1, 2),
            episode("nas", "e1", "S", 1, 1),
        ]]);
        assert_eq!(
            eps.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["e2", "e1"]
        );
    }

    #[test]
    fn episodes_in_continue_watching_match_on_show_and_number_but_not_remakes() {
        let mut us = episode("nas", "u1", "The Office", 1, 1);
        let mut uk = episode("cloud", "k1", "The Office", 1, 1);
        us.year = 2005;
        uk.year = 2001;
        assert_eq!(merge_resume(vec![vec![us.clone()], vec![uk]]).len(), 2);
        let mut copy = episode("cloud", "k2", "The Office", 1, 1);
        copy.year = 2005;
        assert_eq!(merge_resume(vec![vec![us], vec![copy]]).len(), 1);
    }

    #[test]
    fn libraries_merge_by_kind_and_name_and_keep_the_primary_ids() {
        let view = |id: &str, name: &str, ct: &str| LibraryView {
            id: id.into(),
            name: name.into(),
            collection_type: Some(ct.into()),
            origin_server_id: None,
            origin_server_name: None,
            federated_sources: Vec::new(),
        };
        let merged = merge_views(
            vec![
                (
                    tag("nas"),
                    vec![
                        view("m1", "Movies", "movies"),
                        view("t1", "TV Shows", "tvshows"),
                    ],
                ),
                (
                    tag("cloud"),
                    vec![
                        view("m2", "movies", "movies"),
                        view("a2", "Anime", "tvshows"),
                    ],
                ),
            ],
            "nas",
            false,
        );
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].id, "m1");
        assert_eq!(merged[0].federated_sources.len(), 2);
        assert_eq!(merged[0].federated_sources[1].view_id, "m2");
        assert_eq!(merged[2].id, "cloud::a2");
        assert_eq!(merged[2].federated_sources[0].view_id, "a2");
        assert_eq!(merged[2].origin_server_name.as_deref(), Some("cloud name"));
        assert_eq!(merged[2].name, "Anime");

        // Same name, different kind: two tabs, the other server's named after it.
        let clash = merge_views(
            vec![
                (tag("nas"), vec![view("m1", "Movies", "movies")]),
                (tag("cloud"), vec![view("h2", "Movies", "homevideos")]),
            ],
            "nas",
            false,
        );
        assert_eq!(clash.len(), 2);
        assert_eq!(clash[0].name, "Movies");
        assert_eq!(clash[1].name, "Movies · cloud name");
    }

    #[test]
    fn libraries_combined_by_kind_make_one_movies_tab_and_one_shows_tab() {
        let view = |id: &str, name: &str, ct: &str| LibraryView {
            id: id.into(),
            name: name.into(),
            collection_type: Some(ct.into()),
            origin_server_id: None,
            origin_server_name: None,
            federated_sources: Vec::new(),
        };
        let per_server = || {
            vec![
                (
                    tag("nas"),
                    vec![
                        view("m1", "Films", "movies"),
                        view("k1", "Kids Movies", "movies"),
                        view("t1", "TV", "tvshows"),
                        view("mu1", "Music", "music"),
                    ],
                ),
                (
                    tag("cloud"),
                    vec![
                        view("m2", "4K Movies", "movies"),
                        view("a2", "Anime", "tvshows"),
                        view("mu2", "Albums", "music"),
                    ],
                ),
            ]
        };
        let tabs = merge_views(per_server(), "nas", true);
        let names: Vec<&str> = tabs.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["Movies", "Shows", "Music", "Albums"]);
        // The signed-in server's first library keeps its id; every library is a source of
        // the tab, two of them on the same server.
        assert_eq!(tabs[0].id, "m1");
        let movie_views: Vec<&str> = tabs[0]
            .federated_sources
            .iter()
            .map(|s| s.view_id.as_str())
            .collect();
        assert_eq!(movie_views, ["m1", "k1", "m2"]);
        assert_eq!(tabs[1].id, "t1");
        assert_eq!(tabs[1].federated_sources.len(), 2);
        // Music still goes by name.
        assert_eq!(tabs[3].id, "cloud::mu2");

        // One library of a kind keeps its own name.
        let single = merge_views(
            vec![(tag("nas"), vec![view("m1", "Films", "movies")])],
            "nas",
            true,
        );
        assert_eq!(single[0].name, "Films");
        // Same-named libraries are one tab either way, and keep their name.
        let same = merge_views(
            vec![
                (tag("nas"), vec![view("m1", "Films", "movies")]),
                (tag("cloud"), vec![view("m2", "films", "movies")]),
            ],
            "nas",
            true,
        );
        assert_eq!(same.len(), 1);
        assert_eq!(same[0].name, "Films");
        // By name, the first call's libraries stay apart.
        assert_eq!(merge_views(per_server(), "nas", false).len(), 7);
    }

    fn with_bitrate(mut m: MediaItem, bitrate: i64) -> MediaItem {
        for src in m.media_sources.iter_mut().flatten() {
            src.bitrate = Some(bitrate);
        }
        m
    }

    fn version_servers(card: &MediaItem) -> Vec<String> {
        card.media_sources
            .iter()
            .flatten()
            .map(|s| s.origin_server_id.clone().unwrap_or_default())
            .collect()
    }

    #[test]
    fn best_quality_only_keeps_the_sharpest_copy_but_every_server_link() {
        let ids = serde_json::json!({"Tmdb": "603"});
        let hd = movie("nas", "a", "The Matrix", 1999, ids.clone(), 1080);
        let uhd = movie("cloud", "b", "The Matrix", 1999, ids.clone(), 2160);
        let sd = movie("box", "c", "The Matrix", 1999, ids.clone(), 480);
        let group = || vec![hd.clone(), uhd.clone(), sd.clone()];

        let every = merge_group_with(group(), MergeBase::First, false);
        assert_eq!(version_servers(&every), ["cloud", "nas", "box"]);
        let best = merge_group_with(group(), MergeBase::First, true);
        assert_eq!(version_servers(&best), ["cloud"]);
        // The card is still the first server's, and still knows every copy, so watched and
        // favorite changes reach them all.
        assert_eq!(best.id, "a");
        assert_eq!(best.merged_origins.len(), 3);
        assert_eq!(best.resolution, every.resolution);
    }

    #[test]
    fn best_quality_only_breaks_a_tie_on_bitrate_only_when_every_copy_reports_one() {
        let ids = serde_json::json!({"Tmdb": "603"});
        let low = with_bitrate(movie("nas", "a", "The Matrix", 1999, ids.clone(), 2160), 20_000_000);
        let high =
            with_bitrate(movie("cloud", "b", "The Matrix", 1999, ids.clone(), 2160), 60_000_000);
        let best = merge_group_with(vec![low.clone(), high.clone()], MergeBase::First, true);
        assert_eq!(version_servers(&best), ["cloud"]);

        // Same file on two servers: both stay, so either server can play it.
        let twin = with_bitrate(movie("box", "c", "The Matrix", 1999, ids.clone(), 2160), 60_000_000);
        let both = merge_group_with(vec![high.clone(), twin], MergeBase::First, true);
        assert_eq!(version_servers(&both), ["cloud", "box"]);

        // A copy without a bitrate can't be told worse, so both stay.
        let unknown = movie("box", "c", "The Matrix", 1999, ids, 2160);
        let unsure = merge_group_with(vec![low, unknown], MergeBase::First, true);
        assert_eq!(version_servers(&unsure).len(), 2);
    }

    #[test]
    fn best_quality_only_still_resumes_the_copy_continue_watching_was_watched_on() {
        let ids = serde_json::json!({"Tmdb": "603"});
        let mut hd = movie("nas", "a", "The Matrix", 1999, ids.clone(), 1080);
        hd.playback_position_seconds = Some(600);
        let uhd = movie("cloud", "b", "The Matrix", 1999, ids.clone(), 2160);
        let sd = movie("box", "c", "The Matrix", 1999, ids, 480);
        let card = merge_group_with(vec![sd, uhd, hd], MergeBase::FurthestProgress, true);
        assert_eq!(card.id, "a");
        assert_eq!(version_servers(&card), ["nas", "cloud"]);
    }

    #[test]
    fn best_quality_only_trims_one_items_own_versions_too() {
        let mut m = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "x", "Name": "Heat", "Type": "Movie",
                "MediaSources": [
                    {"Id": "x-hd", "Name": "1080p", "MediaStreams": [{"Index": 0, "Type": "Video", "Codec": "h264", "Height": 1080, "Width": 1920}]},
                    {"Id": "x-uhd", "Name": "2160p", "MediaStreams": [{"Index": 0, "Type": "Video", "Codec": "hevc", "Height": 2160, "Width": 3840}]}
                ]
            }),
            "http://nas.local:8096",
        );
        tag_item(&mut m, &tag("nas"));
        let every = merge_group_with(vec![m.clone()], MergeBase::First, false);
        assert_eq!(every.media_sources.as_ref().map(Vec::len), Some(2));
        let best = merge_group_with(vec![m], MergeBase::First, true);
        let ids: Vec<&str> = best.media_sources.iter().flatten().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["x-uhd"]);
    }

    #[test]
    fn artists_and_genres_combine_by_name() {
        let artist = |server: &str, id: &str, name: &str| MusicArtist {
            id: id.into(),
            name: name.into(),
            overview: None,
            genres: Vec::new(),
            primary_image_tag: None,
            backdrop_image_tags: None,
            poster_url: None,
            backdrop_url: None,
            albums_count: Some(2),
            origin_server_id: Some(server.into()),
            origin_server_name: None,
            merged_origins: Vec::new(),
        };
        let merged = merge_artists(vec![
            vec![artist("nas", "r1", "Radiohead")],
            vec![
                artist("cloud", "r2", "radiohead"),
                artist("cloud", "p2", "Portishead"),
            ],
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(artist_origins(&merged[0]).len(), 2);
        assert_eq!(merged[0].albums_count, Some(4));

        let genre = |name: &str, n: i32| MusicGenreItem {
            id: name.into(),
            name: name.into(),
            album_count: Some(n),
            song_count: None,
        };
        let genres = merge_genres(vec![
            vec![genre("Rock", 2)],
            vec![genre("rock", 3), genre("Jazz", 1)],
        ]);
        assert_eq!(genres.len(), 2);
        assert_eq!(
            genres
                .iter()
                .find(|g| g.name == "Rock")
                .unwrap()
                .album_count,
            Some(5)
        );
    }

    #[test]
    fn title_normalisation_ignores_punctuation_and_case() {
        assert_eq!(
            normalize_title("Spider-Man: No Way Home"),
            "spider man no way home"
        );
        assert_eq!(normalize_title("Tom & Jerry"), "tom and jerry");
        assert_eq!(normalize_title("Schindler's List"), "schindlers list");
        assert_eq!(normalize_title("Amélie"), "amélie");
    }

    #[test]
    fn merge_tracks_drops_another_servers_copy_but_keeps_a_servers_own() {
        let track = |id: &str, title: &str, n: i32, server: &str| {
            let mut t = normalize_jellyfin_item(
                &serde_json::json!({
                    "Id": id, "Name": title, "Type": "Audio",
                    "Album": "Lateralus", "IndexNumber": n, "ParentIndexNumber": 1
                }),
                "http://a",
            );
            tag_item(&mut t, &tag(server));
            t
        };
        let a = vec![
            track("a1", "Parabol", 4, "a"),
            track("a2", "Parabol", 4, "a"),
        ];
        let b = vec![
            track("b1", "Parabol", 4, "b"),
            track("b2", "Parabola", 5, "b"),
        ];
        let merged = merge_tracks(vec![a, b]);
        let ids: Vec<&str> = merged.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["a1", "a2", "b2"]);
    }
}
