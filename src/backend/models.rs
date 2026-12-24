#![allow(dead_code)]

use crate::i18n::tr;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedItem {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub container: String,
    pub primary_image_tag: Option<String>,
    pub playback_position_ticks: i64,
    pub run_time_ticks: i64,
    pub local_path: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JellyfinSession {
    pub server_url: String,
    pub user_id: String,
    pub username: String,
    pub token: String,
    pub server_name: Option<String>,
    pub server_id: Option<String>,
    pub primary_image_tag: Option<String>,
    #[serde(default)]
    pub local_url: Option<String>,
    #[serde(default)]
    pub remote_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JellyfinServer {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub local_url: Option<String>,
    #[serde(default)]
    pub remote_url: Option<String>,
    pub last_connected: Option<String>,
    pub last_user_id: Option<String>,
    pub last_username: Option<String>,
    pub ping_ms: Option<u64>,
    pub version: Option<String>,
}

impl JellyfinServer {
    /// Resolve cleaned `(local_url, remote_url)` slots, inferring from `self.url`
    /// when explicit slots are absent (such as legacy single-URL database rows).
    pub fn normalized_endpoints(&self) -> (Option<String>, Option<String>) {
        let mut local = self
            .local_url
            .as_deref()
            .map(super::normalizer::normalize_server_url)
            .filter(|u| !u.is_empty());
        let mut remote = self
            .remote_url
            .as_deref()
            .map(super::normalizer::normalize_server_url)
            .filter(|u| !u.is_empty());

        let fallback = super::normalizer::normalize_server_url(&self.url);
        if !fallback.is_empty() && local.is_none() && remote.is_none() {
            if super::normalizer::is_probable_local_url(&fallback) {
                local = Some(fallback);
            } else {
                remote = Some(fallback);
            }
        } else if !fallback.is_empty() {
            let matches_local = local
                .as_deref()
                .map(|l| super::normalizer::server_urls_equal(l, &fallback))
                .unwrap_or(false);
            let matches_remote = remote
                .as_deref()
                .map(|r| super::normalizer::server_urls_equal(r, &fallback))
                .unwrap_or(false);
            if !matches_local && !matches_remote {
                if super::normalizer::is_probable_local_url(&fallback) && local.is_none() {
                    local = Some(fallback);
                } else if remote.is_none() {
                    remote = Some(fallback);
                }
            }
        }

        if let (Some(l), Some(r)) = (&local, &remote)
            && super::normalizer::server_urls_equal(l, r)
        {
            remote = None;
        }

        (local, remote)
    }

    /// Return ordered endpoints `(is_local, url)` with the local LAN endpoint
    /// always prioritized before the remote HTTPS endpoint.
    pub fn endpoints_prioritized(&self) -> Vec<(bool, String)> {
        let (local, remote) = self.normalized_endpoints();
        let mut out = Vec::new();
        if let Some(l) = local {
            out.push((true, l));
        }
        if let Some(r) = remote {
            out.push((false, r));
        }
        if out.is_empty() {
            let clean = super::normalizer::normalize_server_url(&self.url);
            if !clean.is_empty() {
                out.push((super::normalizer::is_probable_local_url(&clean), clean));
            }
        }
        out
    }

    pub fn has_dual_endpoints(&self) -> bool {
        let (l, r) = self.normalized_endpoints();
        l.is_some() && r.is_some()
    }

    pub fn matches_url(&self, candidate: &str) -> bool {
        let clean = super::normalizer::normalize_server_url(candidate);
        if clean.is_empty() {
            return false;
        }
        if super::normalizer::server_urls_equal(&self.url, &clean) {
            return true;
        }
        let (l, r) = self.normalized_endpoints();
        l.as_deref()
            .map(|u| super::normalizer::server_urls_equal(u, &clean))
            .unwrap_or(false)
            || r.as_deref()
                .map(|u| super::normalizer::server_urls_equal(u, &clean))
                .unwrap_or(false)
    }

    pub fn is_endpoint_local(&self, active_url: &str) -> bool {
        let (local, remote) = self.normalized_endpoints();
        if local
            .as_deref()
            .map(|u| super::normalizer::server_urls_equal(u, active_url))
            .unwrap_or(false)
        {
            return true;
        }
        if remote
            .as_deref()
            .map(|u| super::normalizer::server_urls_equal(u, active_url))
            .unwrap_or(false)
        {
            return false;
        }
        super::normalizer::is_probable_local_url(active_url)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JellyfinPublicUser {
    pub id: String,
    pub name: String,
    pub primary_image_tag: Option<String>,
    pub has_password: Option<bool>,
    pub server_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    pub id: String,
    pub name: String,
    pub collection_type: Option<String>,
    /// The server this library lives on (Unified Library). `None` for a view built before
    /// tagging, which belongs to the signed-in server.
    #[serde(default)]
    pub origin_server_id: Option<String>,
    #[serde(default)]
    pub origin_server_name: Option<String>,
    /// Set when same-named libraries on several servers are shown as one tab: each server's own
    /// library id, so loading the tab asks every server for its part.
    #[serde(default)]
    pub federated_sources: Vec<FederatedViewSource>,
}

impl LibraryView {
    /// A secondary-only tab has a namespaced UI id. Always query its original view id.
    pub fn targets(&self) -> Vec<(String, String)> {
        if self.federated_sources.is_empty() {
            vec![(
                self.origin_server_id.clone().unwrap_or_default(),
                self.id.clone(),
            )]
        } else {
            self.federated_sources
                .iter()
                .map(|s| (s.server_id.clone(), s.view_id.clone()))
                .collect()
        }
    }
}

/// One server's library behind a combined Unified Library tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederatedViewSource {
    pub server_id: String,
    pub server_name: String,
    pub view_id: String,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyState {
    pub progress: Option<i64>,
    pub played: Option<bool>,
    pub favorite: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceKey {
    pub user_id: Option<String>,
    pub server_id: Option<String>,
    pub item_id: Option<String>,
    pub source_id: String,
}

impl MediaSourceItem {
    pub fn key(&self) -> SourceKey {
        SourceKey {
            user_id: self.origin_user_id.clone(),
            server_id: self.origin_server_id.clone(),
            item_id: self.origin_item_id.clone(),
            source_id: self.id.clone(),
        }
    }

    pub fn matches(&self, key: &SourceKey) -> bool {
        self.origin_user_id == key.user_id
            && self.origin_server_id == key.server_id
            && self.origin_item_id == key.item_id
            && self.id == key.source_id
    }
}

/// Where one copy of a title lives when the same title is on several servers. `item_id`,
/// `series_id` and `season_id` are that server's own ids: ids are only meaningful on the server
/// that issued them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederatedItemRef {
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub state: CopyState,
    pub server_id: String,
    pub server_name: String,
    pub item_id: String,
    #[serde(default)]
    pub series_id: Option<String>,
    #[serde(default)]
    pub season_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaStreamTrack {
    pub index: i32,
    pub stream_type: String, // Video, Audio, Subtitle
    pub codec: String,
    pub language: Option<String>,
    pub display_title: Option<String>,
    pub title: Option<String>,
    pub is_default: Option<bool>,
    pub is_forced: Option<bool>,
    pub channels: Option<i32>,
    pub channel_layout: Option<String>,
    pub bit_rate: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// A subtitle (or audio) file stored next to the video rather than inside it. The server
    /// serves it separately, so the player has to load it on its own.
    #[serde(default)]
    pub is_external: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSourceItem {
    #[serde(default)]
    pub origin_user_id: Option<String>,
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub container: Option<String>,
    pub size: Option<i64>,
    pub bitrate: Option<i64>,
    pub video_type: Option<String>,
    pub media_streams: Vec<MediaStreamTrack>,
    /// The server this file is on. Several servers' copies of a title are offered as versions,
    /// so playing one must go to its own server, with its own item id.
    #[serde(default)]
    pub origin_server_id: Option<String>,
    #[serde(default)]
    pub origin_server_name: Option<String>,
    #[serde(default)]
    pub origin_item_id: Option<String>,
    #[serde(default)]
    pub origin_item_title: Option<String>,
}

/// The skippable kinds of Jellyfin media segment (`MediaSegmentType`). Plugins such as Intro
/// Skipper detect these and publish them through the server's `/MediaSegments` API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSegmentKind {
    Intro,
    Outro,
    Recap,
    Preview,
    Commercial,
}

impl MediaSegmentKind {
    /// Parse the API's `Type`, sent as a name ("Intro") or, by some servers, as the enum's number.
    /// `Unknown` (0) and anything unrecognised return `None`.
    pub fn from_api(value: &serde_json::Value) -> Option<Self> {
        if let Some(n) = value.as_i64() {
            return match n {
                1 => Some(Self::Commercial),
                2 => Some(Self::Preview),
                3 => Some(Self::Recap),
                4 => Some(Self::Outro),
                5 => Some(Self::Intro),
                _ => None,
            };
        }
        match value.as_str()?.trim().to_ascii_lowercase().as_str() {
            "intro" => Some(Self::Intro),
            "outro" => Some(Self::Outro),
            "recap" => Some(Self::Recap),
            "preview" => Some(Self::Preview),
            "commercial" => Some(Self::Commercial),
            _ => None,
        }
    }

    pub fn skip_label(self) -> &'static str {
        match self {
            Self::Intro => "Skip Intro",
            Self::Outro => "Skip Credits",
            Self::Recap => "Skip Recap",
            Self::Preview => "Skip Preview",
            Self::Commercial => "Skip Ad",
        }
    }

    pub fn skipped_label(self) -> &'static str {
        match self {
            Self::Intro => "Intro skipped",
            Self::Outro => "Credits skipped",
            Self::Recap => "Recap skipped",
            Self::Preview => "Preview skipped",
            Self::Commercial => "Ad skipped",
        }
    }
}

/// A span of an item's timeline the player offers to skip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaSegment {
    pub kind: MediaSegmentKind,
    pub start_secs: f64,
    pub end_secs: f64,
}

/// Segments shorter than this are dropped: a skip button would flash and vanish.
const MIN_SKIPPABLE_SEGMENT_SECS: f64 = 2.0;
/// The skip button leaves this long before a segment ends, where skipping gains nothing.
pub const SKIP_PROMPT_TAIL_SECS: f64 = 1.0;
const TICKS_PER_SECOND: f64 = 10_000_000.0;

/// Parse a `/MediaSegments/{itemId}` response (`{"Items": [{"Type", "StartTicks", "EndTicks"}]}`)
/// into skippable segments sorted by start time. Unknown types and empty or tiny spans are skipped.
pub fn parse_media_segments(data: &serde_json::Value) -> Vec<MediaSegment> {
    let Some(items) = data["Items"].as_array() else {
        return Vec::new();
    };
    let mut segments: Vec<MediaSegment> = items
        .iter()
        .filter_map(|it| {
            let kind = MediaSegmentKind::from_api(&it["Type"])?;
            let start = it["StartTicks"].as_f64()? / TICKS_PER_SECOND;
            let end = it["EndTicks"].as_f64()? / TICKS_PER_SECOND;
            let start = start.max(0.0);
            (end - start >= MIN_SKIPPABLE_SEGMENT_SECS).then_some(MediaSegment {
                kind,
                start_secs: start,
                end_secs: end,
            })
        })
        .collect();
    segments.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
    segments
}

/// One trickplay resolution of a media source: `thumbnail_count` frames of `width` × `height`,
/// one every `interval_ms`, packed row by row into JPEG sheets of `tile_width` × `tile_height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrickplayInfo {
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub thumbnail_count: u32,
    pub interval_ms: u32,
}

/// Where one trickplay frame sits: its sheet, and its column and row within the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrickplayCell {
    pub sheet: u32,
    pub col: u32,
    pub row: u32,
}

/// The largest sheet grid accepted. Jellyfin's default is 10 × 10.
const MAX_TRICKPLAY_TILES_PER_SHEET: u32 = 1024;
/// The widest frame accepted, in pixels. Jellyfin's default is 320.
const MAX_TRICKPLAY_WIDTH: u32 = 4096;

impl TrickplayInfo {
    fn from_api(width_key: &str, v: &serde_json::Value) -> Option<Self> {
        let field = |name: &str| v[name].as_u64().and_then(|n| u32::try_from(n).ok());
        let info = Self {
            width: field("Width").or_else(|| width_key.parse().ok())?,
            height: field("Height")?,
            tile_width: field("TileWidth")?,
            tile_height: field("TileHeight")?,
            thumbnail_count: field("ThumbnailCount")?,
            interval_ms: field("Interval")?,
        };
        let tiles = info.tile_width.checked_mul(info.tile_height)?;
        (info.width > 0
            && info.width <= MAX_TRICKPLAY_WIDTH
            && info.height > 0
            && info.height <= MAX_TRICKPLAY_WIDTH
            && tiles > 0
            && tiles <= MAX_TRICKPLAY_TILES_PER_SHEET
            && info.thumbnail_count > 0
            && info.interval_ms > 0)
            .then_some(info)
    }

    /// The frame shown for `secs` into the item. The last frame also covers one interval past
    /// its own, where the runtime rounds up. Later times have no frame: a server can stop
    /// generating partway through an item.
    pub fn cell_at(&self, secs: f64) -> Option<TrickplayCell> {
        if !secs.is_finite() {
            return None;
        }
        let per_sheet = self.tile_width * self.tile_height;
        let frame = (secs.max(0.0) * 1000.0 / f64::from(self.interval_ms)).floor() as u64;
        let count = u64::from(self.thumbnail_count);
        if frame > count {
            return None;
        }
        let frame = frame.min(count - 1) as u32;
        let in_sheet = frame % per_sheet;
        Some(TrickplayCell {
            sheet: frame / per_sheet,
            col: in_sheet % self.tile_width,
            row: in_sheet / self.tile_width,
        })
    }
}

/// Media source ids compared without dashes or case, as Jellyfin writes GUIDs both ways.
fn same_guid(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.chars()
            .filter(|c| *c != '-')
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    norm(a) == norm(b)
}

/// Reads an item's `Trickplay` map (`{ mediaSourceId: { width: info } }`) for the version being
/// played. With no `source_id`, it uses the item's own id, the id of an item's only version. When
/// that version has several resolutions, the smallest at least `target_width` wide is used, or
/// the widest if none is that wide. `None` when the version has no usable trickplay.
pub fn parse_trickplay(
    item: &serde_json::Value,
    source_id: Option<&str>,
    target_width: u32,
) -> Option<TrickplayInfo> {
    let sources = item["Trickplay"].as_object()?;
    let wanted = source_id.or_else(|| item["Id"].as_str())?;
    let (_, widths) = sources.iter().find(|(id, _)| same_guid(id, wanted))?;
    let mut infos: Vec<TrickplayInfo> = widths
        .as_object()?
        .iter()
        .filter_map(|(w, v)| TrickplayInfo::from_api(w, v))
        .collect();
    infos.sort_by_key(|i| i.width);
    infos
        .iter()
        .find(|i| i.width >= target_width)
        .or_else(|| infos.last())
        .copied()
}

/// Whether the playhead reached a segment by playing into it (or by the item starting inside it)
/// rather than by a seek. Auto-skip acts only then, so it never undoes a deliberate jump.
/// `prev_pos` is the position one poll earlier, `None` right after the file or its segments load.
pub fn entered_by_playback(prev_pos: Option<f64>, pos: f64, segment_start: f64) -> bool {
    match prev_pos {
        None => true,
        Some(prev) => prev <= segment_start + 0.5 && pos >= prev && pos - prev < 3.0,
    }
}

/// Seconds before the end at which "Up next" appears when the server has no credits timestamps.
pub const UP_NEXT_LEAD_SECS: f64 = 25.0;
/// Seconds of credits that play, with a countdown, before the next episode starts.
pub const UP_NEXT_CREDITS_COUNTDOWN_SECS: f64 = 15.0;

/// When the "Up next" card shows during an item, and when its countdown starts the next episode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpNextWindow {
    pub show_at_secs: f64,
    pub autoplay_at_secs: f64,
}

/// The "Up next" timing for an item of `duration_secs`: from the start of its credits when the
/// server knows them (a countdown over the first seconds of the credits), otherwise over the last
/// few seconds. Both are media time, so pausing also pauses the countdown. `None` for items too
/// short to tell (or with no known length).
pub fn up_next_window(segments: &[MediaSegment], duration_secs: f64) -> Option<UpNextWindow> {
    if !duration_secs.is_finite() || duration_secs < 120.0 {
        return None;
    }
    // Credits in the second half; a segment marked "Outro" near the start is not the end credits.
    let credits_start = segments
        .iter()
        .filter(|s| s.kind == MediaSegmentKind::Outro && s.start_secs >= duration_secs * 0.5)
        .map(|s| s.start_secs)
        .find(|start| *start < duration_secs - 3.0);
    Some(match credits_start {
        Some(start) => UpNextWindow {
            show_at_secs: start,
            autoplay_at_secs: (start + UP_NEXT_CREDITS_COUNTDOWN_SECS).min(duration_secs),
        },
        None => UpNextWindow {
            show_at_secs: duration_secs - UP_NEXT_LEAD_SECS,
            autoplay_at_secs: duration_secs,
        },
    })
}

/// The episode after `current_id`: the next one in its season that has a file to play (missing
/// episodes are listed without one), else the first playable episode of the next season.
pub fn next_episode_after<'a>(
    server: Option<&str>,
    current_id: &str,
    current_season: &'a [MediaItem],
    next_season: Option<&'a [MediaItem]>,
) -> Option<&'a MediaItem> {
    let playable = |ep: &&MediaItem| ep.media_sources.as_ref().is_some_and(|s| !s.is_empty());
    let pos = current_season
        .iter()
        .position(|ep| ep.has_origin(server, current_id))?;
    current_season[pos + 1..]
        .iter()
        .find(playable)
        .or_else(|| next_season.and_then(|eps| eps.iter().find(playable)))
}

/// A Live TV channel and what it is showing now.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveTvChannel {
    pub id: String,
    pub name: String,
    /// The channel number as the tuner lists it ("7", "7.1").
    pub number: Option<String>,
    pub logo_url: Option<String>,
    pub program: Option<LiveTvProgram>,
    /// The server the channel is tuned through (Unified Library).
    pub origin_server_id: Option<String>,
    pub origin_server_name: Option<String>,
}

impl LiveTvChannel {
    pub fn ui_key(&self) -> String {
        format!("{:?}:{}", self.origin_server_id, self.id)
    }
}

/// One programme in the guide.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveTvProgram {
    pub name: String,
    pub episode_title: Option<String>,
    pub start: Option<chrono::DateTime<chrono::Utc>>,
    pub end: Option<chrono::DateTime<chrono::Utc>>,
}

impl LiveTvProgram {
    /// How far through the programme `now` is, 0..=1, when its times are known.
    pub fn progress_at(&self, now: chrono::DateTime<chrono::Utc>) -> Option<f32> {
        let (start, end) = (self.start?, self.end?);
        let total = (end - start).num_seconds();
        if total <= 0 {
            return None;
        }
        Some(((now - start).num_seconds() as f32 / total as f32).clamp(0.0, 1.0))
    }

    /// "9:00 – 10:30 pm" in local time, when both times are known.
    pub fn time_range_label(&self) -> Option<String> {
        // French reads times on a 24-hour clock: "21:00 – 22:30".
        if crate::i18n::language() == crate::i18n::Language::French {
            let hm = |t: chrono::DateTime<chrono::Utc>| {
                t.with_timezone(&chrono::Local).format("%H:%M").to_string()
            };
            return Some(format!("{} – {}", hm(self.start?), hm(self.end?)));
        }
        let fmt = |t: chrono::DateTime<chrono::Utc>| {
            let local = t.with_timezone(&chrono::Local);
            (
                local.format("%-I:%M").to_string(),
                local.format("%P").to_string(),
            )
        };
        let ((s, s_ampm), (e, e_ampm)) = (fmt(self.start?), fmt(self.end?));
        Some(if s_ampm == e_ampm {
            format!("{s} – {e} {e_ampm}")
        } else {
            format!("{s} {s_ampm} – {e} {e_ampm}")
        })
    }
}

/// A Live TV stream the server opened for playback (`/Items/{id}/PlaybackInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStreamInfo {
    pub media_source_id: String,
    /// The tuner stream to close when playback stops; reporting it with the stop closes it.
    pub live_stream_id: Option<String>,
    pub play_session_id: Option<String>,
    pub url: String,
}

/// A show one account took off Next Up. Jellyfin can't hide a show from Next Up, so this is
/// kept on this device. It holds only while Next Up still offers the same episode: watching on,
/// here or in another app, brings the show back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenNextUp {
    /// The saved server, as items' `origin_server_id` names it.
    pub server_id: String,
    pub user_id: String,
    pub series_id: String,
    /// The episode Next Up offered when the show was taken off.
    pub episode_id: String,
}

impl HiddenNextUp {
    /// The most kept; the oldest go first.
    pub const MAX_KEPT: usize = 500;

    fn is_for(&self, item: &MediaItem) -> bool {
        item.origin_server_id.as_deref() == Some(self.server_id.as_str())
            && item.origin_user_id.as_deref() == Some(self.user_id.as_str())
            && item.series_id.as_deref() == Some(self.series_id.as_str())
    }
}

/// One server's Next Up without the shows its account took off.
pub fn visible_next_up(items: &[MediaItem], hidden: &[HiddenNextUp]) -> Vec<MediaItem> {
    items
        .iter()
        .filter(|ep| !hidden.iter().any(|h| h.is_for(ep) && h.episode_id == ep.id))
        .cloned()
        .collect()
}

/// Bring back the shows an account has watched on: its Next Up (fresh from `server_id`) now
/// offers another episode. A show missing from the list stays hidden, since the server may only
/// have listed fewer. Returns whether anything changed.
pub fn release_watched_on(
    hidden: &mut Vec<HiddenNextUp>,
    server_id: &str,
    user_id: &str,
    next_up: &[MediaItem],
) -> bool {
    let before = hidden.len();
    hidden.retain(|h| {
        h.server_id != server_id
            || h.user_id != user_id
            || next_up
                .iter()
                .find(|ep| h.is_for(ep))
                .is_none_or(|ep| ep.id == h.episode_id)
    });
    hidden.len() != before
}

/// Unified Library settings: which saved servers are combined with the signed-in one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederationSettings {
    /// Show every member server's libraries together.
    #[serde(default)]
    pub enabled: bool,
    /// The other servers taking part. The signed-in server always takes part.
    #[serde(default)]
    pub members: Vec<FederationMember>,
    /// Marking a title watched (or finishing it) marks the other servers' copies of the same
    /// title too. Only the watched flag is copied, never a resume position.
    #[serde(default = "default_true")]
    pub sync_watched: bool,
    /// Keep the previous default for people who want one favorites list.
    #[serde(default = "default_true")]
    pub sync_favorites: bool,
    /// Every movie library is one tab, and every show library one tab, whatever their names
    /// and servers. Otherwise only libraries of the same kind and name share a tab.
    #[serde(default)]
    pub combine_libraries_by_type: bool,
    /// A title with copies of different quality offers only its best: the highest resolution,
    /// then the highest bitrate. Otherwise every copy is a version to pick, best first.
    #[serde(default)]
    pub best_copy_only: bool,
}

impl Default for FederationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            members: Vec::new(),
            sync_watched: true,
            sync_favorites: true,
            combine_libraries_by_type: false,
            best_copy_only: false,
        }
    }
}

/// A saved server taking part in the Unified Library, and the saved profile used on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FederationMember {
    /// `JellyfinServer::id` when it was added.
    pub server_id: String,
    /// Historical address for display only. Membership uses the stable saved server ID.
    #[serde(default)]
    pub server_url: String,
    pub user_id: String,
}

/// A version's label with the server it is on, for pickers that list several servers' files.
pub fn federated_source_label(src: &MediaSourceItem, show_server: bool) -> String {
    let label = source_label(src);
    match src
        .origin_server_name
        .as_deref()
        .filter(|n| show_server && !n.is_empty())
    {
        Some(server) => format!("{server} • {label}"),
        None => label,
    }
}

/// Labels for a list of selectable versions, keeping normal labels untouched and adding edition
/// titles or video specs when two versions would otherwise look identical.
pub fn federated_source_labels(
    sources: &[MediaSourceItem],
    show_server: bool,
    card_title: &str,
) -> Vec<String> {
    let card_norm = card_title.trim();
    let mut labels: Vec<String> = sources
        .iter()
        .map(|src| {
            let raw = source_label(src);
            let label = match src.origin_item_title.as_deref().map(str::trim).filter(|t| {
                !t.is_empty() && (card_norm.is_empty() || !t.eq_ignore_ascii_case(card_norm))
            }) {
                Some(t)
                    if src.name.trim().is_empty()
                        || (!card_norm.is_empty()
                            && src.name.trim().eq_ignore_ascii_case(card_norm)) =>
                {
                    t.to_string()
                }
                Some(t) if !raw.to_ascii_lowercase().contains(&t.to_ascii_lowercase()) => {
                    format!("{t} • {raw}")
                }
                _ => raw,
            };
            match src
                .origin_server_name
                .as_deref()
                .filter(|n| show_server && !n.is_empty())
            {
                Some(server) => format!("{server} • {label}"),
                None => label,
            }
        })
        .collect();

    disambiguate_labels(&mut labels, sources, source_spec_tag);
    disambiguate_labels(&mut labels, sources, source_detail_tag);
    labels
}

fn disambiguate_labels(
    labels: &mut [String],
    sources: &[MediaSourceItem],
    tag_fn: fn(&MediaSourceItem) -> Option<String>,
) {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for l in labels.iter() {
        *counts.entry(l.to_ascii_lowercase()).or_insert(0) += 1;
    }
    for (label, src) in labels.iter_mut().zip(sources.iter()) {
        if counts
            .get(&label.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
            > 1
            && let Some(tag) = tag_fn(src)
            && !label
                .to_ascii_lowercase()
                .contains(&tag.to_ascii_lowercase())
        {
            label.push_str(&format!(" · {tag}"));
        }
    }
}

fn source_spec_tag(src: &MediaSourceItem) -> Option<String> {
    let video = src
        .media_streams
        .iter()
        .find(|t| t.stream_type.eq_ignore_ascii_case("Video"));
    let res = video.and_then(|v| {
        let (w, h) = (v.width.unwrap_or(0), v.height.unwrap_or(0));
        if w >= 3200 || h >= 1800 {
            Some("4K".to_string())
        } else if w >= 2400 || h >= 1350 {
            Some("1440p".to_string())
        } else if w >= 1600 || h >= 900 {
            Some("1080p".to_string())
        } else if w >= 1100 || h >= 650 {
            Some("720p".to_string())
        } else if h > 0 {
            Some(format!("{h}p"))
        } else {
            None
        }
    });
    let codec = video
        .map(|v| v.codec.trim())
        .filter(|c| !c.is_empty())
        .map(str::to_ascii_uppercase);
    match (res, codec) {
        (Some(r), Some(c)) => Some(format!("{r} {c}")),
        (Some(r), None) => Some(r),
        (None, Some(c)) => Some(c),
        (None, None) => src
            .container
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_ascii_uppercase),
    }
}

fn source_detail_tag(src: &MediaSourceItem) -> Option<String> {
    if let Some(bytes) = src.size.filter(|&b| b > 0) {
        let gib = bytes as f64 / 1_073_741_824.0;
        if gib >= 1.0 {
            return Some(format!("{gib:.1} GB"));
        }
        let mib = bytes as f64 / 1_048_576.0;
        return Some(format!("{mib:.0} MB"));
    }
    if let Some(bps) = src.bitrate.filter(|&b| b > 0) {
        let mbps = bps as f64 / 1_000_000.0;
        return Some(format!("{mbps:.1} Mbps"));
    }
    src.path.as_deref().and_then(|p| {
        let mut parts = p.rsplit(['/', '\\']).filter(|s| !s.is_empty());
        let _file = parts.next()?;
        let parent = parts.next()?.trim();
        (!parent.is_empty()).then(|| parent.to_string())
    })
}

/// How a version is labelled in pickers: its name, else its container.
pub fn source_label(src: &MediaSourceItem) -> String {
    let name = src.name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    src.container
        .as_deref()
        .map(str::to_uppercase)
        .unwrap_or_else(|| "Primary".into())
}

/// The version of `next` that matches `current` (the version playing now), so moving to the
/// next episode keeps the 4K or the 1080p file the viewer chose. Matches on the version's name,
/// then on the tag after the last " - " (Jellyfin names versions after the file: "Show - 4K"),
/// then on the picture height. `None` keeps the default (first) version.
pub fn matching_source<'a>(
    current: &MediaSourceItem,
    next: &'a [MediaSourceItem],
) -> Option<&'a MediaSourceItem> {
    // With the Unified Library a title's versions can be on different servers: stay on the
    // server being played from when the next episode is there too.
    let same_server: Vec<&'a MediaSourceItem> = match current.origin_server_id.as_deref() {
        Some(origin) => next
            .iter()
            .filter(|s| s.origin_server_id.as_deref() == Some(origin))
            .collect(),
        None => Vec::new(),
    };
    let first = next.first();
    let not_default = |s: &&'a MediaSourceItem| first.is_some_and(|d| !std::ptr::eq(d, *s));
    let next: Vec<&'a MediaSourceItem> = if same_server.is_empty() {
        next.iter().collect()
    } else {
        same_server
    };
    if next.len() < 2 {
        return next.first().copied().filter(not_default);
    }
    let norm = |s: &str| s.trim().to_lowercase();
    let tag = |s: &str| s.rsplit_once(" - ").map(|(_, t)| norm(t));
    let height = |src: &MediaSourceItem| {
        src.media_streams
            .iter()
            .find(|t| t.stream_type.eq_ignore_ascii_case("Video"))
            .and_then(|t| t.height)
    };
    let name = norm(&current.name);
    let by_name = (!name.is_empty())
        .then(|| next.iter().copied().find(|s| norm(&s.name) == name))
        .flatten();
    let by_tag = || {
        let t = tag(&current.name)?;
        next.iter()
            .copied()
            .find(|s| tag(&s.name).as_deref() == Some(t.as_str()))
    };
    let by_height = || {
        let h = height(current)?;
        next.iter().copied().find(|s| height(s) == Some(h))
    };
    // No match on this server: its first version still beats switching servers.
    let same_server_default = || {
        next.first().copied().filter(not_default).filter(|s| {
            current.origin_server_id.is_some() && s.origin_server_id == current.origin_server_id
        })
    };
    by_name
        .or_else(by_tag)
        .or_else(by_height)
        .or_else(same_server_default)
}

#[cfg(test)]
fn matching_source_id<'a>(
    current: &MediaSourceItem,
    next: &'a [MediaSourceItem],
) -> Option<&'a str> {
    matching_source(current, next).map(|s| s.id.as_str())
}

/// Index of the segment the playhead is in, if a skip is still worth offering there.
pub fn active_skip_segment(segments: &[MediaSegment], position_secs: f64) -> Option<usize> {
    segments.iter().position(|s| {
        position_secs >= s.start_secs && position_secs < s.end_secs - SKIP_PROMPT_TAIL_SECS
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CastMember {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub member_type: Option<String>,
    pub primary_image_tag: Option<String>,
    pub image_url: Option<String>,
    #[serde(default)]
    pub fallback_image_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeasonItem {
    #[serde(default)]
    pub origin_user_id: Option<String>,
    pub id: String,
    pub name: String,
    pub series_id: String,
    pub series_name: Option<String>,
    pub season_number: i32,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub is_played: Option<bool>,
    pub episode_count: Option<i32>,
    pub primary_image_tag: Option<String>,
    #[serde(default)]
    pub origin_server_id: Option<String>,
    /// Every server's copy of this season when a show is merged across servers (empty when the
    /// season is on one server only).
    #[serde(default)]
    pub merged_origins: Vec<FederatedItemRef>,
}

impl SeasonItem {
    /// UI identity only. Jellyfin requests always use the original item IDs.
    pub fn key_for(server: Option<&str>, id: &str) -> String {
        match server {
            Some(s) => format!("{s}::{id}"),
            None => id.to_owned(),
        }
    }

    pub fn key(&self) -> String {
        Self::key_for(self.origin_server_id.as_deref(), &self.id)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.key() == key
            || self
                .merged_origins
                .iter()
                .any(|o| Self::key_for(Some(&o.server_id), &o.item_id) == key)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    #[serde(default)]
    pub origin_user_id: Option<String>,
    pub id: String,
    pub title: String,
    pub series_title: Option<String>,
    pub series_id: Option<String>,
    pub season_id: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub album_artist: Option<String>,
    pub year: i32,
    pub rating: String,
    pub resolution: String, // "4K HDR", "1080p", "720p"
    pub audio_codec: String,
    pub duration_minutes: i64,
    pub playback_position_seconds: Option<i64>,
    pub total_duration_seconds: Option<i64>,
    pub overview: String,
    pub tagline: Option<String>,
    pub original_title: Option<String>,
    pub genres: Vec<String>,
    pub backdrop_url: String,
    pub poster_url: String,
    pub thumb_url: Option<String>,
    pub logo_url: Option<String>,
    pub parent_thumb_item_id: Option<String>,
    pub parent_thumb_image_tag: Option<String>,
    pub is_played: Option<bool>,
    pub is_favorite: Option<bool>,
    pub direct_play_supported: bool,
    pub media_type: Option<String>,
    pub stream_url: Option<String>,
    pub media_sources: Option<Vec<MediaSourceItem>>,
    pub media_streams: Option<Vec<MediaStreamTrack>>,
    pub people: Option<Vec<CastMember>>,
    pub community_rating: Option<f32>,
    pub official_rating: Option<String>,
    pub production_locations: Option<Vec<String>>,
    pub date_created: Option<String>,
    #[serde(default)]
    pub premiere_date: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub artists: Option<Vec<String>>,
    #[serde(default)]
    pub child_count: Option<i32>,
    /// The server this item came from (Unified Library); `None` means the signed-in server.
    #[serde(default)]
    pub origin_server_id: Option<String>,
    #[serde(default)]
    pub origin_server_name: Option<String>,
    /// Imdb / Tmdb / Tvdb ids, used to recognise the same title on different servers.
    #[serde(default)]
    pub provider_ids: Option<std::collections::BTreeMap<String, String>>,
    /// Every server's copy when the same title is on several servers (empty for a title on one
    /// server). The first entry is the copy whose metadata is shown.
    #[serde(default)]
    pub merged_origins: Vec<FederatedItemRef>,
    /// When the signed-in user last played it (`UserData.LastPlayedDate`), used to order
    /// Continue Watching across servers.
    #[serde(default)]
    pub last_played_date: Option<String>,
}

impl MediaItem {
    /// A provider id (`"Tmdb"`, `"Imdb"`, `"Tvdb"`), matched case-insensitively.
    pub fn provider_id(&self, key: &str) -> Option<&str> {
        self.provider_ids
            .as_ref()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    }

    /// Stable identity for UI elements. The transport still uses Jellyfin's raw IDs.
    pub fn ui_key(&self) -> String {
        format!(
            "{:?}:{:?}:{}",
            self.origin_server_id, self.origin_user_id, self.id
        )
    }

    /// A person's page (an actor's or a director's), opened from a title's credits.
    pub fn is_person(&self) -> bool {
        self.media_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("Person"))
    }

    pub fn has_origin(&self, server: Option<&str>, id: &str) -> bool {
        (self.id == id && self.origin_server_id.as_deref() == server)
            || self
                .merged_origins
                .iter()
                .any(|o| o.item_id == id && Some(o.server_id.as_str()) == server)
    }

    pub fn same_card(&self, other: &Self) -> bool {
        self.has_origin(other.origin_server_id.as_deref(), &other.id)
            || other.has_origin(self.origin_server_id.as_deref(), &self.id)
    }

    pub fn copy_state(&self) -> CopyState {
        CopyState {
            progress: self.playback_position_seconds,
            played: self.is_played,
            favorite: self.is_favorite,
        }
    }

    pub fn state_for(&self, server: Option<&str>, id: &str) -> CopyState {
        self.merged_origins
            .iter()
            .find(|o| o.item_id == id && Some(o.server_id.as_str()) == server)
            .map_or_else(|| self.copy_state(), |o| o.state)
    }

    pub fn set_copy_state(&mut self, state: CopyState) {
        self.playback_position_seconds = state.progress;
        self.is_played = state.played;
        self.is_favorite = state.favorite;
    }

    pub fn update_copy(&mut self, server: &str, id: &str, update: impl Fn(&mut CopyState)) {
        if self.merged_origins.is_empty() {
            if self.has_origin(Some(server), id) {
                let mut state = self.copy_state();
                update(&mut state);
                self.set_copy_state(state);
            }
        } else if let Some(copy) = self
            .merged_origins
            .iter_mut()
            .find(|o| o.server_id == server && o.item_id == id)
        {
            update(&mut copy.state);
            self.aggregate_copy_state();
        }
    }

    pub fn aggregate_copy_state(&mut self) {
        let copies = &self.merged_origins;
        self.is_played = copies.iter().filter_map(|o| o.state.played).max();
        self.is_favorite = copies.iter().filter_map(|o| o.state.favorite).max();
        self.playback_position_seconds = copies.iter().filter_map(|o| o.state.progress).max();
    }

    #[cfg(test)]
    pub fn has_id(&self, id: &str) -> bool {
        self.id == id || self.merged_origins.iter().any(|o| o.item_id == id)
    }

    /// How many distinct servers hold this title (1 unless merged across multiple servers).
    pub fn server_count(&self) -> usize {
        if self.merged_origins.is_empty() {
            return 1;
        }
        let mut servers: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for o in &self.merged_origins {
            servers.insert(o.server_id.as_str());
        }
        servers.len().max(1)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicArtist {
    pub id: String,
    pub name: String,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub primary_image_tag: Option<String>,
    pub backdrop_image_tags: Option<Vec<String>>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub albums_count: Option<u32>,
    #[serde(default)]
    pub origin_server_id: Option<String>,
    #[serde(default)]
    pub origin_server_name: Option<String>,
    /// Every server's id for this artist when the same name is on several servers.
    #[serde(default)]
    pub merged_origins: Vec<FederatedItemRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMediaPreferences {
    pub preferred_audio_language: String,
    pub default_subtitle_mode: String, // "off", "forced", "always"
    pub preferred_subtitle_language: String,
    /// Jump past intros on their own instead of offering a Skip Intro button.
    #[serde(default)]
    pub auto_skip_intros: bool,
    /// Per-show answers to "Skip intros automatically?", keyed by series id. They override
    /// `auto_skip_intros` for that show.
    #[serde(default)]
    pub series_intro_choices: std::collections::BTreeMap<String, SeriesIntroChoice>,
    /// Start the next episode when one ends (with an "Up next" countdown during the credits).
    #[serde(default = "default_true")]
    pub auto_play_next: bool,
    /// Take the window's title bar away while the player's controls are hidden (Windows), for
    /// watching or streaming in a window without the minimize/maximize/close buttons showing.
    #[serde(default)]
    pub hide_title_bar_during_playback: bool,
    /// Keep the picture-in-picture window above other windows.
    #[serde(default = "default_true")]
    pub pip_on_top: bool,
}

/// Where the picture-in-picture window was last left, to open it there again. The bounds are the
/// window's as GPUI gives them (`Window::window_bounds`, logical pixels; on macOS relative to the
/// display), on the display `display` names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipPlacement {
    /// The display's lasting id, when the desktop gives one.
    #[serde(default)]
    pub display: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Where the content started in screen pixels, on desktops that place windows by them more
    /// surely than by `x` and `y` (Windows, with screens scaled differently).
    #[serde(default)]
    pub screen_px: Option<(i32, i32)>,
}

impl PipPlacement {
    /// Whether it could describe a real window: finite numbers, and a size between a pixel and
    /// 16384 each way.
    pub fn is_usable(&self) -> bool {
        [self.x, self.y]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 1.0e6)
            && [self.width, self.height]
                .iter()
                .all(|v| v.is_finite() && (1.0..=16384.0).contains(v))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesIntroChoice {
    /// Kept for listing the choice in Settings without a server round trip.
    pub series_name: String,
    pub auto_skip: bool,
}

impl UserMediaPreferences {
    /// Whether intros of an item in `series_id` (if any) skip on their own.
    pub fn auto_skip_intros_for(&self, series_id: Option<&str>) -> bool {
        series_id
            .and_then(|id| self.series_intro_choices.get(id))
            .map_or(self.auto_skip_intros, |c| c.auto_skip)
    }

    /// Whether a manual intro skip in this show should ask about skipping automatically: only when
    /// the show isn't skipping already and hasn't been answered for.
    pub fn should_offer_series_auto_skip(&self, series_id: &str) -> bool {
        !self.auto_skip_intros && !self.series_intro_choices.contains_key(series_id)
    }
}

impl Default for UserMediaPreferences {
    fn default() -> Self {
        Self {
            preferred_audio_language: "original".to_string(),
            default_subtitle_mode: "off".to_string(),
            preferred_subtitle_language: "eng".to_string(),
            auto_skip_intros: false,
            series_intro_choices: std::collections::BTreeMap::new(),
            auto_play_next: true,
            hide_title_bar_during_playback: false,
            pip_on_top: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackEngineMode {
    #[default]
    Inbuilt,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MusicMode {
    #[default]
    StartupAndMenu,
    StartupOnly,
    Off,
}

pub const MUSIC_VOLUME_DEFAULT_PCT: u8 = 75;

impl MusicMode {
    pub const fn setting_value(self) -> &'static str {
        match self {
            Self::StartupAndMenu => "startup_and_menu",
            Self::StartupOnly => "startup_only",
            Self::Off => "off",
        }
    }

    pub fn from_setting_value(value: &str) -> Option<Self> {
        match value {
            "startup_and_menu" => Some(Self::StartupAndMenu),
            "startup_only" => Some(Self::StartupOnly),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

fn default_external_player_id() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwdecPlatform {
    Windows,
    MacOs,
    Linux,
}

impl HwdecPlatform {
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::Linux
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HwdecOption {
    pub id: &'static str,
    pub label: &'static str,
}

/// Detected host hardware video decoder capabilities used to populate
/// valid `--hwdec` options and pick a safe default per system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HwdecCapabilities {
    pub has_nvdec: bool,
    pub has_d3d11va: bool,
    pub has_videotoolbox: bool,
    pub has_vaapi: bool,
    pub has_vulkan: bool,
}

impl HwdecCapabilities {
    /// Probes and caches the current host system's hardware decoding support.
    pub fn detect() -> &'static Self {
        static CAPS: std::sync::OnceLock<HwdecCapabilities> = std::sync::OnceLock::new();
        CAPS.get_or_init(probe_system_hwdec_capabilities)
    }

    pub fn available_options(&self) -> Vec<HwdecOption> {
        self.available_options_for(HwdecPlatform::current())
    }

    pub fn available_options_for(&self, platform: HwdecPlatform) -> Vec<HwdecOption> {
        let mut opts = Vec::with_capacity(4);
        match platform {
            HwdecPlatform::MacOs => {
                if self.has_videotoolbox {
                    opts.push(HwdecOption {
                        id: "videotoolbox",
                        label: "VideoToolbox (macOS)",
                    });
                }
            }
            HwdecPlatform::Windows => {
                if self.has_nvdec {
                    opts.push(HwdecOption {
                        id: "nvdec",
                        label: "NVDEC (NVIDIA CUDA)",
                    });
                }
                if self.has_d3d11va {
                    opts.push(HwdecOption {
                        id: "d3d11va",
                        label: "D3D11VA (DirectX 11)",
                    });
                }
                if self.has_vulkan {
                    opts.push(HwdecOption {
                        id: "vulkan",
                        label: "Vulkan",
                    });
                }
            }
            HwdecPlatform::Linux => {
                if self.has_nvdec {
                    opts.push(HwdecOption {
                        id: "nvdec",
                        label: "NVDEC (NVIDIA CUDA)",
                    });
                }
                if self.has_vaapi {
                    opts.push(HwdecOption {
                        id: "vaapi",
                        label: "VAAPI",
                    });
                }
                if self.has_vulkan {
                    opts.push(HwdecOption {
                        id: "vulkan",
                        label: "Vulkan",
                    });
                }
            }
        }
        opts.push(HwdecOption {
            id: "auto-safe",
            label: "Auto Safe",
        });
        opts
    }

    pub fn default_hwdec(&self) -> &'static str {
        self.default_hwdec_for(HwdecPlatform::current())
    }

    pub fn default_hwdec_for(&self, platform: HwdecPlatform) -> &'static str {
        match platform {
            HwdecPlatform::MacOs => {
                if self.has_videotoolbox {
                    "videotoolbox"
                } else {
                    "auto-safe"
                }
            }
            HwdecPlatform::Windows => {
                if self.has_nvdec {
                    "nvdec"
                } else if self.has_d3d11va {
                    "d3d11va"
                } else {
                    "auto-safe"
                }
            }
            HwdecPlatform::Linux => {
                if self.has_nvdec {
                    "nvdec"
                } else if self.has_vaapi {
                    "vaapi"
                } else {
                    "auto-safe"
                }
            }
        }
    }

    /// Returns `configured` if it is supported on the current platform, otherwise falls back
    /// to the appropriate platform default (e.g., migrating saved `"nvdec"` off non-NVIDIA hosts).
    pub fn resolve_hwdec(&self, configured: &str) -> &'static str {
        self.resolve_hwdec_for(HwdecPlatform::current(), configured)
    }

    pub fn resolve_hwdec_for(&self, platform: HwdecPlatform, configured: &str) -> &'static str {
        let trimmed = configured.trim();
        if let Some(opt) = self
            .available_options_for(platform)
            .into_iter()
            .find(|opt| opt.id.eq_ignore_ascii_case(trimmed))
        {
            return opt.id;
        }
        self.default_hwdec_for(platform)
    }
}

#[cfg(target_os = "windows")]
fn probe_system_hwdec_capabilities() -> HwdecCapabilities {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIFactory1,
    };

    const NVIDIA_VENDOR_ID: u32 = 0x10DE;
    const MICROSOFT_VENDOR_ID: u32 = 0x1414;

    let mut has_nvidia_adapter = false;
    let mut has_hardware_adapter = false;

    if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        let mut index = 0u32;
        loop {
            match unsafe { factory.EnumAdapters1(index) } {
                Ok(adapter) => {
                    if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                        let is_software = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0
                            || desc.VendorId == MICROSOFT_VENDOR_ID;
                        if !is_software {
                            has_hardware_adapter = true;
                            if desc.VendorId == NVIDIA_VENDOR_ID {
                                has_nvidia_adapter = true;
                            }
                        }
                    }
                    index += 1;
                }
                Err(err) if err.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(_) => break,
            }
        }
    }

    let system_root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    let system32 = system_root.join("System32");
    let has_nvcuda = system32.join("nvcuda.dll").is_file();
    let has_vulkan = system32.join("vulkan-1.dll").is_file();

    HwdecCapabilities {
        has_nvdec: has_nvidia_adapter && has_nvcuda,
        has_d3d11va: has_hardware_adapter,
        has_videotoolbox: false,
        has_vaapi: false,
        has_vulkan,
    }
}

#[cfg(target_os = "macos")]
fn probe_system_hwdec_capabilities() -> HwdecCapabilities {
    HwdecCapabilities {
        has_nvdec: false,
        has_d3d11va: false,
        has_videotoolbox: true,
        has_vaapi: false,
        has_vulkan: false,
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn has_non_nvidia_drm_render_node() -> bool {
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("renderD") {
            continue;
        }
        let vendor_path = format!("/sys/class/drm/{}/device/vendor", name_str);
        match std::fs::read_to_string(&vendor_path) {
            Ok(vendor) if vendor.trim().eq_ignore_ascii_case("0x10de") => continue,
            _ => return true,
        }
    }
    false
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn probe_system_hwdec_capabilities() -> HwdecCapabilities {
    use std::path::Path;

    let has_nvidia_dev = Path::new("/dev/nvidiactl").exists() || Path::new("/dev/nvidia0").exists();
    let has_libcuda = [
        "/usr/lib/libcuda.so.1",
        "/usr/lib64/libcuda.so.1",
        "/usr/lib/x86_64-linux-gnu/libcuda.so.1",
        "/usr/lib/aarch64-linux-gnu/libcuda.so.1",
        "/run/opengl-driver/lib/libcuda.so.1",
    ]
    .iter()
    .any(|p| Path::new(p).exists())
        || Path::new("/proc/driver/nvidia/version").exists();
    let has_nvdec = has_nvidia_dev && has_libcuda;

    let has_vaapi = has_non_nvidia_drm_render_node();
    let has_vulkan = [
        "/usr/lib/libvulkan.so.1",
        "/usr/lib64/libvulkan.so.1",
        "/usr/lib/x86_64-linux-gnu/libvulkan.so.1",
        "/usr/lib/aarch64-linux-gnu/libvulkan.so.1",
        "/run/opengl-driver/lib/libvulkan.so.1",
    ]
    .iter()
    .any(|p| Path::new(p).exists());

    HwdecCapabilities {
        has_nvdec,
        has_d3d11va: false,
        has_videotoolbox: false,
        has_vaapi,
        has_vulkan,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MpvEngineSettings {
    pub hwdec: String,
    pub cache_size: String,
    pub audio_passthrough: bool,
    #[serde(default)]
    pub playback_mode: PlaybackEngineMode,
    #[serde(default = "default_external_player_id")]
    pub external_player_id: String,
    #[serde(default)]
    pub custom_player_path: String,
}

impl Default for MpvEngineSettings {
    fn default() -> Self {
        Self {
            hwdec: HwdecCapabilities::detect().default_hwdec().to_string(),
            cache_size: "2048".to_string(),
            audio_passthrough: false,
            playback_mode: PlaybackEngineMode::Inbuilt,
            external_player_id: default_external_player_id(),
            custom_player_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TranscodingInfo {
    pub bitrate: Option<i64>,
    pub completion_percentage: Option<f32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub audio_codec: Option<String>,
    pub video_codec: Option<String>,
    pub is_video_direct: Option<bool>,
    pub is_audio_direct: Option<bool>,
    pub transcode_reasons: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSessionInfo {
    pub id: String,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    pub client: Option<String>,
    pub device_name: Option<String>,
    pub device_id: Option<String>,
    pub application_version: Option<String>,
    pub remote_end_point: Option<String>,
    pub is_active: Option<bool>,
    #[serde(default)]
    pub last_activity_date: Option<String>,
    pub now_playing_item: Option<MediaItem>,
    pub play_state: Option<ServerPlayState>,
    pub transcoding_info: Option<TranscodingInfo>,
    pub transcode_reasons: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPlayState {
    pub position_ticks: Option<i64>,
    pub can_seek: Option<bool>,
    pub is_paused: Option<bool>,
    pub is_muted: Option<bool>,
    pub volume_level: Option<i32>,
    pub play_method: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskInfo {
    pub id: String,
    pub name: String,
    pub state: String, // "Idle", "Running", "Cancelling"
    pub current_progress_percentage: Option<f32>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub last_execution_result: Option<TaskExecutionResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskExecutionResult {
    pub start_time_utc: Option<String>,
    pub end_time_utc: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityLogEntry {
    pub id: i64,
    pub name: String,
    pub overview: Option<String>,
    pub short_overview: Option<String>,
    pub log_type: Option<String>,
    pub date: String,
    pub severity: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSystemInfo {
    pub server_name: String,
    pub version: String,
    pub id: String,
    pub operating_system: Option<String>,
    pub architecture: Option<String>,
    pub local_address: Option<String>,
    pub wan_address: Option<String>,
    pub web_socket_port_number: Option<i32>,
    pub has_pending_restart: Option<bool>,
    pub can_self_restart: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerVirtualFolder {
    pub name: String,
    pub locations: Vec<String>,
    pub collection_type: Option<String>,
    pub item_id: Option<String>,
    pub primary_image_item_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteImageItem {
    pub provider_name: Option<String>,
    pub url: String,
    /// Smaller preview the provider offers, when it offers one.
    pub thumbnail_url: Option<String>,
    pub height: Option<i32>,
    pub width: Option<i32>,
    pub community_rating: Option<f32>,
    pub vote_count: Option<i32>,
    /// "Score" (TheMovieDb: rating out of 10 plus a vote count) or
    /// "Likes" (Fanart: `community_rating` holds the like count).
    pub rating_type: Option<String>,
    pub language: Option<String>,
    pub image_type: String,
}

impl RemoteImageItem {
    pub fn pixel_count(&self) -> i64 {
        i64::from(self.width.unwrap_or(0).max(0)) * i64::from(self.height.unwrap_or(0).max(0))
    }

    fn is_likes(&self) -> bool {
        self.rating_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("Likes"))
    }

    /// How many people endorsed the image: TheMovieDb votes, or Fanart likes.
    pub fn votes(&self) -> i64 {
        if self.is_likes() {
            self.community_rating
                .map(|r| r.max(0.0).round() as i64)
                .unwrap_or(0)
        } else {
            i64::from(self.vote_count.unwrap_or(0).max(0))
        }
    }

    /// Average score out of 10, when the provider gives one (Fanart only gives likes).
    pub fn score(&self) -> Option<f32> {
        if self.is_likes() {
            None
        } else {
            self.community_rating.filter(|r| r.is_finite() && *r > 0.0)
        }
    }

    /// The vote line Jellyfin's web client shows, e.g. "7.3 • 12 votes" or "4 likes".
    pub fn rating_label(&self) -> Option<String> {
        let plural =
            |n: i64, one: &str, many: &str| format!("{} {}", n, if n == 1 { one } else { many });
        if self.is_likes() {
            return self
                .community_rating
                .map(|_| plural(self.votes(), "like", "likes"));
        }
        let votes = self.votes();
        match (self.score(), votes) {
            (Some(score), 0) => Some(format!("{:.1}", score)),
            (Some(score), n) => Some(format!("{:.1} • {}", score, plural(n, "vote", "votes"))),
            (None, 0) => None,
            (None, n) => Some(plural(n, "vote", "votes")),
        }
    }

    /// URL to draw in the picker grid; downloads still use the full-size `url`.
    pub fn preview_url(&self) -> String {
        if let Some(thumb) = self
            .thumbnail_url
            .as_deref()
            .filter(|t| !t.trim().is_empty())
        {
            return thumb.to_string();
        }
        // TheMovieDb serves every image at fixed widths; "original" can be 4K+.
        const TMDB_ORIGINAL: &str = "://image.tmdb.org/t/p/original/";
        if let Some(pos) = self.url.find(TMDB_ORIGINAL) {
            let (scheme, rest) = self.url.split_at(pos);
            return format!(
                "{}://image.tmdb.org/t/p/w500/{}",
                scheme,
                &rest[TMDB_ORIGINAL.len()..]
            );
        }
        self.url.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RemoteImageSort {
    /// Largest image first.
    #[default]
    Resolution,
    /// Most votes (or Fanart likes) first.
    Votes,
}

/// Width ÷ height of the preview frame for one image type in the picker.
///
/// Every card in a grid shares one frame so the grid stays even. The frame takes
/// the typical shape of the results (posters for a movie's Primary, stills for an
/// episode's, squares for an album's), snapped to the standard 2:3, 1:1 or 16:9
/// when it is close, so slightly-off images letterbox instead of reshaping the grid.
pub fn preview_aspect_ratio(images: &[RemoteImageItem], image_type: &str) -> f32 {
    const POSTER: f32 = 2.0 / 3.0;
    const SQUARE: f32 = 1.0;
    const WIDE: f32 = 16.0 / 9.0;

    let mut ratios: Vec<f32> = images
        .iter()
        .filter(|i| i.pixel_count() > 0)
        .map(|i| i.width.unwrap_or(0) as f32 / i.height.unwrap_or(1) as f32)
        .collect();
    if ratios.is_empty() {
        return match image_type {
            "Primary" | "Box" => POSTER,
            "Disc" => SQUARE,
            "Banner" => 1000.0 / 185.0,
            "Logo" => 2.5,
            _ => WIDE,
        };
    }
    ratios.sort_by(f32::total_cmp);
    let median = ratios[ratios.len() / 2];
    [POSTER, SQUARE, WIDE]
        .into_iter()
        .find(|standard| (median / standard - 1.0).abs() <= 0.15)
        .unwrap_or_else(|| median.clamp(0.5, 6.0))
}

/// Orders remote artwork for the image picker. Ties fall back to the other key,
/// then to the score, so the order is stable between refreshes.
pub fn sort_remote_images(images: &mut [RemoteImageItem], sort: RemoteImageSort) {
    let score = |i: &RemoteImageItem| i.score().unwrap_or(0.0);
    images.sort_by(|a, b| {
        let primary = match sort {
            RemoteImageSort::Resolution => b
                .pixel_count()
                .cmp(&a.pixel_count())
                .then_with(|| b.votes().cmp(&a.votes())),
            RemoteImageSort::Votes => b
                .votes()
                .cmp(&a.votes())
                .then_with(|| score(b).total_cmp(&score(a)))
                .then_with(|| b.pixel_count().cmp(&a.pixel_count())),
        };
        primary.then_with(|| score(b).total_cmp(&score(a)))
    });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalImageItem {
    pub image_type: String,
    pub image_index: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub size: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteImagesResponse {
    pub images: Vec<RemoteImageItem>,
    pub total_record_count: i64,
    pub providers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicGenreItem {
    pub id: String,
    pub name: String,
    pub album_count: Option<i32>,
    pub song_count: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HomeSectionKind {
    HeroSpotlight,
    ContinueWatching,
    ContinueWatchingOnly,
    RecentlyAddedMovies,
    RecentlyAddedShows,
    RecentlyAddedAll,
    NextUpEpisodes,
}

impl HomeSectionKind {
    pub fn all() -> &'static [Self] {
        &[
            Self::HeroSpotlight,
            Self::ContinueWatching,
            Self::ContinueWatchingOnly,
            Self::RecentlyAddedMovies,
            Self::RecentlyAddedShows,
            Self::RecentlyAddedAll,
            Self::NextUpEpisodes,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HeroSpotlight => tr("Hero Spotlight Banner"),
            Self::ContinueWatching => tr("Continue Watching & Next Up"),
            Self::ContinueWatchingOnly => tr("Continue Watching"),
            Self::RecentlyAddedMovies => tr("Recently Added Movies"),
            Self::RecentlyAddedShows => tr("Recently Added Shows"),
            Self::RecentlyAddedAll => tr("Recently Added (Combined)"),
            Self::NextUpEpisodes => tr("Next Up Episodes"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::HeroSpotlight => tr("Full-bleed featured showcase carousel at the top of Home"),
            Self::ContinueWatching => tr(
                "Resume in-progress movies and episodes, followed by upcoming episodes from active series",
            ),
            Self::ContinueWatchingOnly => {
                tr("Resume in-progress movies and episodes with progress bars")
            }
            Self::RecentlyAddedMovies => tr("Latest movies added to your Jellyfin library"),
            Self::RecentlyAddedShows => tr("Latest TV series added or updated in your library"),
            Self::RecentlyAddedAll => tr("Combined feed mixing recently added movies and shows"),
            Self::NextUpEpisodes => tr("Upcoming unwatched TV episodes in active series"),
        }
    }

    pub fn default_enabled(self) -> bool {
        matches!(
            self,
            Self::HeroSpotlight
                | Self::ContinueWatching
                | Self::RecentlyAddedMovies
                | Self::RecentlyAddedShows
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeSectionConfig {
    pub kind: HomeSectionKind,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UiScaleMode {
    #[default]
    Auto,
    Compact,
    Standard,
    Large,
    ExtraLarge,
}

impl UiScaleMode {
    pub fn all() -> &'static [Self] {
        &[
            Self::Auto,
            Self::Compact,
            Self::Standard,
            Self::Large,
            Self::ExtraLarge,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => tr("Auto (Display)"),
            Self::Compact => "85%",
            Self::Standard => "100%",
            Self::Large => "120%",
            Self::ExtraLarge => "140%",
        }
    }

    pub fn factor(self, viewport_width: f32) -> f32 {
        match self {
            Self::Auto => {
                if viewport_width >= 3200.0 {
                    1.32
                } else if viewport_width >= 2400.0 {
                    1.16
                } else if viewport_width >= 1800.0 {
                    1.05
                } else {
                    1.0
                }
            }
            Self::Compact => 0.85,
            Self::Standard => 1.0,
            Self::Large => 1.20,
            Self::ExtraLarge => 1.40,
        }
    }
}

pub const HERO_HEIGHT_PCT_MIN: u8 = 45;
pub const HERO_HEIGHT_PCT_MAX: u8 = 100;
pub const HERO_HEIGHT_PCT_DEFAULT: u8 = 100;

fn default_hero_height_pct() -> u8 {
    HERO_HEIGHT_PCT_DEFAULT
}

/// How big Home's row cards are, as a percentage of their usual size.
pub const HOME_CARD_PCT_MIN: u8 = 50;
pub const HOME_CARD_PCT_MAX: u8 = 130;
pub const HOME_CARD_PCT_DEFAULT: u8 = 100;

fn default_home_card_pct() -> u8 {
    HOME_CARD_PCT_DEFAULT
}

pub fn normalize_home_card_pct(pct: u8) -> u8 {
    if pct == 0 {
        HOME_CARD_PCT_DEFAULT
    } else {
        pct.clamp(HOME_CARD_PCT_MIN, HOME_CARD_PCT_MAX)
    }
}

fn normalize_hero_height_pct(pct: u8) -> u8 {
    if pct == 0 {
        HERO_HEIGHT_PCT_DEFAULT
    } else {
        pct.clamp(HERO_HEIGHT_PCT_MIN, HERO_HEIGHT_PCT_MAX)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FontScaleMode {
    #[default]
    Default,
    Medium,
    Large,
    ExtraLarge,
}

impl FontScaleMode {
    pub fn all() -> [Self; 4] {
        [Self::Default, Self::Medium, Self::Large, Self::ExtraLarge]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => tr("Default (100%)"),
            Self::Medium => tr("Medium (112%)"),
            Self::Large => tr("Large (125%)"),
            Self::ExtraLarge => tr("Extra Large (140%)"),
        }
    }

    pub fn factor(self) -> f32 {
        match self {
            Self::Default => 1.00,
            Self::Medium => 1.12,
            Self::Large => 1.25,
            Self::ExtraLarge => 1.40,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserHomePreferences {
    pub sections: Vec<HomeSectionConfig>,
    #[serde(default)]
    pub ui_scale: UiScaleMode,
    #[serde(default)]
    pub font_scale: FontScaleMode,
    #[serde(default = "default_hero_height_pct")]
    pub home_hero_height_pct: u8,
    #[serde(default = "default_hero_height_pct")]
    pub details_hero_height_pct: u8,
    #[serde(default)]
    pub hidden_nav_views: Vec<String>,
    #[serde(default)]
    pub nav_view_order: Vec<String>,
    /// Next Up above the shows on the Shows tab. The Home section has its own switch.
    #[serde(default = "default_true")]
    pub shows_next_up: bool,
    /// Size of the cards in Home's rows, in percent; smaller fits more on screen.
    #[serde(default = "default_home_card_pct")]
    pub home_card_size_pct: u8,
    /// Resting the pointer on a Home card shows its synopsis and languages.
    #[serde(default)]
    pub home_hover_info: bool,
}

impl Default for UserHomePreferences {
    fn default() -> Self {
        Self {
            sections: HomeSectionKind::all()
                .iter()
                .copied()
                .map(|kind| HomeSectionConfig {
                    kind,
                    enabled: kind.default_enabled(),
                })
                .collect(),
            ui_scale: UiScaleMode::Auto,
            font_scale: FontScaleMode::Default,
            home_hero_height_pct: HERO_HEIGHT_PCT_DEFAULT,
            details_hero_height_pct: HERO_HEIGHT_PCT_DEFAULT,
            hidden_nav_views: Vec::new(),
            nav_view_order: Vec::new(),
            shows_next_up: true,
            home_card_size_pct: HOME_CARD_PCT_DEFAULT,
            home_hover_info: false,
        }
    }
}

impl UserHomePreferences {
    pub fn normalized(&self) -> Self {
        let mut sections = Vec::new();
        for existing in &self.sections {
            if !sections
                .iter()
                .any(|s: &HomeSectionConfig| s.kind == existing.kind)
            {
                sections.push(existing.clone());
            }
        }
        for &kind in HomeSectionKind::all() {
            if !sections.iter().any(|s| s.kind == kind) {
                sections.push(HomeSectionConfig {
                    kind,
                    enabled: kind.default_enabled(),
                });
            }
        }
        let mut hidden_nav_views = Vec::new();
        let mut seen_hidden = std::collections::HashSet::new();
        for id in &self.hidden_nav_views {
            let trimmed = id.trim();
            if !trimmed.is_empty() && seen_hidden.insert(trimmed.to_string()) {
                hidden_nav_views.push(trimmed.to_string());
            }
        }
        let mut nav_view_order = Vec::new();
        let mut seen_order = std::collections::HashSet::new();
        for id in &self.nav_view_order {
            let trimmed = id.trim();
            if !trimmed.is_empty() && seen_order.insert(trimmed.to_string()) {
                nav_view_order.push(trimmed.to_string());
            }
        }
        Self {
            sections,
            ui_scale: self.ui_scale,
            font_scale: self.font_scale,
            home_hero_height_pct: normalize_hero_height_pct(self.home_hero_height_pct),
            details_hero_height_pct: normalize_hero_height_pct(self.details_hero_height_pct),
            hidden_nav_views,
            nav_view_order,
            shows_next_up: self.shows_next_up,
            home_card_size_pct: normalize_home_card_pct(self.home_card_size_pct),
            home_hover_info: self.home_hover_info,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleSizePreset {
    Small,
    #[default]
    Medium,
    Large,
    XLarge,
}

impl SubtitleSizePreset {
    pub fn all() -> [Self; 4] {
        [Self::Small, Self::Medium, Self::Large, Self::XLarge]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => tr("Small"),
            Self::Medium => tr("Default"),
            Self::Large => tr("Large"),
            Self::XLarge => "XL",
        }
    }

    pub fn scale(self) -> f64 {
        match self {
            Self::Small => 0.78,
            Self::Medium => 1.0,
            Self::Large => 1.28,
            Self::XLarge => 1.56,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleBgStyle {
    #[default]
    Outline,
    Shadow,
    SoftBox,
    DarkBox,
}

impl SubtitleBgStyle {
    pub fn all() -> [Self; 4] {
        [Self::Outline, Self::Shadow, Self::SoftBox, Self::DarkBox]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Outline => tr("Outline"),
            Self::Shadow => tr("Shadow"),
            Self::SoftBox => tr("Soft Box"),
            Self::DarkBox => tr("Dark Box"),
        }
    }

    /// Returns `(sub_border_style, sub_back_color, sub_border_size, sub_shadow_offset)` for libmpv.
    pub fn mpv_params(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Outline => ("outline-and-shadow", "#00000000", "2.6", "0.0"),
            Self::Shadow => ("outline-and-shadow", "#88000000", "2.2", "2.0"),
            Self::SoftBox => ("background-box", "#9608080B", "0.0", "0.0"),
            Self::DarkBox => ("background-box", "#E0060608", "0.0", "0.0"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleColorPreset {
    #[default]
    White,
    Cream,
    Yellow,
    Cyan,
    Green,
}

impl SubtitleColorPreset {
    pub fn all() -> [Self; 5] {
        [
            Self::White,
            Self::Cream,
            Self::Yellow,
            Self::Cyan,
            Self::Green,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::White => tr("White"),
            Self::Cream => tr("Warm"),
            Self::Yellow => tr("Yellow"),
            Self::Cyan => tr("Cyan"),
            Self::Green => tr("Mint"),
        }
    }

    pub fn mpv_hex(self) -> &'static str {
        match self {
            Self::White => "#FFFFFFFF",
            Self::Cream => "#FFF4E3B2",
            Self::Yellow => "#FFFFE04D",
            Self::Cyan => "#FF7BE8FF",
            Self::Green => "#FF86EFAC",
        }
    }

    pub fn preview_rgb(self) -> u32 {
        match self {
            Self::White => 0xFFFFFF,
            Self::Cream => 0xF4E3B2,
            Self::Yellow => 0xFFE04D,
            Self::Cyan => 0x7BE8FF,
            Self::Green => 0x86EFAC,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleStyleSettings {
    #[serde(default)]
    pub size: SubtitleSizePreset,
    #[serde(default)]
    pub background: SubtitleBgStyle,
    #[serde(default)]
    pub color: SubtitleColorPreset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColorSchemeMode {
    System,
    Light,
    #[default]
    Dark,
}

impl ColorSchemeMode {
    pub fn all() -> [Self; 3] {
        [Self::System, Self::Light, Self::Dark]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => tr("System"),
            Self::Light => tr("Light"),
            Self::Dark => tr("Dark"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InterfaceFontMode {
    #[default]
    Outfit,
    SystemSans,
    JetBrainsMono,
}

impl InterfaceFontMode {
    pub fn all() -> [Self; 3] {
        [Self::Outfit, Self::SystemSans, Self::JetBrainsMono]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Outfit => tr("Outfit (Default)"),
            Self::SystemSans => tr("System Sans"),
            Self::JetBrainsMono => "JetBrains Mono",
        }
    }

    pub fn font_family(self) -> &'static str {
        match self {
            Self::Outfit => "Outfit",
            Self::SystemSans => {
                #[cfg(target_os = "macos")]
                {
                    ".AppleSystemUIFont"
                }
                #[cfg(target_os = "windows")]
                {
                    "Segoe UI"
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                {
                    "sans-serif"
                }
            }
            Self::JetBrainsMono => "JetBrains Mono",
        }
    }
}

fn default_tint_strength() -> u8 {
    18
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomThemeSpec {
    pub id: String,
    pub name: String,
    pub accent_rgb: u32,
    pub tint_rgb: u32,
    #[serde(default = "default_tint_strength")]
    pub tint_strength: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePresetDef {
    pub id: &'static str,
    pub name: &'static str,
    pub is_monochrome_default: bool,
    pub dark_canvas_rgb: u32,
    pub dark_surface_rgb: u32,
    pub dark_recessed_rgb: u32,
    pub dark_accent_rgb: u32,
    pub light_canvas_rgb: u32,
    pub light_surface_rgb: u32,
    pub light_recessed_rgb: u32,
    pub light_accent_rgb: u32,
    pub swatch_light_rgb: u32,
    pub swatch_dark_rgb: u32,
}

pub fn built_in_theme_presets() -> &'static [ThemePresetDef] {
    &[
        ThemePresetDef {
            id: "crustyfin",
            name: "Jadua Media",
            is_monochrome_default: false,
            dark_canvas_rgb: 0x0B0D12,
            dark_surface_rgb: 0x141720,
            dark_recessed_rgb: 0x101219,
            dark_accent_rgb: 0x3D36B2,
            light_canvas_rgb: 0xF3F5FA,
            light_surface_rgb: 0xFFFFFF,
            light_recessed_rgb: 0xE8ECF6,
            light_accent_rgb: 0x3D36B2,
            swatch_light_rgb: 0xD8D6F0,
            swatch_dark_rgb: 0x3D36B2,
        },
        ThemePresetDef {
            id: "t3-code",
            name: "Slate",
            is_monochrome_default: true,
            dark_canvas_rgb: 0x0D0D0F,
            dark_surface_rgb: 0x17171A,
            dark_recessed_rgb: 0x121215,
            dark_accent_rgb: 0xFFFFFF,
            light_canvas_rgb: 0xF4F4F6,
            light_surface_rgb: 0xFFFFFF,
            light_recessed_rgb: 0xECECEF,
            light_accent_rgb: 0x111115,
            swatch_light_rgb: 0xF4F4F6,
            swatch_dark_rgb: 0x17171A,
        },
        ThemePresetDef {
            id: "ocean",
            name: "Ocean",
            is_monochrome_default: false,
            dark_canvas_rgb: 0x091118,
            dark_surface_rgb: 0x111D28,
            dark_recessed_rgb: 0x0D1720,
            dark_accent_rgb: 0x38BDF8,
            light_canvas_rgb: 0xF0F7FB,
            light_surface_rgb: 0xFFFFFF,
            light_recessed_rgb: 0xE2F0F8,
            light_accent_rgb: 0x0284C7,
            swatch_light_rgb: 0xBAE6FD,
            swatch_dark_rgb: 0x0369A1,
        },
        ThemePresetDef {
            id: "grove",
            name: "Grove",
            is_monochrome_default: false,
            dark_canvas_rgb: 0x09120E,
            dark_surface_rgb: 0x111D17,
            dark_recessed_rgb: 0x0D1712,
            dark_accent_rgb: 0x34D399,
            light_canvas_rgb: 0xF1F9F5,
            light_surface_rgb: 0xFFFFFF,
            light_recessed_rgb: 0xE3F3EB,
            light_accent_rgb: 0x059669,
            swatch_light_rgb: 0xBBF7D0,
            swatch_dark_rgb: 0x047857,
        },
        ThemePresetDef {
            id: "ember",
            name: "Ember",
            is_monochrome_default: false,
            dark_canvas_rgb: 0x130E0B,
            dark_surface_rgb: 0x1E1612,
            dark_recessed_rgb: 0x18110E,
            dark_accent_rgb: 0xFB923C,
            light_canvas_rgb: 0xFAF4EF,
            light_surface_rgb: 0xFFFFFF,
            light_recessed_rgb: 0xF3E8DF,
            light_accent_rgb: 0xD97706,
            swatch_light_rgb: 0xFED7AA,
            swatch_dark_rgb: 0xB45309,
        },
        ThemePresetDef {
            id: "iris",
            name: "Obsidian",
            is_monochrome_default: false,
            dark_canvas_rgb: 0x0F0D18,
            dark_surface_rgb: 0x181526,
            dark_recessed_rgb: 0x131020,
            dark_accent_rgb: 0xA78BFA,
            light_canvas_rgb: 0xF5F3FC,
            light_surface_rgb: 0xFFFFFF,
            light_recessed_rgb: 0xEBE7F9,
            light_accent_rgb: 0x7C3AED,
            swatch_light_rgb: 0xDDD6FE,
            swatch_dark_rgb: 0x6D28D9,
        },
    ]
}

pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

pub fn format_hex_rgb(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0x00FF_FFFF)
}

fn default_theme_id() -> String {
    "crustyfin".to_string()
}

fn default_contrast_pct() -> u8 {
    100
}

fn default_glass_opacity_pct() -> u8 {
    85
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemePreferences {
    #[serde(default)]
    pub color_scheme: ColorSchemeMode,
    #[serde(default = "default_theme_id")]
    pub theme_id: String,
    #[serde(default = "default_contrast_pct")]
    pub contrast_pct: u8,
    #[serde(default = "default_glass_opacity_pct")]
    pub glass_opacity_pct: u8,
    #[serde(default = "default_true")]
    pub inherit_details_backdrop: bool,
    #[serde(default)]
    pub interface_font: InterfaceFontMode,
    #[serde(default)]
    pub custom_themes: Vec<CustomThemeSpec>,
}

impl Default for ThemePreferences {
    fn default() -> Self {
        Self {
            color_scheme: ColorSchemeMode::Dark,
            theme_id: default_theme_id(),
            contrast_pct: default_contrast_pct(),
            glass_opacity_pct: default_glass_opacity_pct(),
            inherit_details_backdrop: true,
            interface_font: InterfaceFontMode::Outfit,
            custom_themes: Vec::new(),
        }
    }
}

impl ThemePreferences {
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.contrast_pct = out.contrast_pct.clamp(50, 125);
        out.glass_opacity_pct = out.glass_opacity_pct.clamp(35, 100);

        let mut deduped = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for mut ct in out.custom_themes {
            let trimmed_id = ct.id.trim().to_string();
            let trimmed_name = ct.name.trim().to_string();
            if trimmed_id.is_empty() || trimmed_name.is_empty() {
                continue;
            }
            if built_in_theme_presets().iter().any(|p| p.id == trimmed_id) {
                continue;
            }
            if seen.insert(trimmed_id.clone()) {
                ct.id = trimmed_id;
                ct.name = trimmed_name;
                ct.accent_rgb &= 0x00FF_FFFF;
                ct.tint_rgb &= 0x00FF_FFFF;
                ct.tint_strength = ct.tint_strength.clamp(0, 60);
                deduped.push(ct);
            }
        }
        out.custom_themes = deduped;

        let valid_builtin = built_in_theme_presets()
            .iter()
            .any(|p| p.id == out.theme_id);
        let valid_custom = out.custom_themes.iter().any(|c| c.id == out.theme_id);
        if !valid_builtin && !valid_custom {
            out.theme_id = default_theme_id();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Next Up's episode `id` of show `series`, from server `server` and user `user`.
    fn next_up_episode(server: &str, user: &str, series: &str, id: &str) -> MediaItem {
        let mut ep = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({ "Id": id, "Name": id, "Type": "Episode", "SeriesId": series }),
            "http://jf",
        );
        ep.origin_server_id = Some(server.into());
        ep.origin_user_id = Some(user.into());
        ep
    }

    fn hidden(server: &str, user: &str, series: &str, episode: &str) -> HiddenNextUp {
        HiddenNextUp {
            server_id: server.into(),
            user_id: user.into(),
            series_id: series.into(),
            episode_id: episode.into(),
        }
    }

    #[test]
    fn a_hidden_show_stays_off_next_up_only_for_its_own_account_and_episode() {
        let rows = [
            next_up_episode("home", "me", "bob", "bob-e5"),
            next_up_episode("home", "kid", "bob", "bob-e5"),
            next_up_episode("away", "me", "bob", "bob-e5"),
            next_up_episode("home", "me", "wire", "wire-e2"),
        ];
        let off = [hidden("home", "me", "bob", "bob-e5")];
        let shown: Vec<_> = visible_next_up(&rows, &off)
            .into_iter()
            .map(|ep| {
                (
                    ep.origin_server_id.unwrap(),
                    ep.origin_user_id.unwrap(),
                    ep.id,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("home".into(), "kid".into(), "bob-e5".to_string()),
                ("away".into(), "me".into(), "bob-e5".to_string()),
                ("home".into(), "me".into(), "wire-e2".to_string()),
            ]
        );
    }

    #[test]
    fn watching_on_brings_a_hidden_show_back_but_a_short_list_does_not() {
        let mut off = vec![
            hidden("home", "me", "bob", "bob-e5"),
            hidden("home", "me", "wire", "wire-e2"),
            hidden("home", "me", "lost", "lost-e1"),
            hidden("away", "me", "bob", "bob-e5"),
        ];
        // Bob moved on to E6 on this server; The Wire still waits at E2; Lost wasn't listed.
        let fresh = [
            next_up_episode("home", "me", "bob", "bob-e6"),
            next_up_episode("home", "me", "wire", "wire-e2"),
        ];
        assert!(release_watched_on(&mut off, "home", "me", &fresh));
        assert_eq!(
            off,
            [
                hidden("home", "me", "wire", "wire-e2"),
                hidden("home", "me", "lost", "lost-e1"),
                hidden("away", "me", "bob", "bob-e5"),
            ]
        );
        assert!(!release_watched_on(&mut off, "home", "me", &fresh));
        // Another account's list never releases this one's shows.
        assert!(!release_watched_on(
            &mut off,
            "home",
            "kid",
            &[next_up_episode("home", "kid", "wire", "wire-e9")]
        ));
    }

    /// A 782-frame, 10 × 10 trickplay set, as a 12.4 server reports it.
    fn wildwood_trickplay() -> TrickplayInfo {
        TrickplayInfo {
            width: 320,
            height: 134,
            tile_width: 10,
            tile_height: 10,
            thumbnail_count: 782,
            interval_ms: 10_000,
        }
    }

    #[test]
    fn trickplay_cells_follow_the_interval_across_rows_and_sheets() {
        let info = wildwood_trickplay();
        let cell = |secs| info.cell_at(secs).map(|c| (c.sheet, c.col, c.row));
        assert_eq!(cell(0.0), Some((0, 0, 0)));
        assert_eq!(cell(9.99), Some((0, 0, 0)));
        assert_eq!(cell(10.0), Some((0, 1, 0)));
        assert_eq!(cell(105.0), Some((0, 0, 1)));
        assert_eq!(cell(999.0), Some((0, 9, 9)));
        assert_eq!(cell(1000.0), Some((1, 0, 0)));
        // Frame 781 is the last: sheet 7 holds frames 700..=781, so it sits at column 1, row 8.
        assert_eq!(cell(7815.0), Some((7, 1, 8)));
        assert_eq!(cell(7829.0), Some((7, 1, 8)), "the runtime rounds up");
        assert_eq!(cell(7830.0), None, "beyond the generated frames");
        assert_eq!(cell(1.0e9), None);
        // A 2-hour film whose server stopped after 8 frames (seen on a 12.4 server).
        let partial = TrickplayInfo {
            thumbnail_count: 8,
            ..info
        };
        assert_eq!(partial.cell_at(75.0).map(|c| c.col), Some(7));
        assert_eq!(partial.cell_at(4581.0), None);
        assert_eq!(cell(-5.0), Some((0, 0, 0)));
        assert_eq!(cell(f64::NAN), None);
        let narrow = TrickplayInfo {
            tile_width: 4,
            tile_height: 2,
            ..info
        };
        assert_eq!(
            narrow.cell_at(130.0).map(|c| (c.sheet, c.col, c.row)),
            Some((1, 1, 1))
        );
    }

    #[test]
    fn trickplay_parses_the_played_version_at_the_nearest_usable_width() {
        let entry = |w: u32, h: u32| {
            serde_json::json!({ "Width": w, "Height": h, "TileWidth": 10, "TileHeight": 10,
                "ThumbnailCount": 782, "Interval": 10000, "Bandwidth": 9619 })
        };
        let item = serde_json::json!({
            "Id": "875dfb08c96f2bea75f15815b1fd36f0",
            "Trickplay": {
                "875dfb08c96f2bea75f15815b1fd36f0": { "320": entry(320, 134), "640": entry(640, 268) },
                "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee": { "160": entry(160, 67), "240": entry(240, 100) },
                "11112222333344445555666677778888": { "320": { "Width": 320, "Height": 134, "TileWidth": 0 } }
            }
        });
        let pick =
            |source: Option<&str>, target| parse_trickplay(&item, source, target).map(|i| i.width);
        assert_eq!(
            pick(None, 320),
            Some(320),
            "no version given: the item's own id"
        );
        assert_eq!(
            pick(Some("875DFB08-C96F-2BEA-75F1-5815B1FD36F0"), 320),
            Some(320)
        );
        assert_eq!(
            pick(Some("875dfb08c96f2bea75f15815b1fd36f0"), 400),
            Some(640)
        );
        assert_eq!(
            pick(Some("aaaaaaaabbbbccccddddeeeeeeeeeeee"), 320),
            Some(240),
            "widest when none is wide enough"
        );
        assert_eq!(
            pick(Some("11112222333344445555666677778888"), 320),
            None,
            "an unusable grid"
        );
        assert_eq!(
            pick(Some("ffffffffffffffffffffffffffffffff"), 320),
            None,
            "the played version has none"
        );
        assert_eq!(
            parse_trickplay(&serde_json::json!({ "Id": "x" }), None, 320),
            None
        );
        assert_eq!(
            parse_trickplay(&item, None, 320),
            Some(wildwood_trickplay())
        );
    }

    #[test]
    fn media_segments_parse_names_numbers_and_ticks_and_drop_unusable_spans() {
        let data = serde_json::json!({
            "Items": [
                { "Type": "Outro", "StartTicks": 25_000_000_000_i64, "EndTicks": 26_200_000_000_i64 },
                { "Type": "Intro", "StartTicks": 600_000_000_i64, "EndTicks": 1_500_000_000_i64 },
                { "Type": 3, "StartTicks": 0, "EndTicks": 450_000_000_i64 },
                { "Type": "Unknown", "StartTicks": 0, "EndTicks": 900_000_000_i64 },
                { "Type": "Preview", "StartTicks": 100_000_000_i64, "EndTicks": 105_000_000_i64 },
                { "Type": "Commercial", "StartTicks": 900_000_000_i64, "EndTicks": 800_000_000_i64 },
                { "Type": "Intro" }
            ],
            "TotalRecordCount": 7,
            "StartIndex": 0
        });
        let segs = parse_media_segments(&data);
        assert_eq!(
            segs,
            vec![
                MediaSegment {
                    kind: MediaSegmentKind::Recap,
                    start_secs: 0.0,
                    end_secs: 45.0
                },
                MediaSegment {
                    kind: MediaSegmentKind::Intro,
                    start_secs: 60.0,
                    end_secs: 150.0
                },
                MediaSegment {
                    kind: MediaSegmentKind::Outro,
                    start_secs: 2500.0,
                    end_secs: 2620.0
                },
            ]
        );
        assert!(parse_media_segments(&serde_json::json!({ "Items": [] })).is_empty());
        assert!(parse_media_segments(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn auto_skip_follows_playback_into_a_segment_but_not_seeks() {
        // Playing across the start, or starting inside it.
        assert!(entered_by_playback(Some(59.98), 60.0, 60.0));
        assert!(entered_by_playback(None, 75.0, 60.0));
        // Seeking into the middle, or back into it from later on.
        assert!(!entered_by_playback(Some(20.0), 90.0, 60.0));
        assert!(!entered_by_playback(Some(200.0), 70.0, 60.0));
        // Already inside (e.g. after "Undo" put the playhead at the start and it kept playing).
        assert!(!entered_by_playback(Some(62.0), 62.02, 60.0));
    }

    #[test]
    fn media_prefs_without_auto_skip_key_load_with_it_off() {
        let old = r#"{"preferredAudioLanguage":"jpn","defaultSubtitleMode":"always","preferredSubtitleLanguage":"eng"}"#;
        let prefs: UserMediaPreferences = serde_json::from_str(old).unwrap();
        assert_eq!(prefs.preferred_audio_language, "jpn");
        assert!(!prefs.auto_skip_intros);
        assert!(prefs.series_intro_choices.is_empty());
        // Auto-play of the next episode is on for settings saved before it existed.
        assert!(prefs.auto_play_next);
        // So is keeping picture-in-picture on top, as it always was before it could be turned off.
        assert!(prefs.pip_on_top);
    }

    #[test]
    fn pip_placement_keeps_its_numbers_and_refuses_nonsense() {
        let p = PipPlacement {
            display: Some("a1b2".into()),
            x: 1680.0,
            y: -20.5,
            width: 640.0,
            height: 360.0,
            screen_px: Some((1680, -21)),
        };
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<PipPlacement>(&json).unwrap(), p);
        assert!(p.is_usable());
        // Saved where the desktop had no display id.
        let no_display: PipPlacement =
            serde_json::from_str(r#"{"x":0,"y":0,"width":464,"height":261}"#).unwrap();
        assert_eq!(no_display.display, None);
        assert_eq!(no_display.screen_px, None);
        assert!(no_display.is_usable());
        for bad in [
            PipPlacement {
                width: 0.0,
                ..p.clone()
            },
            PipPlacement {
                height: f32::NAN,
                ..p.clone()
            },
            PipPlacement {
                width: 1.0e9,
                ..p.clone()
            },
            PipPlacement {
                x: f32::INFINITY,
                ..p.clone()
            },
        ] {
            assert!(!bad.is_usable(), "{bad:?}");
        }
    }

    #[test]
    fn up_next_counts_down_over_the_credits_or_the_last_seconds() {
        let seg = |kind, start_secs, end_secs| MediaSegment {
            kind,
            start_secs,
            end_secs,
        };
        // Credits known: show when they start, play next 15 s into them.
        let segs = vec![
            seg(MediaSegmentKind::Intro, 60.0, 120.0),
            seg(MediaSegmentKind::Outro, 1300.0, 1400.0),
        ];
        let w = up_next_window(&segs, 1400.0).unwrap();
        assert_eq!((w.show_at_secs, w.autoplay_at_secs), (1300.0, 1315.0));
        // No credits timestamps: the last 25 s, playing next at the end.
        let w = up_next_window(&segs[..1], 1400.0).unwrap();
        assert_eq!((w.show_at_secs, w.autoplay_at_secs), (1375.0, 1400.0));
        // An "Outro" early in the item is not the end credits.
        let early = vec![seg(MediaSegmentKind::Outro, 100.0, 200.0)];
        assert_eq!(up_next_window(&early, 1400.0).unwrap().show_at_secs, 1375.0);
        // Too short, or length unknown.
        assert!(up_next_window(&[], 90.0).is_none());
        assert!(up_next_window(&[], 0.0).is_none());
    }

    #[test]
    fn live_tv_programme_progress_and_times() {
        use chrono::TimeZone;
        let at = |h: u32, m: u32| chrono::Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap();
        let prog = LiveTvProgram {
            name: "News".into(),
            episode_title: None,
            start: Some(at(20, 0)),
            end: Some(at(21, 0)),
        };
        assert_eq!(prog.progress_at(at(20, 15)), Some(0.25));
        assert_eq!(prog.progress_at(at(19, 0)), Some(0.0));
        assert_eq!(prog.progress_at(at(22, 0)), Some(1.0));
        assert!(prog.time_range_label().is_some_and(|l| l.contains('–')));
        let unknown = LiveTvProgram {
            start: None,
            ..prog
        };
        assert_eq!(unknown.progress_at(at(20, 15)), None);
        assert_eq!(unknown.time_range_label(), None);
    }

    #[test]
    fn the_next_episode_keeps_the_version_being_watched() {
        let src = |id: &str, name: &str, height: Option<i32>| {
            let mut streams = Vec::new();
            if let Some(h) = height {
                let mut v: MediaStreamTrack = serde_json::from_value(serde_json::json!({
                    "index": 0, "streamType": "Video", "codec": "hevc"
                }))
                .unwrap();
                v.height = Some(h);
                streams.push(v);
            }
            MediaSourceItem {
                origin_user_id: None,
                id: id.into(),
                name: name.into(),
                path: None,
                container: Some("mkv".into()),
                size: None,
                bitrate: None,
                video_type: None,
                media_streams: streams,
                origin_server_id: None,
                origin_server_name: None,
                origin_item_id: None,
                origin_item_title: None,
            }
        };
        // Same names on both episodes.
        let next = [src("a", "1080p", None), src("b", "4K", None)];
        assert_eq!(matching_source_id(&src("x", "4k", None), &next), Some("b"));
        // Names carry the episode title; the tag after " - " still lines up.
        let next = [
            src("a", "Show S01E02 - 1080p", None),
            src("b", "Show S01E02 - 2160p", None),
        ];
        assert_eq!(
            matching_source_id(&src("x", "Show S01E01 - 2160p", None), &next),
            Some("b")
        );
        // No usable name: fall back to the picture height.
        let next = [src("a", "", Some(1080)), src("b", "", Some(2160))];
        assert_eq!(
            matching_source_id(&src("x", "", Some(2160)), &next),
            Some("b")
        );
        // Nothing lines up, or only one version: keep the default.
        assert_eq!(
            matching_source_id(&src("x", "Director's Cut", Some(720)), &next),
            None
        );
        assert_eq!(matching_source_id(&src("x", "4K", None), &next[..1]), None);
        assert_eq!(source_label(&src("a", "  ", None)), "MKV");
    }

    #[test]
    fn federated_source_labels_disambiguates_identical_names_and_editions() {
        let make = |id: &str, name: &str, title: Option<&str>, h: i32, size: i64| MediaSourceItem {
            origin_user_id: None,
            id: id.into(),
            name: name.into(),
            path: None,
            container: Some("mkv".into()),
            size: Some(size),
            bitrate: None,
            video_type: None,
            media_streams: vec![
                serde_json::from_value(serde_json::json!({
                    "index": 0, "streamType": "Video", "codec": "hevc", "height": h
                }))
                .unwrap(),
            ],
            origin_server_id: Some("srv-a".into()),
            origin_server_name: Some("Home NAS".into()),
            origin_item_id: Some(id.into()),
            origin_item_title: title.map(str::to_string),
        };
        // Distinct names stay clean.
        let distinct = [
            make("1", "Dune - 4K", None, 2160, 20_000_000_000),
            make("2", "Dune - 1080p", None, 1080, 8_000_000_000),
        ];
        assert_eq!(
            federated_source_labels(&distinct, false, "Dune"),
            vec!["Dune - 4K", "Dune - 1080p"]
        );
        assert_eq!(
            federated_source_labels(&distinct, true, "Dune"),
            vec!["Home NAS • Dune - 4K", "Home NAS • Dune - 1080p"]
        );
        // Colliding names add resolution/codec, and size when specs also tie.
        let same_name = [
            make("1", "Dune", None, 2160, 21_474_836_480),
            make("2", "Dune", None, 1080, 8_589_934_592),
            make("3", "Dune", None, 1080, 4_294_967_296),
        ];
        assert_eq!(
            federated_source_labels(&same_name, false, "Dune"),
            vec![
                "Dune · 4K HEVC",
                "Dune · 1080p HEVC · 8.0 GB",
                "Dune · 1080p HEVC · 4.0 GB",
            ]
        );
        // Different edition titles on generic source names stay distinguishable.
        let cuts = [
            make(
                "1",
                "Blade Runner",
                Some("Blade Runner"),
                1080,
                8_000_000_000,
            ),
            make(
                "2",
                "Blade Runner",
                Some("Blade Runner (The Final Cut)"),
                2160,
                20_000_000_000,
            ),
        ];
        assert_eq!(
            federated_source_labels(&cuts, false, "Blade Runner"),
            vec!["Blade Runner", "Blade Runner (The Final Cut)"]
        );
    }

    #[test]
    fn server_count_counts_distinct_servers_not_merged_copies() {
        let mut item = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({ "Id": "a1", "Name": "Dune", "Type": "Movie" }),
            "http://h",
        );
        assert_eq!(item.server_count(), 1);
        item.merged_origins = vec![
            FederatedItemRef {
                user_id: None,
                state: Default::default(),
                server_id: "nas".into(),
                server_name: "NAS".into(),
                item_id: "a1".into(),
                series_id: None,
                season_id: None,
            },
            FederatedItemRef {
                user_id: None,
                state: Default::default(),
                server_id: "nas".into(),
                server_name: "NAS".into(),
                item_id: "a2".into(),
                series_id: None,
                season_id: None,
            },
        ];
        assert_eq!(item.server_count(), 1);
        item.merged_origins.push(FederatedItemRef {
            user_id: None,
            state: Default::default(),
            server_id: "cloud".into(),
            server_name: "Cloud".into(),
            item_id: "b1".into(),
            series_id: None,
            season_id: None,
        });
        assert_eq!(item.server_count(), 2);
    }

    #[test]
    fn next_episode_skips_missing_ones_and_rolls_into_the_next_season() {
        let ep = |id: &str, playable: bool| {
            let mut item = crate::backend::normalizer::normalize_jellyfin_item(
                &serde_json::json!({ "Id": id, "Name": id, "Type": "Episode" }),
                "http://h",
            );
            item.media_sources = playable.then(|| {
                vec![MediaSourceItem {
                    origin_user_id: None,
                    id: id.to_string(),
                    name: String::new(),
                    path: None,
                    container: None,
                    size: None,
                    bitrate: None,
                    video_type: None,
                    media_streams: Vec::new(),
                    origin_server_id: None,
                    origin_server_name: None,
                    origin_item_id: None,
                    origin_item_title: None,
                }]
            });
            item
        };
        let s1 = vec![
            ep("e1", true),
            ep("e2", false),
            ep("e3", true),
            ep("e4", true),
        ];
        let s2 = vec![ep("s2e1", false), ep("s2e2", true)];
        assert_eq!(
            next_episode_after(None, "e1", &s1, Some(&s2)).map(|e| e.id.as_str()),
            Some("e3")
        );
        assert_eq!(
            next_episode_after(None, "e3", &s1, Some(&s2)).map(|e| e.id.as_str()),
            Some("e4")
        );
        assert_eq!(
            next_episode_after(None, "e4", &s1, Some(&s2)).map(|e| e.id.as_str()),
            Some("s2e2")
        );
        assert!(next_episode_after(None, "e4", &s1, None).is_none());
        assert!(next_episode_after(None, "nope", &s1, Some(&s2)).is_none());
    }

    #[test]
    fn per_show_intro_choice_overrides_the_global_setting() {
        let mut prefs = UserMediaPreferences::default();
        let choice = |auto_skip| SeriesIntroChoice {
            series_name: "Show".into(),
            auto_skip,
        };
        prefs
            .series_intro_choices
            .insert("always".into(), choice(true));
        prefs
            .series_intro_choices
            .insert("never".into(), choice(false));

        assert!(prefs.auto_skip_intros_for(Some("always")));
        assert!(!prefs.auto_skip_intros_for(Some("never")));
        assert!(!prefs.auto_skip_intros_for(Some("other")));
        assert!(!prefs.auto_skip_intros_for(None));
        assert!(prefs.should_offer_series_auto_skip("other"));
        assert!(!prefs.should_offer_series_auto_skip("never"));

        prefs.auto_skip_intros = true;
        assert!(prefs.auto_skip_intros_for(Some("other")));
        assert!(prefs.auto_skip_intros_for(None));
        assert!(!prefs.auto_skip_intros_for(Some("never")));
        assert!(!prefs.should_offer_series_auto_skip("other"));

        let json = serde_json::to_string(&prefs).unwrap();
        let back: UserMediaPreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(back.series_intro_choices, prefs.series_intro_choices);
    }

    #[test]
    fn skip_prompt_covers_the_segment_until_its_last_second() {
        let segs = [
            MediaSegment {
                kind: MediaSegmentKind::Recap,
                start_secs: 0.0,
                end_secs: 45.0,
            },
            MediaSegment {
                kind: MediaSegmentKind::Intro,
                start_secs: 60.0,
                end_secs: 150.0,
            },
        ];
        assert_eq!(active_skip_segment(&segs, 0.0), Some(0));
        assert_eq!(active_skip_segment(&segs, 43.9), Some(0));
        assert_eq!(active_skip_segment(&segs, 44.5), None);
        assert_eq!(active_skip_segment(&segs, 59.9), None);
        assert_eq!(active_skip_segment(&segs, 60.0), Some(1));
        assert_eq!(active_skip_segment(&segs, 148.9), Some(1));
        assert_eq!(active_skip_segment(&segs, 150.0), None);
        assert_eq!(active_skip_segment(&[], 10.0), None);
    }

    fn remote(
        url: &str,
        w: i32,
        h: i32,
        rating: Option<f32>,
        votes: Option<i32>,
        kind: Option<&str>,
    ) -> RemoteImageItem {
        RemoteImageItem {
            provider_name: Some("TheMovieDb".into()),
            url: url.into(),
            thumbnail_url: None,
            height: Some(h),
            width: Some(w),
            community_rating: rating,
            vote_count: votes,
            rating_type: kind.map(str::to_string),
            language: None,
            image_type: "Primary".into(),
        }
    }

    #[test]
    fn remote_images_sort_by_resolution_then_votes() {
        let mut images = vec![
            remote("a", 500, 750, Some(5.0), Some(40), Some("Score")),
            remote("b", 2000, 3000, Some(5.2), Some(2), Some("Score")),
            remote("c", 1000, 1500, Some(5.5), Some(9), Some("Score")),
            remote("d", 2000, 3000, Some(5.3), Some(7), Some("Score")),
        ];
        sort_remote_images(&mut images, RemoteImageSort::Resolution);
        let order: Vec<_> = images.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(order, ["d", "b", "c", "a"]);

        sort_remote_images(&mut images, RemoteImageSort::Votes);
        let order: Vec<_> = images.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(order, ["a", "c", "d", "b"]);
    }

    #[test]
    fn fanart_likes_count_as_votes() {
        let likes = remote("f", 1000, 1426, Some(12.0), None, Some("Likes"));
        assert_eq!(likes.votes(), 12);
        assert_eq!(likes.score(), None);
        assert_eq!(likes.rating_label().as_deref(), Some("12 likes"));

        let score = remote("t", 1000, 1500, Some(5.318), Some(1), Some("Score"));
        assert_eq!(score.rating_label().as_deref(), Some("5.3 • 1 vote"));
        assert_eq!(
            remote("u", 1, 1, Some(0.0), Some(0), None).rating_label(),
            None
        );
    }

    #[test]
    fn preview_frames_follow_the_artwork_shape() {
        let posters = vec![
            remote("a", 2000, 3000, None, None, None),
            remote("b", 1000, 1426, None, None, None),
            remote("c", 750, 1061, None, None, None),
            remote("d", 0, 0, None, None, None),
        ];
        assert_eq!(preview_aspect_ratio(&posters, "Primary"), 2.0 / 3.0);

        let stills = vec![
            remote("e", 1920, 1080, None, None, None),
            remote("f", 1280, 720, None, None, None),
        ];
        assert_eq!(preview_aspect_ratio(&stills, "Primary"), 16.0 / 9.0);

        let banners = vec![remote("g", 1000, 185, None, None, None)];
        assert!((preview_aspect_ratio(&banners, "Banner") - 1000.0 / 185.0).abs() < 1e-4);

        assert_eq!(preview_aspect_ratio(&[], "Primary"), 2.0 / 3.0);
        assert_eq!(preview_aspect_ratio(&[], "Backdrop"), 16.0 / 9.0);
    }

    #[test]
    fn tmdb_previews_use_a_smaller_size() {
        let item = remote(
            "https://image.tmdb.org/t/p/original/abc.jpg",
            2000,
            3000,
            None,
            None,
            None,
        );
        assert_eq!(
            item.preview_url(),
            "https://image.tmdb.org/t/p/w500/abc.jpg"
        );
        let other = remote(
            "https://assets.fanart.tv/fanart/movies/1/a.jpg",
            1000,
            1426,
            None,
            None,
            None,
        );
        assert_eq!(other.preview_url(), other.url);
        let thumbed = RemoteImageItem {
            thumbnail_url: Some("https://x/preview.jpg".into()),
            ..other
        };
        assert_eq!(thumbed.preview_url(), "https://x/preview.jpg");
    }

    #[test]
    fn default_home_prefs_show_requested_three_sliders_plus_hero() {
        let prefs = UserHomePreferences::default().normalized();
        let enabled: Vec<HomeSectionKind> = prefs
            .sections
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.kind)
            .collect();
        assert_eq!(
            enabled,
            vec![
                HomeSectionKind::HeroSpotlight,
                HomeSectionKind::ContinueWatching,
                HomeSectionKind::RecentlyAddedMovies,
                HomeSectionKind::RecentlyAddedShows,
            ]
        );
        assert_eq!(prefs.sections.len(), HomeSectionKind::all().len());
        assert!(
            !prefs
                .sections
                .iter()
                .find(|s| s.kind == HomeSectionKind::ContinueWatchingOnly)
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn normalized_home_prefs_dedups_and_appends_missing() {
        let partial = UserHomePreferences {
            sections: vec![
                HomeSectionConfig {
                    kind: HomeSectionKind::ContinueWatching,
                    enabled: true,
                },
                HomeSectionConfig {
                    kind: HomeSectionKind::ContinueWatching,
                    enabled: false,
                },
            ],
            ui_scale: UiScaleMode::Large,
            ..Default::default()
        };
        let norm = partial.normalized();
        assert_eq!(norm.sections.len(), HomeSectionKind::all().len());
        assert_eq!(norm.sections[0].kind, HomeSectionKind::ContinueWatching);
        assert!(norm.sections[0].enabled);
        assert_eq!(norm.ui_scale, UiScaleMode::Large);
    }

    #[test]
    fn server_endpoints_prioritize_local_before_remote() {
        let srv = JellyfinServer {
            id: "srv-creampi".into(),
            name: "CreamPi".into(),
            url: "https://jelly.denindavis.com".into(),
            local_url: Some("http://192.168.2.104:8096/".into()),
            remote_url: Some("https://jelly.denindavis.com/".into()),
            last_connected: None,
            last_user_id: None,
            last_username: None,
            ping_ms: None,
            version: None,
        };
        assert!(srv.has_dual_endpoints());
        assert_eq!(
            srv.endpoints_prioritized(),
            vec![
                (true, "http://192.168.2.104:8096".to_string()),
                (false, "https://jelly.denindavis.com".to_string()),
            ]
        );
        assert!(srv.matches_url("http://192.168.2.104:8096"));
        assert!(srv.matches_url("https://jelly.denindavis.com"));
        assert!(srv.is_endpoint_local("http://192.168.2.104:8096"));
        assert!(!srv.is_endpoint_local("https://jelly.denindavis.com"));
    }

    #[test]
    fn mpv_settings_backward_compatible_json_defaults() {
        let old_json = r#"{"hwdec":"nvdec","cacheSize":"1024","audioPassthrough":false}"#;
        let parsed: MpvEngineSettings = serde_json::from_str(old_json).unwrap();
        assert_eq!(parsed.hwdec, "nvdec");
        assert_eq!(parsed.cache_size, "1024");
        assert!(!parsed.audio_passthrough);
        assert_eq!(parsed.playback_mode, PlaybackEngineMode::Inbuilt);
        assert_eq!(parsed.external_player_id, "auto");
        assert!(parsed.custom_player_path.is_empty());
    }

    #[test]
    fn hwdec_capabilities_matrix_windows_with_and_without_nvidia() {
        let with_nv = HwdecCapabilities {
            has_nvdec: true,
            has_d3d11va: true,
            has_videotoolbox: false,
            has_vaapi: false,
            has_vulkan: true,
        };
        let ids_with_nv: Vec<&str> = with_nv
            .available_options_for(HwdecPlatform::Windows)
            .into_iter()
            .map(|o| o.id)
            .collect();
        assert_eq!(ids_with_nv, vec!["nvdec", "d3d11va", "vulkan", "auto-safe"]);
        assert_eq!(with_nv.default_hwdec_for(HwdecPlatform::Windows), "nvdec");
        assert_eq!(
            with_nv.resolve_hwdec_for(HwdecPlatform::Windows, "nvdec"),
            "nvdec"
        );

        let amd_or_intel = HwdecCapabilities {
            has_nvdec: false,
            has_d3d11va: true,
            has_videotoolbox: false,
            has_vaapi: false,
            has_vulkan: true,
        };
        let ids_no_nv: Vec<&str> = amd_or_intel
            .available_options_for(HwdecPlatform::Windows)
            .into_iter()
            .map(|o| o.id)
            .collect();
        assert_eq!(ids_no_nv, vec!["d3d11va", "vulkan", "auto-safe"]);
        assert!(!ids_no_nv.contains(&"nvdec"));
        assert_eq!(
            amd_or_intel.default_hwdec_for(HwdecPlatform::Windows),
            "d3d11va"
        );
        assert_eq!(
            amd_or_intel.resolve_hwdec_for(HwdecPlatform::Windows, "nvdec"),
            "d3d11va"
        );
        assert_eq!(
            amd_or_intel.resolve_hwdec_for(HwdecPlatform::Windows, "vulkan"),
            "vulkan"
        );

        let software_only = HwdecCapabilities {
            has_nvdec: false,
            has_d3d11va: false,
            has_videotoolbox: false,
            has_vaapi: false,
            has_vulkan: false,
        };
        let ids_sw: Vec<&str> = software_only
            .available_options_for(HwdecPlatform::Windows)
            .into_iter()
            .map(|o| o.id)
            .collect();
        assert_eq!(ids_sw, vec!["auto-safe"]);
        assert_eq!(
            software_only.default_hwdec_for(HwdecPlatform::Windows),
            "auto-safe"
        );
        assert_eq!(
            software_only.resolve_hwdec_for(HwdecPlatform::Windows, "nvdec"),
            "auto-safe"
        );
    }

    #[test]
    fn hwdec_capabilities_matrix_macos_and_linux() {
        let mac = HwdecCapabilities {
            has_nvdec: false,
            has_d3d11va: false,
            has_videotoolbox: true,
            has_vaapi: false,
            has_vulkan: false,
        };
        let mac_ids: Vec<&str> = mac
            .available_options_for(HwdecPlatform::MacOs)
            .into_iter()
            .map(|o| o.id)
            .collect();
        assert_eq!(mac_ids, vec!["videotoolbox", "auto-safe"]);
        assert_eq!(mac.default_hwdec_for(HwdecPlatform::MacOs), "videotoolbox");
        assert_eq!(
            mac.resolve_hwdec_for(HwdecPlatform::MacOs, "nvdec"),
            "videotoolbox"
        );

        let linux_amd = HwdecCapabilities {
            has_nvdec: false,
            has_d3d11va: false,
            has_videotoolbox: false,
            has_vaapi: true,
            has_vulkan: true,
        };
        let linux_amd_ids: Vec<&str> = linux_amd
            .available_options_for(HwdecPlatform::Linux)
            .into_iter()
            .map(|o| o.id)
            .collect();
        assert_eq!(linux_amd_ids, vec!["vaapi", "vulkan", "auto-safe"]);
        assert_eq!(linux_amd.default_hwdec_for(HwdecPlatform::Linux), "vaapi");
        assert_eq!(
            linux_amd.resolve_hwdec_for(HwdecPlatform::Linux, "nvdec"),
            "vaapi"
        );

        let linux_headless = HwdecCapabilities {
            has_nvdec: false,
            has_d3d11va: false,
            has_videotoolbox: false,
            has_vaapi: false,
            has_vulkan: false,
        };
        assert_eq!(
            linux_headless.default_hwdec_for(HwdecPlatform::Linux),
            "auto-safe"
        );
        assert_eq!(
            linux_headless.resolve_hwdec_for(HwdecPlatform::Linux, "nvdec"),
            "auto-safe"
        );
    }

    #[test]
    fn theme_preferences_defaults_match_classic_crustyfin() {
        let prefs = ThemePreferences::default().normalized();
        assert_eq!(prefs.color_scheme, ColorSchemeMode::Dark);
        assert_eq!(prefs.theme_id, "crustyfin");
        assert_eq!(prefs.contrast_pct, 100);
        assert_eq!(prefs.glass_opacity_pct, 85);
        assert!(prefs.inherit_details_backdrop);
        assert_eq!(prefs.interface_font, InterfaceFontMode::Outfit);
        assert!(prefs.custom_themes.is_empty());

        let preset_names: Vec<(&str, &str)> = built_in_theme_presets()
            .iter()
            .map(|p| (p.id, p.name))
            .collect();
        assert_eq!(
            preset_names,
            vec![
                ("crustyfin", "Jadua Media"),
                ("t3-code", "Slate"),
                ("ocean", "Ocean"),
                ("grove", "Grove"),
                ("ember", "Ember"),
                ("iris", "Obsidian"),
            ]
        );
    }

    #[test]
    fn jadua_and_slate_presets_use_the_requested_palettes() {
        let presets = built_in_theme_presets();
        let jadua = presets.iter().find(|p| p.id == "crustyfin").unwrap();
        let slate = presets.iter().find(|p| p.id == "t3-code").unwrap();

        assert_eq!(jadua.name, "Jadua Media");
        assert!(!jadua.is_monochrome_default);
        assert_eq!(
            (
                jadua.dark_canvas_rgb,
                jadua.dark_surface_rgb,
                jadua.dark_recessed_rgb,
                jadua.light_canvas_rgb,
                jadua.light_surface_rgb,
                jadua.light_recessed_rgb,
            ),
            (0x0B0D12, 0x141720, 0x101219, 0xF3F5FA, 0xFFFFFF, 0xE8ECF6)
        );
        assert_eq!(jadua.dark_accent_rgb, 0x3D36B2);
        assert_eq!(jadua.light_accent_rgb, 0x3D36B2);

        assert_eq!(slate.name, "Slate");
        assert!(slate.is_monochrome_default);
        assert_eq!(slate.dark_canvas_rgb, 0x0D0D0F);
        assert_eq!(slate.dark_accent_rgb, 0xFFFFFF);
        assert_eq!(slate.light_canvas_rgb, 0xF4F4F6);
        assert_eq!(slate.light_accent_rgb, 0x111115);
    }

    #[test]
    fn theme_preferences_normalize_clamps_dedups_and_falls_back() {
        let dirty = ThemePreferences {
            color_scheme: ColorSchemeMode::System,
            theme_id: "missing-id".to_string(),
            contrast_pct: 10,
            glass_opacity_pct: 200,
            inherit_details_backdrop: false,
            interface_font: InterfaceFontMode::SystemSans,
            custom_themes: vec![
                CustomThemeSpec {
                    id: "empty-name".to_string(),
                    name: "  ".to_string(),
                    accent_rgb: 0x00_112233,
                    tint_rgb: 0x00_000000,
                    tint_strength: 10,
                },
                CustomThemeSpec {
                    id: "my-sky".to_string(),
                    name: "  Sky Custom  ".to_string(),
                    accent_rgb: 0xFF_38BDF8,
                    tint_rgb: 0x00_131B26,
                    tint_strength: 120,
                },
                CustomThemeSpec {
                    id: "my-sky".to_string(),
                    name: "Duplicate".to_string(),
                    accent_rgb: 0x00_FF0000,
                    tint_rgb: 0x00_000000,
                    tint_strength: 20,
                },
            ],
        };
        let norm = dirty.normalized();
        assert_eq!(norm.contrast_pct, 50);
        assert_eq!(norm.glass_opacity_pct, 100);
        assert_eq!(norm.theme_id, "crustyfin");
        assert_eq!(norm.custom_themes.len(), 1);
        assert_eq!(norm.custom_themes[0].name, "Sky Custom");
        assert_eq!(norm.custom_themes[0].accent_rgb, 0x00_38BDF8);
        assert_eq!(norm.custom_themes[0].tint_strength, 60);
    }

    #[test]
    fn hex_rgb_helpers_parse_and_format_cleanly() {
        assert_eq!(parse_hex_rgb("#38bdf8"), Some(0x38BDF8));
        assert_eq!(parse_hex_rgb("  17171a "), Some(0x17171A));
        assert_eq!(parse_hex_rgb("#FFF"), None);
        assert_eq!(parse_hex_rgb("zzzzzz"), None);
        assert_eq!(format_hex_rgb(0x38BDF8), "#38BDF8");
    }

    #[test]
    fn user_home_prefs_nav_views_backward_compatible_and_normalized() {
        let legacy_json = r#"{"sections":[],"uiScale":"compact"}"#;
        let legacy: UserHomePreferences =
            serde_json::from_str(legacy_json).expect("legacy home prefs json should parse");
        assert!(legacy.hidden_nav_views.is_empty());
        assert!(legacy.nav_view_order.is_empty());
        assert_eq!(legacy.ui_scale, UiScaleMode::Compact);
        assert_eq!(legacy.home_hero_height_pct, 100);
        assert_eq!(legacy.details_hero_height_pct, 100);
        assert!(
            legacy.shows_next_up,
            "Next Up stays on the Shows tab until hidden"
        );
        let hidden: UserHomePreferences =
            serde_json::from_str(r#"{"sections":[],"showsNextUp":false}"#).expect("parses");
        assert!(!hidden.normalized().shows_next_up);
        assert_eq!(
            legacy.home_card_size_pct, 100,
            "Home cards keep their size until changed"
        );
        assert!(
            !legacy.home_hover_info,
            "info on hover is off until turned on"
        );

        let dirty = UserHomePreferences {
            sections: Vec::new(),
            ui_scale: UiScaleMode::default(),
            font_scale: FontScaleMode::Large,
            home_hero_height_pct: 12,
            details_hero_height_pct: 180,
            hidden_nav_views: vec![
                " view-b ".into(),
                "".into(),
                "view-b".into(),
                "view-a".into(),
            ],
            nav_view_order: vec!["v1".into(), "  ".into(), "v1".into(), "v2".into()],
            shows_next_up: true,
            home_card_size_pct: 20,
            home_hover_info: true,
        };
        let norm = dirty.normalized();
        assert_eq!(norm.home_card_size_pct, HOME_CARD_PCT_MIN);
        assert!(norm.home_hover_info);
        assert_eq!(
            UserHomePreferences {
                home_card_size_pct: 250,
                ..UserHomePreferences::default()
            }
            .normalized()
            .home_card_size_pct,
            HOME_CARD_PCT_MAX
        );
        assert_eq!(norm.hidden_nav_views, vec!["view-b", "view-a"]);
        assert_eq!(norm.nav_view_order, vec!["v1", "v2"]);
        assert_eq!(norm.home_hero_height_pct, 45);
        assert_eq!(norm.details_hero_height_pct, 100);
    }
}
