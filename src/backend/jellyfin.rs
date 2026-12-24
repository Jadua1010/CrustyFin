#![allow(dead_code)]

use anyhow::{Context as _, Result};
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use super::metadata::{
    EditableItemMetadata, RemoteMetadataSearchQuery, RemoteMetadataSearchResult,
    parse_remote_search_results, rank_and_filter_remote_search_results, remote_search_target,
};
use super::models::{
    ActivityLogEntry, JellyfinPublicUser, LiveStreamInfo, LiveTvChannel, LocalImageItem, MediaItem,
    MediaSegment, MusicArtist, MusicGenreItem, RemoteImageItem, RemoteImagesResponse,
    ScheduledTaskInfo, SeasonItem, ServerPlayState, ServerSessionInfo, ServerSystemInfo,
    ServerVirtualFolder, TaskExecutionResult, TranscodingInfo,
};
use super::normalizer::{
    build_image_url, live_stream_from_playback_info, normalize_jellyfin_item,
    normalize_live_tv_channel, normalize_season_item, normalize_server_url, resolution_rank,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinAuthResponse {
    #[serde(rename = "AccessToken")]
    pub access_token: String,
    #[serde(rename = "ServerId")]
    pub server_id: Option<String>,
    #[serde(rename = "User")]
    pub user: JellyfinUser,
}

impl JellyfinAuthResponse {
    pub fn bind_server(&mut self, instance: &str) -> Result<()> {
        anyhow::ensure!(
            !instance.trim().is_empty()
                && self
                    .server_id
                    .as_deref()
                    .is_none_or(|id| id.eq_ignore_ascii_case(instance)),
            "Sign-in returned a different server identity"
        );
        anyhow::ensure!(
            !self.user.id.trim().is_empty() && !self.access_token.trim().is_empty(),
            "Sign-in returned an incomplete session"
        );
        self.server_id = Some(instance.to_string());
        Ok(())
    }
}

/// A Quick Connect sign-in in progress: `code` is shown to the user to approve on a device that
/// is already signed in; `secret` is polled and then exchanged for a session.
#[derive(Debug, Clone, Deserialize)]
pub struct QuickConnectState {
    #[serde(rename = "Secret")]
    pub secret: String,
    #[serde(rename = "Code")]
    pub code: String,
    #[serde(rename = "Authenticated", default)]
    pub authenticated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinUser {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "PrimaryImageTag")]
    pub primary_image_tag: Option<String>,
    #[serde(rename = "Policy", default)]
    pub policy: Option<JellyfinUserPolicy>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JellyfinUserPolicy {
    #[serde(rename = "IsAdministrator", default)]
    pub is_administrator: bool,
}

impl JellyfinUser {
    /// `None` when the server didn't include a policy (unknown, so admin-only UI stays visible).
    pub fn is_administrator(&self) -> Option<bool> {
        self.policy.as_ref().map(|p| p.is_administrator)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawJellyfinPublicUser {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "PrimaryImageTag")]
    pub primary_image_tag: Option<String>,
    #[serde(rename = "HasPassword")]
    pub has_password: Option<bool>,
    #[serde(rename = "ServerId")]
    pub server_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicServerInfo {
    #[serde(rename = "ServerName")]
    pub server_name: String,
    #[serde(rename = "Version")]
    pub version: String,
    #[serde(rename = "Id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinView {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "CollectionType")]
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SyncPlayGroupInfo {
    #[serde(rename = "GroupId")]
    pub group_id: String,
    #[serde(rename = "GroupName", default)]
    pub group_name: String,
    #[serde(rename = "State", default)]
    pub state: Option<String>,
    #[serde(rename = "Participants", default)]
    pub participants: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyncPlayServerTime {
    #[serde(rename = "RequestReceptionTime")]
    pub request_reception_time: String,
    #[serde(rename = "ResponseTransmissionTime")]
    pub response_transmission_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinViewsResult {
    #[serde(rename = "Items")]
    pub items: Vec<JellyfinView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinItemsResult {
    #[serde(rename = "Items")]
    pub items: Vec<JellyfinItem>,
    #[serde(rename = "TotalRecordCount")]
    pub total_record_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JellyfinItem {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Type")]
    pub item_type: String,
    #[serde(rename = "SeriesName")]
    pub series_name: Option<String>,
    #[serde(rename = "SeriesId")]
    pub series_id: Option<String>,
    #[serde(rename = "SeasonNumber")]
    pub season_number: Option<i32>,
    #[serde(rename = "IndexNumber")]
    pub episode_number: Option<i32>,
    #[serde(rename = "ParentIndexNumber")]
    pub parent_index_number: Option<i32>,
    #[serde(rename = "ProductionYear")]
    pub year: Option<i32>,
    #[serde(rename = "RunTimeTicks")]
    pub run_time_ticks: Option<i64>,
    #[serde(rename = "Overview")]
    pub overview: Option<String>,
    #[serde(rename = "Genres")]
    pub genres: Option<Vec<String>>,
    #[serde(rename = "UserData")]
    pub user_data: Option<UserData>,
    #[serde(rename = "ImageTags")]
    pub image_tags: Option<serde_json::Value>,
    #[serde(rename = "BackdropImageTags")]
    pub backdrop_image_tags: Option<Vec<String>>,
    #[serde(rename = "Container")]
    pub container: Option<String>,
    #[serde(rename = "AlbumArtist")]
    pub album_artist: Option<String>,
    #[serde(rename = "OriginalTitle")]
    pub original_title: Option<String>,
    #[serde(rename = "ProductionLocations")]
    pub production_locations: Option<Vec<String>>,
    #[serde(rename = "MediaStreams")]
    pub media_streams: Option<serde_json::Value>,
    #[serde(rename = "MediaSources")]
    pub media_sources: Option<serde_json::Value>,
    #[serde(rename = "CommunityRating")]
    pub community_rating: Option<f32>,
    #[serde(rename = "OfficialRating")]
    pub official_rating: Option<String>,
    #[serde(rename = "DateCreated")]
    pub date_created: Option<String>,
    #[serde(rename = "PremiereDate")]
    pub premiere_date: Option<String>,
    #[serde(rename = "ParentBackdropItemId")]
    pub parent_backdrop_item_id: Option<String>,
    #[serde(rename = "ParentBackdropImageTags")]
    pub parent_backdrop_image_tags: Option<Vec<String>>,
    #[serde(rename = "ParentLogoItemId")]
    pub parent_logo_item_id: Option<String>,
    #[serde(rename = "ParentLogoImageTag")]
    pub parent_logo_image_tag: Option<String>,
    #[serde(rename = "ParentThumbItemId")]
    pub parent_thumb_item_id: Option<String>,
    #[serde(rename = "ParentThumbImageTag")]
    pub parent_thumb_image_tag: Option<String>,
    #[serde(rename = "SeriesThumbImageTag")]
    pub series_thumb_image_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserData {
    #[serde(rename = "PlaybackPositionTicks", default)]
    pub playback_position_ticks: i64,
    #[serde(rename = "Played", default)]
    pub played: bool,
    #[serde(rename = "IsFavorite", default)]
    pub is_favorite: bool,
}

/// Identifiers tying Start / Progress / Stopped playstate calls to one Jellyfin playback session.
#[derive(Debug, Clone)]
pub struct PlaybackReportMeta {
    pub item_id: String,
    pub media_source_id: Option<String>,
    pub play_session_id: String,
    /// Set for Live TV. Reporting it with the stop lets the server close the tuner stream.
    pub live_stream_id: Option<String>,
}

impl PlaybackReportMeta {
    pub fn new(item_id: impl Into<String>, media_source_id: Option<String>) -> Self {
        static NEXT_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = NEXT_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            item_id: item_id.into(),
            media_source_id: media_source_id.filter(|s| !s.trim().is_empty()),
            play_session_id: format!("cf-{:x}-{:x}", ts, seq),
            live_stream_id: None,
        }
    }

    /// Reports for a live stream the server opened, under the play session it opened it in.
    pub fn for_live_stream(item_id: impl Into<String>, live: &LiveStreamInfo) -> Self {
        let mut meta = Self::new(item_id, Some(live.media_source_id.clone()));
        if let Some(ps) = live.play_session_id.clone().filter(|s| !s.is_empty()) {
            meta.play_session_id = ps;
        }
        meta.live_stream_id = live.live_stream_id.clone();
        meta
    }
}

/// Computes the safest final position (in seconds) to send on playback stop.
/// Guards against overwriting an existing resume bookmark with `0` if playback never loaded.
pub fn effective_playback_stop_secs(
    position_secs: f64,
    duration_secs: f64,
    observed_playback: bool,
    eof_reached: bool,
    initial_position_secs: f64,
) -> f64 {
    if eof_reached {
        return duration_secs.max(position_secs).max(0.0);
    }
    if !observed_playback && position_secs <= 0.1 && initial_position_secs > 5.0 {
        return initial_position_secs;
    }
    if duration_secs > 10.0 && position_secs >= duration_secs - 5.0 {
        return duration_secs;
    }
    position_secs.max(0.0)
}

#[derive(Debug, Default)]
struct ReporterStatus {
    started: bool,
    stopped: bool,
}

enum PlaybackReportCmd {
    Start {
        ticks: i64,
        paused: bool,
    },
    Progress {
        ticks: i64,
        paused: bool,
        event_name: &'static str,
        ack: Option<tokio::sync::oneshot::Sender<()>>,
    },
    Stop {
        ticks: i64,
        ack: Option<tokio::sync::oneshot::Sender<()>>,
    },
}

/// Serializes `/Sessions/Playing` -> `/Progress` -> `/Stopped` requests per playback session
/// so Jellyfin always receives them in order and callers can await stop completion before refreshing UI.
#[derive(Debug, Clone)]
pub struct PlaybackSessionReporter {
    tx: tokio::sync::mpsc::UnboundedSender<PlaybackReportCmd>,
    meta: PlaybackReportMeta,
    initial_position_secs: f64,
    status: std::sync::Arc<std::sync::Mutex<ReporterStatus>>,
    volume_state: std::sync::Arc<std::sync::Mutex<(f64, bool)>>,
}

impl PlaybackSessionReporter {
    pub fn spawn(
        jf: std::sync::Arc<JellyfinService>,
        server_url: String,
        token: String,
        meta: PlaybackReportMeta,
        initial_position_secs: f64,
    ) -> Self {
        Self::spawn_with_handle(
            jf,
            server_url,
            token,
            meta,
            initial_position_secs,
            crate::tokio_rt::runtime().handle().clone(),
        )
    }

    pub fn spawn_with_handle(
        jf: std::sync::Arc<JellyfinService>,
        server_url: String,
        token: String,
        meta: PlaybackReportMeta,
        initial_position_secs: f64,
        handle: tokio::runtime::Handle,
    ) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PlaybackReportCmd>();
        let status = std::sync::Arc::new(std::sync::Mutex::new(ReporterStatus::default()));
        let volume_state = std::sync::Arc::new(std::sync::Mutex::new((100.0, false)));
        let task_meta = meta.clone();
        let task_volume_state = volume_state.clone();

        handle.spawn(async move {
            let mut started = false;
            let mut stopped = false;
            let current_volume = || {
                task_volume_state
                    .lock()
                    .map(|state| *state)
                    .unwrap_or((100.0, false))
            };

            while let Some(cmd) = rx.recv().await {
                match cmd {
                    PlaybackReportCmd::Start { ticks, paused } => {
                        if stopped || started {
                            continue;
                        }
                        let (volume, muted) = current_volume();
                        match jf
                            .report_playback_start(
                                &server_url,
                                &task_meta,
                                ticks,
                                paused,
                                volume,
                                muted,
                                &token,
                            )
                            .await
                        {
                            Ok(()) => {
                                started = true;
                            }
                            Err(err) => {
                                log::warn!("Jellyfin playback start report failed: {:#}", err);
                            }
                        }
                    }
                    PlaybackReportCmd::Progress {
                        ticks,
                        paused,
                        event_name,
                        ack,
                    } => {
                        if !stopped {
                            let (volume, muted) = current_volume();
                            if !started
                                && jf
                                    .report_playback_start(
                                        &server_url,
                                        &task_meta,
                                        ticks,
                                        paused,
                                        volume,
                                        muted,
                                        &token,
                                    )
                                    .await
                                    .is_ok()
                            {
                                started = true;
                            }
                            if let Err(err) = jf
                                .report_playback_progress(
                                    &server_url,
                                    &task_meta,
                                    ticks,
                                    paused,
                                    event_name,
                                    volume,
                                    muted,
                                    &token,
                                )
                                .await
                            {
                                log::warn!("Jellyfin playback progress report failed: {:#}", err);
                            }
                        }
                        if let Some(ch) = ack {
                            let _ = ch.send(());
                        }
                    }
                    PlaybackReportCmd::Stop { ticks, ack } => {
                        if !stopped {
                            let (volume, muted) = current_volume();
                            if !started
                                && jf
                                    .report_playback_start(
                                        &server_url,
                                        &task_meta,
                                        ticks,
                                        false,
                                        volume,
                                        muted,
                                        &token,
                                    )
                                    .await
                                    .is_ok()
                            {
                                started = true;
                            }
                            let mut stop_res = jf
                                .report_playback_stopped(&server_url, &task_meta, ticks, &token)
                                .await;
                            if stop_res.is_err() {
                                tokio::time::sleep(Duration::from_millis(200)).await;
                                stop_res = jf
                                    .report_playback_stopped(&server_url, &task_meta, ticks, &token)
                                    .await;
                            }
                            if let Err(err) = stop_res {
                                log::warn!("Jellyfin playback stop report failed: {:#}", err);
                            }
                            stopped = true;
                        }
                        if let Some(ch) = ack {
                            let _ = ch.send(());
                        }
                    }
                }
            }
        });

        Self {
            tx,
            meta,
            initial_position_secs: initial_position_secs.max(0.0),
            status,
            volume_state,
        }
    }

    pub fn item_id(&self) -> &str {
        &self.meta.item_id
    }

    pub fn initial_position_secs(&self) -> f64 {
        self.initial_position_secs
    }

    pub fn set_volume_state(&self, volume: f64, muted: bool) {
        if let Ok(mut state) = self.volume_state.lock() {
            state.0 = volume.clamp(0.0, 150.0);
            state.1 = muted;
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.status.lock().map(|s| s.stopped).unwrap_or(false)
    }

    fn secs_to_ticks(pos_secs: f64) -> i64 {
        if pos_secs.is_finite() {
            (pos_secs.max(0.0) * 10_000_000.0).round() as i64
        } else {
            0
        }
    }

    pub fn report_start(&self, pos_secs: f64, paused: bool) {
        let should_send = self
            .status
            .lock()
            .map(|mut s| {
                if s.started || s.stopped {
                    false
                } else {
                    s.started = true;
                    true
                }
            })
            .unwrap_or(false);
        if should_send {
            let _ = self.tx.send(PlaybackReportCmd::Start {
                ticks: Self::secs_to_ticks(pos_secs),
                paused,
            });
        }
    }

    pub fn report_progress(&self, pos_secs: f64, paused: bool, event_name: &'static str) {
        if self.is_stopped() {
            return;
        }
        let _ = self.tx.send(PlaybackReportCmd::Progress {
            ticks: Self::secs_to_ticks(pos_secs),
            paused,
            event_name,
            ack: None,
        });
    }

    pub fn report_progress_blocking(&self, pos_secs: f64, paused: bool, timeout: Duration) {
        if self.is_stopped() {
            return;
        }
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        if self
            .tx
            .send(PlaybackReportCmd::Progress {
                ticks: Self::secs_to_ticks(pos_secs),
                paused,
                event_name: "timeupdate",
                ack: Some(ack_tx),
            })
            .is_err()
        {
            return;
        }
        let _ = crate::tokio_rt::runtime()
            .block_on(async move { tokio::time::timeout(timeout, ack_rx).await });
    }

    /// Sends playback stop and awaits completion. Returns `true` if this call initiated the stop.
    pub fn stop_future(
        &self,
        pos_secs: f64,
    ) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
        let should_stop = self
            .status
            .lock()
            .map(|mut s| {
                if s.stopped {
                    false
                } else {
                    s.stopped = true;
                    true
                }
            })
            .unwrap_or(false);
        if !should_stop {
            return None;
        }
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        if self
            .tx
            .send(PlaybackReportCmd::Stop {
                ticks: Self::secs_to_ticks(pos_secs),
                ack: Some(ack_tx),
            })
            .is_err()
        {
            return None;
        }
        Some(async move {
            let _ = tokio::time::timeout(Duration::from_secs(4), ack_rx).await;
        })
    }

    pub fn stop_blocking(&self, pos_secs: f64, timeout: Duration) {
        let Some(fut) = self.stop_future(pos_secs) else {
            return;
        };
        let _ = crate::tokio_rt::runtime()
            .block_on(async move { tokio::time::timeout(timeout, fut).await });
    }
}

/// `RequestBuilder::send` that also tells the UI's connectivity monitor about transport failures
/// (refused, timed out, DNS...), so an unreachable server is noticed even when only cached data
/// is on screen.
trait SendTracked {
    async fn send_tracked(self) -> reqwest::Result<reqwest::Response>;
}

impl SendTracked for reqwest::RequestBuilder {
    async fn send_tracked(self) -> reqwest::Result<reqwest::Response> {
        let res = self.send().await;
        if res.is_err() {
            crate::http::note_network_trouble();
        }
        res
    }
}

/// How a filmography query names its person.
#[derive(Debug, Clone, Copy)]
pub enum PersonFilter<'a> {
    /// The person's id on this server.
    Id(&'a str),
    /// The person's name, for a server whose ids differ.
    Name(&'a str),
}

pub struct JellyfinService {
    client: reqwest::Client,
    download_client: reqwest::Client,
}

/// Short, user-facing description of a network failure (the full chain goes to the log).
fn describe_net_error(err: &anyhow::Error) -> String {
    if let Some(re) = err.chain().find_map(|e| e.downcast_ref::<reqwest::Error>()) {
        if re.is_timeout() {
            return "timed out".into();
        }
        if re.is_connect() {
            return "couldn't connect".into();
        }
        if let Some(status) = re.status() {
            return format!("HTTP {}", status.as_u16());
        }
        if re.is_decode() {
            return "unexpected response".into();
        }
        return "network error".into();
    }
    let msg = err.to_string();
    if msg.chars().count() > 80 {
        format!("{}…", msg.chars().take(80).collect::<String>())
    } else {
        msg
    }
}

/// Message to show in the UI for `err`: the outermost (our own) message plus a short network
/// reason, never serde/reqwest internals or request URLs. Log the sanitized message only.
pub fn user_facing_error(err: &anyhow::Error) -> String {
    let net = err.chain().find_map(|e| e.downcast_ref::<reqwest::Error>());
    let top_is_net = err
        .chain()
        .next()
        .and_then(|e| e.downcast_ref::<reqwest::Error>())
        .is_some();
    let top = err.to_string();
    let msg = match net {
        Some(re) if top_is_net && re.is_decode() => {
            "The server sent an unexpected response".to_string()
        }
        Some(_) if top_is_net => format!("Can't reach the server ({})", describe_net_error(err)),
        Some(_) if !top.contains("unexpected response") => {
            format!("{} ({})", top, describe_net_error(err))
        }
        _ => top,
    };
    log::warn!("{msg}");
    if msg.chars().count() > 200 {
        format!("{}…", msg.chars().take(200).collect::<String>())
    } else {
        msg
    }
}

/// Whether another `StartIndex` page should be requested after receiving `page_len` items for a
/// page of `page_limit`, with `fetched` items accumulated so far.
fn library_page_has_more(
    fetched: usize,
    page_len: usize,
    page_limit: usize,
    total: Option<usize>,
    wanted: usize,
) -> bool {
    if page_len == 0 || fetched >= wanted {
        return false;
    }
    match total {
        Some(t) => fetched < t,
        None => page_len >= page_limit,
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedServerEndpoint {
    pub url: String,
    pub info: PublicServerInfo,
    pub ping_ms: u64,
    pub is_local: bool,
}

impl JellyfinService {
    pub fn new() -> Self {
        Self {
            client: crate::http::build_api_client(Some(Duration::from_secs(20))),
            download_client: crate::http::build_api_client(None),
        }
    }

    fn sanitize_header_val(s: &str) -> String {
        s.chars()
            .filter(|&c| !c.is_control() && c != '"' && c != '\r' && c != '\n')
            .collect()
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        resp: reqwest::Response,
        op: &str,
    ) -> Result<T> {
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let snippet: String = body.chars().take(180).collect();
            if snippet.trim().is_empty() {
                anyhow::bail!("{} failed (HTTP {})", op, status);
            }
            anyhow::bail!("{} failed (HTTP {}): {}", op, status, snippet);
        }
        crate::http::note_server_reachable();
        // Keep serde's message in the error chain (for logs) but lead with something readable.
        resp.json()
            .await
            .with_context(|| format!("{} failed: the server sent an unexpected response", op))
    }

    pub(crate) fn auth_headers(server_url: &str, token: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let dev_id =
            Self::sanitize_header_val(&crate::backend::normalizer::client_device_id(server_url));
        let dev_name = Self::sanitize_header_val(crate::backend::normalizer::client_device_name());
        let token_part = token
            .map(Self::sanitize_header_val)
            .filter(|t| !t.is_empty())
            .map(|t| format!(", Token=\"{}\"", t))
            .unwrap_or_default();
        let auth_str = format!(
            "MediaBrowser Client=\"Jadua Media Client\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"{}",
            dev_name,
            dev_id,
            env!("CARGO_PKG_VERSION"),
            token_part
        );
        if let Ok(mut val) = HeaderValue::from_str(&auth_str) {
            val.set_sensitive(token.is_some());
            headers.insert("Authorization", val.clone());
            headers.insert("X-Emby-Authorization", val);
        }
        headers
    }

    /// Ping Jellyfin public info with a caller-specified timeout
    pub async fn ping_server_with_timeout(
        &self,
        server_url: &str,
        timeout: Duration,
    ) -> Result<(PublicServerInfo, u64)> {
        let clean = normalize_server_url(server_url);
        if clean.is_empty() {
            anyhow::bail!("Empty server URL");
        }
        let url = format!("{}/System/Info/Public", clean);
        let started = Instant::now();
        let resp = self
            .client
            .get(&url)
            .timeout(timeout)
            .headers(Self::auth_headers(&clean, None))
            .send_tracked()
            .await?;
        let ms = started.elapsed().as_millis().max(1) as u64;
        if !resp.status().is_success() {
            anyhow::bail!("Server returned HTTP {}", resp.status());
        }
        let res: PublicServerInfo = resp.json().await?;
        crate::http::note_server_reachable();
        Ok((res, ms))
    }

    /// Check the public instance ID before reusing a sign-in at either address. An address
    /// that answers with a different identity is skipped, just like an unreachable address.
    pub async fn resolve_verified_endpoint(
        &self,
        local: Option<&str>,
        remote: Option<&str>,
        expected: Option<&str>,
    ) -> Result<ResolvedServerEndpoint> {
        let mut mismatch = false;
        let mut last_error = None;
        for (lan, url) in [(true, local), (false, remote)] {
            let Some(url) = url.filter(|s| !s.is_empty()) else {
                continue;
            };
            let timeout = if lan {
                Duration::from_millis(1400)
            } else {
                Duration::from_secs(8)
            };
            if !lan && local.is_some_and(|l| crate::backend::normalizer::server_urls_equal(l, url))
            {
                continue;
            }
            match self.ping_server_with_timeout(url, timeout).await {
                Ok((info, ping_ms)) => {
                    if info.id.trim().is_empty()
                        || expected.is_some_and(|id| !info.id.eq_ignore_ascii_case(id))
                    {
                        mismatch = true;
                        continue;
                    }
                    return Ok(ResolvedServerEndpoint {
                        url: normalize_server_url(url),
                        info,
                        ping_ms,
                        is_local: lan || crate::backend::normalizer::is_probable_local_url(url),
                    });
                }
                Err(e) => last_error = Some(e),
            }
        }
        if mismatch {
            anyhow::bail!(
                "Jellyfin server identity changed. Check its addresses and sign in again."
            );
        }
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("No server address configured")))
    }

    /// Ping Jellyfin public info to verify server is reachable
    pub async fn test_connection(&self, server_url: &str) -> Result<PublicServerInfo> {
        let (res, _) = self
            .ping_server_with_timeout(server_url, Duration::from_secs(10))
            .await?;
        Ok(res)
    }

    /// Ping server and measure round-trip latency in ms
    pub async fn ping_server(&self, server_url: &str) -> Result<(PublicServerInfo, u64)> {
        self.ping_server_with_timeout(server_url, Duration::from_secs(8))
            .await
    }

    /// Best-effort logout to close the server session cleanly on sign-out
    pub async fn logout_session(&self, server_url: &str, token: &str) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}/Sessions/Logout", clean);
        let _ = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(4))
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await;
        Ok(())
    }

    /// Revoke/delete a device session from the server
    pub async fn revoke_device_session(
        &self,
        server_url: &str,
        token: &str,
        device_id: &str,
    ) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}/Devices", clean);
        let resp = self
            .client
            .delete(&url)
            .query(&[("id", device_id)])
            .timeout(Duration::from_secs(8))
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            anyhow::bail!("Failed to end session (HTTP {}): {}", status, err_text);
        }
        Ok(())
    }

    /// Validate active session token. Returns Ok(None) strictly on 401/403; Err on network error.
    pub async fn validate_session(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Option<JellyfinUser>> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}/Users/Me", clean);
        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(8))
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED
            || resp.status() == reqwest::StatusCode::FORBIDDEN
        {
            return Ok(None);
        }
        if !resp.status().is_success() {
            anyhow::bail!("Session check HTTP {}", resp.status());
        }
        let user: JellyfinUser = resp.json().await?;
        Ok(Some(user))
    }

    /// Fetch all public users on the Jellyfin server
    pub async fn get_public_users(&self, server_url: &str) -> Result<Vec<JellyfinPublicUser>> {
        let url = format!("{}/Users/Public", server_url.trim_end_matches('/'));
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, None))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Server returned HTTP {}", resp.status());
        }
        let raw: Vec<RawJellyfinPublicUser> = resp.json().await?;
        Ok(raw
            .into_iter()
            .map(|u| JellyfinPublicUser {
                id: u.id,
                name: u.name,
                primary_image_tag: u.primary_image_tag,
                has_password: u.has_password,
                server_id: u.server_id,
            })
            .collect())
    }

    /// Authenticate user by username and password
    pub async fn authenticate(
        &self,
        server_url: &str,
        username: &str,
        password: &str,
    ) -> Result<JellyfinAuthResponse> {
        let url = format!(
            "{}/Users/AuthenticateByName",
            server_url.trim_end_matches('/')
        );
        let body = serde_json::json!({
            "Username": username,
            "Pw": password,
        });

        let resp = self
            .client
            .post(&url)
            .headers(Self::auth_headers(server_url, None))
            .json(&body)
            .send_tracked()
            .await?;

        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            anyhow::bail!("Invalid username or password.");
        } else if !resp.status().is_success() {
            let status = resp.status();
            anyhow::bail!("Jellyfin sign-in failed (HTTP {})", status);
        }

        let res: JellyfinAuthResponse = resp.json().await?;
        Ok(res)
    }

    /// Start a Quick Connect sign-in. The server ties it to this device's id, so the same
    /// headers must be sent when polling and signing in.
    pub async fn quick_connect_initiate(&self, server_url: &str) -> Result<QuickConnectState> {
        let url = format!("{}/QuickConnect/Initiate", server_url.trim_end_matches('/'));
        // Jellyfin 10.9+ takes POST; 10.8 took GET.
        let mut resp = self
            .client
            .post(&url)
            .headers(Self::auth_headers(server_url, None))
            .send_tracked()
            .await?;
        if matches!(
            resp.status(),
            reqwest::StatusCode::METHOD_NOT_ALLOWED | reqwest::StatusCode::NOT_FOUND
        ) {
            resp = self
                .client
                .get(&url)
                .headers(Self::auth_headers(server_url, None))
                .send_tracked()
                .await?;
        }
        if matches!(
            resp.status(),
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
        ) {
            anyhow::bail!("Quick Connect is turned off on this server.");
        }
        Self::send_json(resp, "Start Quick Connect").await
    }

    /// Whether the Quick Connect code behind `secret` has been approved yet.
    pub async fn quick_connect_status(
        &self,
        server_url: &str,
        secret: &str,
    ) -> Result<QuickConnectState> {
        let url = format!("{}/QuickConnect/Connect", server_url.trim_end_matches('/'));
        let resp = self
            .client
            .get(&url)
            .query(&[("secret", secret)])
            .headers(Self::auth_headers(server_url, None))
            .send_tracked()
            .await
            .map_err(reqwest::Error::without_url)?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            anyhow::bail!("The Quick Connect code expired. Start again for a new one.");
        }
        // Never include the polling URL, a response body, or the secret in diagnostics.
        if !resp.status().is_success() {
            anyhow::bail!("Quick Connect failed (HTTP {})", resp.status());
        }
        Ok(resp.json().await.map_err(reqwest::Error::without_url)?)
    }

    /// Approve a Quick Connect request using an existing signed-in Jellyfin session.
    pub async fn quick_connect_authorize(
        &self,
        server_url: &str,
        token: &str,
        code: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/QuickConnect/Authorize",
            server_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .query(&[("code", code)])
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Could not authorize Quick Connect with the active Jellyfin session")?;
        let authorized: bool = Self::send_json(resp, "Authorize Quick Connect").await?;
        anyhow::ensure!(
            authorized,
            "Jellyfin did not approve the request. Make sure this session belongs to the server configured in Seerr."
        );
        Ok(())
    }

    /// Exchange an approved Quick Connect secret for a session.
    pub async fn authenticate_with_quick_connect(
        &self,
        server_url: &str,
        secret: &str,
    ) -> Result<JellyfinAuthResponse> {
        let url = format!(
            "{}/Users/AuthenticateWithQuickConnect",
            server_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .headers(Self::auth_headers(server_url, None))
            .json(&serde_json::json!({ "Secret": secret }))
            .send_tracked()
            .await?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            anyhow::bail!("Quick Connect wasn't approved. Start again for a new code.");
        }
        if !resp.status().is_success() {
            anyhow::bail!("Quick Connect sign-in failed (HTTP {})", resp.status());
        }
        Ok(resp.json().await?)
    }

    /// Fetch all enabled libraries (Views) for this user
    pub async fn get_user_views(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<Vec<JellyfinView>> {
        let url = format!(
            "{}/Users/{}/Views",
            server_url.trim_end_matches('/'),
            crate::backend::normalizer::encode_path_segment(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: JellyfinViewsResult = Self::send_json(resp, "Fetch user views").await?;
        Ok(res.items)
    }

    /// Fetch Continue Watching items for the user
    pub async fn get_resume_items(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<Vec<JellyfinItem>> {
        let url = format!(
            "{}/Users/{}/Items/Resume?Limit=12&MediaTypes=Video&Fields=Overview,Genres,PrimaryImageAspectRatio,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ImageTags,ProviderIds",
            server_url.trim_end_matches('/'),
            crate::backend::normalizer::encode_path_segment(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: JellyfinItemsResult = Self::send_json(resp, "Fetch resume items").await?;
        Ok(res.items)
    }

    /// Fetch NextUp episodes for in-progress series
    pub async fn get_next_up(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<Vec<JellyfinItem>> {
        let url = format!(
            "{}/Shows/NextUp?userId={}&Limit=12&Fields=Overview,Genres,PrimaryImageAspectRatio,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ImageTags,ProviderIds",
            server_url.trim_end_matches('/'),
            urlencoding::encode(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: JellyfinItemsResult = Self::send_json(resp, "Fetch Next Up").await?;
        Ok(res.items)
    }

    /// Fetch items for a specific library view with proper item type recognition
    pub async fn get_library_items(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        parent_id: Option<&str>,
        collection_type: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<JellyfinItem>> {
        let clean_url = server_url.trim_end_matches('/');

        let mut query_params = vec![
            ("Recursive", "true".to_string()),
            ("Limit", limit.unwrap_or(500).to_string()),
            ("Fields", "Overview,Genres,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,PrimaryImageAspectRatio,UserData,AlbumArtist,DateCreated,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,ImageTags,ProviderIds".to_string()),
        ];

        if let Some(pid) = parent_id {
            let stripped = pid.replace('-', "");
            if stripped.len() == 32 && stripped.chars().all(|c| c.is_ascii_hexdigit()) {
                query_params.push(("ParentId", stripped));
            }
        }

        // Apply strict type classification depending on collection type
        match collection_type {
            Some("recently_added") => {
                query_params.push(("IncludeItemTypes", "Movie,Series".to_string()));
                query_params.push(("SortBy", "DateCreated".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("recently_added_movies") => {
                query_params.push(("IncludeItemTypes", "Movie".to_string()));
                query_params.push(("SortBy", "DateCreated".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("recently_added_shows") => {
                query_params.push(("IncludeItemTypes", "Series".to_string()));
                query_params.push(("SortBy", "DateCreated".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("tvshows") => {
                query_params.push(("IncludeItemTypes", "Series".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("movies") => {
                query_params.push(("IncludeItemTypes", "Movie".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("music") => {
                query_params.push(("IncludeItemTypes", "MusicAlbum".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("music_songs") | Some("songs") => {
                query_params.push(("IncludeItemTypes", "Audio".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("music_artists") | Some("artists") => {
                query_params.push(("IncludeItemTypes", "MusicArtist".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("collections") => {
                query_params.push(("IncludeItemTypes", "BoxSet".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("youtube") => {
                query_params.push(("IncludeItemTypes", "Movie,Video".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("playlists") => {
                query_params.push(("IncludeItemTypes", "Playlist".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            _ => {
                // Discover / All
                query_params.push(("IncludeItemTypes", "Movie,Series".to_string()));
                query_params.push(("SortBy", "DateCreated,SortName".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
        }

        let url = format!(
            "{}/Users/{}/Items",
            clean_url,
            crate::backend::normalizer::encode_path_segment(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .query(&query_params)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: JellyfinItemsResult = Self::send_json(resp, "Fetch library items").await?;

        Ok(res.items)
    }

    /// Fetch episodes for a given series
    pub async fn get_series_episodes(
        &self,
        server_url: &str,
        series_id: &str,
        user_id: &str,
        token: &str,
    ) -> Result<Vec<JellyfinItem>> {
        let url = format!(
            "{}/Shows/{}/Episodes?userId={}&Fields=Overview,Genres,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,PrimaryImageAspectRatio,UserData,DateCreated,PremiereDate,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,ImageTags,ProviderIds",
            server_url.trim_end_matches('/'),
            crate::backend::normalizer::encode_path_segment(series_id),
            urlencoding::encode(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: JellyfinItemsResult = Self::send_json(resp, "Fetch series episodes").await?;
        Ok(res.items)
    }

    /// Fetch preview episodes for a given series (JSON Value) to discover stream resolution, audio codec, etc.
    pub async fn get_series_episodes_preview(
        &self,
        server_url: &str,
        series_id: &str,
        user_id: &str,
        token: &str,
        limit: Option<u32>,
    ) -> Result<Vec<serde_json::Value>> {
        let lim = limit.unwrap_or(10);
        let url = format!(
            "{}/Shows/{}/Episodes?userId={}&Limit={}&Fields=Overview,Genres,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,PrimaryImageAspectRatio,UserData,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,ImageTags,ProviderIds",
            server_url.trim_end_matches('/'),
            crate::backend::normalizer::encode_path_segment(series_id),
            urlencoding::encode(user_id),
            lim
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: serde_json::Value = Self::send_json(resp, "Fetch series episodes preview").await?;
        let items = res["Items"].as_array().cloned().unwrap_or_default();
        Ok(items)
    }

    /// Mark an item (movie, series, season, episode) as played
    pub async fn mark_played(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/Users/{}/PlayedItems/{}",
            server_url.trim_end_matches('/'),
            user_id,
            item_id
        );
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to mark item played: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Mark an item (movie, series, season, episode) as unplayed
    pub async fn mark_unplayed(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/Users/{}/PlayedItems/{}",
            server_url.trim_end_matches('/'),
            user_id,
            item_id
        );
        let resp = self
            .client
            .delete(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to mark item unplayed: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Set where an item resumes for this user; 0 takes it off Continue Watching. Only the
    /// position is sent, so the watched state, play count and favorite stay as they are.
    /// Jellyfin 10.9 added this endpoint.
    pub async fn set_resume_position(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        position_ticks: i64,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/UserItems/{}/UserData?userId={}",
            normalize_server_url(server_url),
            crate::backend::normalizer::encode_path_segment(item_id),
            urlencoding::encode(user_id)
        );
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .headers(Self::auth_headers(server_url, Some(token)))
            .json(&serde_json::json!({ "PlaybackPositionTicks": position_ticks.max(0) }))
            .send_tracked()
            .await?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            anyhow::bail!(
                "the server can't change resume points (it needs Jellyfin 10.9 or later)"
            );
        }
        if !status.is_success() {
            anyhow::bail!("HTTP {status}");
        }
        Ok(())
    }

    /// Live TV channels with the programme each is showing now.
    pub async fn get_live_tv_channels(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<Vec<LiveTvChannel>> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/LiveTv/Channels?userId={}&addCurrentProgram=true&enableImages=true&enableImageTypes=Primary&enableUserData=false&sortBy=SortName&fields=PrimaryImageAspectRatio",
            clean,
            urlencoding::encode(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch Live TV channels: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        Ok(data["Items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| normalize_live_tv_channel(v, &clean))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Asks the server to tune a Live TV channel and returns where to play it. The server keeps
    /// the tuner open until a playback stop naming the stream (see `PlaybackReportMeta`).
    pub async fn open_live_stream(
        &self,
        server_url: &str,
        user_id: &str,
        channel_id: &str,
        token: &str,
    ) -> Result<LiveStreamInfo> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/Items/{}/PlaybackInfo?userId={}&autoOpenLiveStream=true",
            clean,
            crate::backend::normalizer::encode_path_segment(channel_id),
            urlencoding::encode(user_id)
        );
        // mpv plays nearly anything, so say so: the tuner's own stream is preferred and the
        // server only transcodes (to HLS) when it can't hand that out.
        let body = serde_json::json!({
            "UserId": user_id,
            "AutoOpenLiveStream": true,
            "EnableDirectPlay": true,
            "EnableDirectStream": true,
            "EnableTranscoding": true,
            "AllowVideoStreamCopy": true,
            "AllowAudioStreamCopy": true,
            "MaxStreamingBitrate": 200_000_000,
            "DeviceProfile": {
                "Name": "Jadua Media Client",
                "MaxStreamingBitrate": 200_000_000,
                "DirectPlayProfiles": [{ "Type": "Video" }, { "Type": "Audio" }],
                "TranscodingProfiles": [{
                    "Container": "ts", "Type": "Video", "Protocol": "hls", "Context": "Streaming",
                    "VideoCodec": "h264,hevc", "AudioCodec": "aac,ac3,eac3,mp3"
                }],
                "SubtitleProfiles": [
                    { "Format": "srt", "Method": "Embed" },
                    { "Format": "ass", "Method": "Embed" },
                    { "Format": "dvbsub", "Method": "Embed" }
                ]
            }
        });
        let resp = self
            .client
            .post(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .json(&body)
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!(
                "The server couldn't tune this channel (HTTP {})",
                resp.status()
            );
        }
        let data: serde_json::Value = resp.json().await?;
        if let Some(code) = data["ErrorCode"].as_str().filter(|c| !c.is_empty()) {
            anyhow::bail!("The server couldn't tune this channel ({code})");
        }
        live_stream_from_playback_info(&clean, channel_id, &data)
            .context("The server didn't return a stream for this channel")
    }

    /// Fetch full item details including MediaStreams, People, MediaSources
    pub async fn get_item_details(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        token: &str,
    ) -> Result<serde_json::Value> {
        self.get_item_details_if_exists(server_url, user_id, item_id, token)
            .await?
            .context("Jellyfin item no longer exists")
    }

    pub async fn get_item_details_if_exists(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        token: &str,
    ) -> Result<Option<serde_json::Value>> {
        let url = format!(
            "{}/Users/{}/Items/{}?Fields=Overview,Genres,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,PrimaryImageAspectRatio,UserData,AlbumArtist,DateCreated,PremiereDate,People,Studios,Taglines,Chapters,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,ImageTags,ProviderIds",
            server_url.trim_end_matches('/'),
            user_id,
            item_id
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND
            || resp.status() == reqwest::StatusCode::GONE
        {
            return Ok(None);
        }
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch item details: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        Ok(Some(data))
    }

    /// Stream the original item file for encrypted offline storage.
    pub async fn download_item(
        &self,
        server_url: &str,
        item_id: &str,
        token: &str,
    ) -> Result<reqwest::Response> {
        let url = format!(
            "{}/Items/{}/Download",
            server_url.trim_end_matches('/'),
            crate::backend::normalizer::encode_path_segment(item_id)
        );
        let response = self
            .download_client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !response.status().is_success() {
            anyhow::bail!("Download failed: HTTP {}", response.status());
        }
        Ok(response)
    }

    /// Fetch seasons for a show
    pub async fn get_show_seasons(
        &self,
        server_url: &str,
        user_id: &str,
        series_id: &str,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let url = format!(
            "{}/Shows/{}/Seasons?userId={}&Fields=Overview,PrimaryImageAspectRatio,UserData,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ImageTags",
            server_url.trim_end_matches('/'),
            series_id,
            user_id
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch show seasons: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        let items = data["Items"].as_array().cloned().unwrap_or_default();
        Ok(items)
    }

    /// Fetch episodes for a specific season
    pub async fn get_season_episodes(
        &self,
        server_url: &str,
        user_id: &str,
        series_id: &str,
        season_id: &str,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let url = format!(
            "{}/Shows/{}/Episodes?seasonId={}&userId={}&Fields=Overview,Genres,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,PrimaryImageAspectRatio,UserData,DateCreated,PremiereDate,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,ImageTags,ProviderIds",
            server_url.trim_end_matches('/'),
            series_id,
            season_id,
            user_id
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch season episodes: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        let items = data["Items"].as_array().cloned().unwrap_or_default();
        Ok(items)
    }

    /// Fetch music artists or album artists
    pub async fn get_music_artists(
        &self,
        server_url: &str,
        user_id: &str,
        parent_id: Option<&str>,
        is_album_artist: bool,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let endpoint = if is_album_artist {
            "Artists/AlbumArtists"
        } else {
            "Artists"
        };
        let mut query = vec![
            ("userId", user_id.to_string()),
            ("Recursive", "true".to_string()),
            (
                "Fields",
                "PrimaryImageAspectRatio,Genres,Overview".to_string(),
            ),
            ("SortBy", "SortName".to_string()),
            ("SortOrder", "Ascending".to_string()),
        ];
        if let Some(pid) = parent_id
            && !pid.is_empty()
        {
            query.push(("ParentId", pid.to_string()));
        }
        let url = format!("{}/{}", server_url.trim_end_matches('/'), endpoint);
        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(45))
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch music artists: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        let items = data["Items"].as_array().cloned().unwrap_or_default();
        Ok(items)
    }

    /// Toggle favorite status
    pub async fn set_favorite(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        is_favorite: bool,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/Users/{}/FavoriteItems/{}",
            server_url.trim_end_matches('/'),
            user_id,
            item_id
        );
        let resp = if is_favorite {
            self.client
                .post(&url)
                .headers(Self::auth_headers(server_url, Some(token)))
                .send_tracked()
                .await?
        } else {
            self.client
                .delete(&url)
                .headers(Self::auth_headers(server_url, Some(token)))
                .send_tracked()
                .await?
        };
        if !resp.status().is_success() {
            anyhow::bail!("Failed to toggle favorite: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Fetch local images for an item
    pub async fn get_item_images(
        &self,
        server_url: &str,
        item_id: &str,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let url = format!(
            "{}/Items/{}/Images",
            server_url.trim_end_matches('/'),
            item_id
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch item images: HTTP {}", resp.status());
        }
        let data: Vec<serde_json::Value> = resp.json().await?;
        Ok(data)
    }

    /// Fetch remote images (TheMovieDb / Fanart)
    pub async fn get_remote_images(
        &self,
        server_url: &str,
        item_id: &str,
        image_type: Option<&str>,
        include_all_languages: bool,
        provider_name: Option<&str>,
        token: &str,
    ) -> Result<RemoteImagesResponse> {
        // No `limit`: the server has already collected every provider result by
        // the time it pages, and the picker sorts the whole set by resolution or votes.
        let mut query = vec![(
            "includeAllLanguages",
            if include_all_languages {
                "true"
            } else {
                "false"
            }
            .to_string(),
        )];
        if let Some(t) = image_type {
            query.push(("type", t.to_string()));
        }
        if let Some(p) = provider_name
            && !p.is_empty()
            && p != "all"
        {
            query.push(("providerName", p.to_string()));
        }
        let url = format!(
            "{}/Items/{}/RemoteImages",
            server_url.trim_end_matches('/'),
            item_id
        );
        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(45))
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch remote images: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        let images = data["Images"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|img| {
                        let non_empty = |key: &str| {
                            img[key]
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                        };
                        Some(RemoteImageItem {
                            url: non_empty("Url")?,
                            provider_name: non_empty("ProviderName"),
                            thumbnail_url: non_empty("ThumbnailUrl"),
                            height: img["Height"].as_i64().and_then(|v| i32::try_from(v).ok()),
                            width: img["Width"].as_i64().and_then(|v| i32::try_from(v).ok()),
                            community_rating: img["CommunityRating"].as_f64().map(|v| v as f32),
                            vote_count: img["VoteCount"]
                                .as_i64()
                                .and_then(|v| i32::try_from(v).ok()),
                            rating_type: non_empty("RatingType"),
                            language: non_empty("Language"),
                            image_type: non_empty("Type").unwrap_or_else(|| "Primary".to_string()),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let total_record_count = data["TotalRecordCount"].as_i64().unwrap_or(0);
        let providers = data["Providers"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        Ok(RemoteImagesResponse {
            images,
            total_record_count,
            providers,
        })
    }

    /// Download and set remote image
    pub async fn download_remote_image(
        &self,
        server_url: &str,
        item_id: &str,
        image_type: &str,
        image_url: &str,
        provider_name: Option<&str>,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/Items/{}/RemoteImages/Download",
            server_url.trim_end_matches('/'),
            item_id
        );
        let mut query = vec![("Type", image_type), ("ImageUrl", image_url)];
        if let Some(p) = provider_name
            && !p.is_empty()
        {
            query.push(("ProviderName", p));
        }
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to download remote image: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Delete an image from an item
    pub async fn delete_item_image(
        &self,
        server_url: &str,
        item_id: &str,
        image_type: &str,
        index: Option<i32>,
        token: &str,
    ) -> Result<()> {
        let mut url = format!(
            "{}/Items/{}/Images/{}",
            server_url.trim_end_matches('/'),
            item_id,
            image_type
        );
        if let Some(idx) = index {
            url = format!("{}/{}", url, idx);
        }
        let resp = self
            .client
            .delete(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to delete image: HTTP {}", resp.status());
        }
        Ok(())
    }

    async fn post_playstate(
        &self,
        server_url: &str,
        endpoint: &str,
        body: &serde_json::Value,
        token: &str,
        op: &str,
    ) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}{}", clean, endpoint);
        let resp = self
            .client
            .post(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .json(body)
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            let snippet: String = err_body.chars().take(180).collect();
            anyhow::bail!("{} failed (HTTP {}): {}", op, status, snippet);
        }
        Ok(())
    }

    pub async fn syncplay_groups(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<SyncPlayGroupInfo>> {
        let clean = normalize_server_url(server_url);
        let url = format!("{clean}/SyncPlay/List");
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        Self::send_json(resp, "Get SyncPlay groups").await
    }

    pub async fn syncplay_server_time(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<SyncPlayServerTime> {
        let clean = normalize_server_url(server_url);
        let url = format!("{clean}/GetUtcTime");
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        Self::send_json(resp, "Synchronize SyncPlay clock").await
    }

    pub async fn syncplay_create_group(
        &self,
        server_url: &str,
        group_name: &str,
        token: &str,
    ) -> Result<SyncPlayGroupInfo> {
        let clean = normalize_server_url(server_url);
        let url = format!("{clean}/SyncPlay/New");
        let resp = self
            .client
            .post(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .json(&serde_json::json!({ "GroupName": group_name }))
            .send_tracked()
            .await?;
        Self::send_json(resp, "Create SyncPlay group").await
    }

    pub async fn syncplay_join_group(
        &self,
        server_url: &str,
        group_id: &str,
        token: &str,
    ) -> Result<()> {
        self.post_playstate(
            server_url,
            "/SyncPlay/Join",
            &serde_json::json!({ "GroupId": group_id }),
            token,
            "Join SyncPlay group",
        )
        .await
    }

    pub async fn syncplay_leave_group(&self, server_url: &str, token: &str) -> Result<()> {
        self.post_playstate(
            server_url,
            "/SyncPlay/Leave",
            &serde_json::json!({}),
            token,
            "Leave SyncPlay group",
        )
        .await
    }

    pub async fn syncplay_set_queue(
        &self,
        server_url: &str,
        item_ids: &[String],
        playing_item_position: usize,
        start_position_ticks: i64,
        token: &str,
    ) -> Result<()> {
        self.post_playstate(
            server_url,
            "/SyncPlay/SetNewQueue",
            &serde_json::json!({
                "PlayingQueue": item_ids,
                "PlayingItemPosition": playing_item_position,
                "StartPositionTicks": start_position_ticks.max(0),
            }),
            token,
            "Set SyncPlay queue",
        )
        .await
    }

    pub async fn syncplay_playback_command(
        &self,
        server_url: &str,
        command: &str,
        position_ticks: Option<i64>,
        token: &str,
    ) -> Result<()> {
        let (endpoint, body) = match command {
            "Pause" => ("/SyncPlay/Pause", serde_json::json!({})),
            "Unpause" => ("/SyncPlay/Unpause", serde_json::json!({})),
            "Stop" => ("/SyncPlay/Stop", serde_json::json!({})),
            "Seek" => (
                "/SyncPlay/Seek",
                serde_json::json!({ "PositionTicks": position_ticks.unwrap_or_default().max(0) }),
            ),
            _ => anyhow::bail!("Unsupported SyncPlay command"),
        };
        self.post_playstate(server_url, endpoint, &body, token, "Send SyncPlay command")
            .await
    }

    pub async fn syncplay_playback_status(
        &self,
        server_url: &str,
        buffering: bool,
        position_ticks: i64,
        is_playing: bool,
        playlist_item_id: &str,
        server_time_offset_ms: i64,
        token: &str,
    ) -> Result<()> {
        let endpoint = if buffering {
            "/SyncPlay/Buffering"
        } else {
            "/SyncPlay/Ready"
        };
        let body = serde_json::json!({
            "When": (chrono::Utc::now() + chrono::Duration::milliseconds(server_time_offset_ms))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "PositionTicks": position_ticks.max(0),
            "IsPlaying": is_playing,
            "PlaylistItemId": playlist_item_id,
        });
        self.post_playstate(
            server_url,
            endpoint,
            &body,
            token,
            "Report SyncPlay playback status",
        )
        .await
    }

    fn base_playstate_json(
        meta: &PlaybackReportMeta,
        position_ticks: i64,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert(
            "ItemId".into(),
            serde_json::Value::String(meta.item_id.clone()),
        );
        map.insert(
            "PlaySessionId".into(),
            serde_json::Value::String(meta.play_session_id.clone()),
        );
        if let Some(src_id) = meta.media_source_id.as_deref() {
            map.insert(
                "MediaSourceId".into(),
                serde_json::Value::String(src_id.to_string()),
            );
        }
        if let Some(ls) = meta.live_stream_id.as_deref() {
            map.insert(
                "LiveStreamId".into(),
                serde_json::Value::String(ls.to_string()),
            );
        }
        map.insert(
            "PositionTicks".into(),
            serde_json::Value::Number(serde_json::Number::from(position_ticks.max(0))),
        );
        map
    }

    /// Report playback started
    pub async fn report_playback_start(
        &self,
        server_url: &str,
        meta: &PlaybackReportMeta,
        position_ticks: i64,
        is_paused: bool,
        volume: f64,
        is_muted: bool,
        token: &str,
    ) -> Result<()> {
        let mut map = Self::base_playstate_json(meta, position_ticks);
        map.insert("CanSeek".into(), serde_json::Value::Bool(true));
        map.insert("IsPaused".into(), serde_json::Value::Bool(is_paused));
        map.insert("IsMuted".into(), serde_json::Value::Bool(is_muted));
        map.insert(
            "VolumeLevel".into(),
            serde_json::Value::from(volume.clamp(0.0, 150.0).round() as i64),
        );
        map.insert(
            "PlayMethod".into(),
            serde_json::Value::String("DirectPlay".into()),
        );
        self.post_playstate(
            server_url,
            "/Sessions/Playing",
            &serde_json::Value::Object(map),
            token,
            "Report playback start",
        )
        .await
    }

    /// Advertise this client as a remote-playback target after its session WebSocket is open.
    pub async fn register_remote_control_capabilities(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}/Sessions/Capabilities/Full", clean);
        let body = serde_json::json!({
            "PlayableMediaTypes": ["Video", "Audio"],
            "SupportedCommands": [
                "Play",
                "Playstate",
                "SetVolume",
                "Mute",
                "Unmute",
                "ToggleMute",
                "SetSubtitleStreamIndex"
            ],
            "SupportsMediaControl": true,
            "SupportsPersistentIdentifier": true
        });
        let response = self
            .client
            .post(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .json(&body)
            .send_tracked()
            .await?;
        if !response.status().is_success() {
            anyhow::bail!(
                "Failed to register remote playback capabilities: HTTP {}",
                response.status()
            );
        }
        crate::http::note_server_reachable();
        Ok(())
    }

    /// Report playback progress
    pub async fn report_playback_progress(
        &self,
        server_url: &str,
        meta: &PlaybackReportMeta,
        position_ticks: i64,
        is_paused: bool,
        event_name: &str,
        volume: f64,
        is_muted: bool,
        token: &str,
    ) -> Result<()> {
        let mut map = Self::base_playstate_json(meta, position_ticks);
        map.insert("CanSeek".into(), serde_json::Value::Bool(true));
        map.insert("IsPaused".into(), serde_json::Value::Bool(is_paused));
        map.insert("IsMuted".into(), serde_json::Value::Bool(is_muted));
        map.insert(
            "VolumeLevel".into(),
            serde_json::Value::from(volume.clamp(0.0, 150.0).round() as i64),
        );
        map.insert(
            "PlayMethod".into(),
            serde_json::Value::String("DirectPlay".into()),
        );
        map.insert(
            "EventName".into(),
            serde_json::Value::String(event_name.to_string()),
        );
        self.post_playstate(
            server_url,
            "/Sessions/Playing/Progress",
            &serde_json::Value::Object(map),
            token,
            "Report playback progress",
        )
        .await
    }

    /// Report playback stopped
    pub async fn report_playback_stopped(
        &self,
        server_url: &str,
        meta: &PlaybackReportMeta,
        position_ticks: i64,
        token: &str,
    ) -> Result<()> {
        let mut map = Self::base_playstate_json(meta, position_ticks);
        map.insert("Failed".into(), serde_json::Value::Bool(false));
        self.post_playstate(
            server_url,
            "/Sessions/Playing/Stopped",
            &serde_json::Value::Object(map),
            token,
            "Report playback stopped",
        )
        .await
    }

    /// Fetch connected sessions on the server (including idle connected clients whose tokens remain active)
    pub async fn get_server_sessions(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}/Sessions", clean);
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch server sessions: HTTP {}", resp.status());
        }
        let data: Vec<serde_json::Value> = resp.json().await?;
        Ok(data)
    }

    /// Fetch scheduled tasks
    pub async fn get_scheduled_tasks(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let url = format!("{}/ScheduledTasks", server_url.trim_end_matches('/'));
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch scheduled tasks: HTTP {}", resp.status());
        }
        let data: Vec<serde_json::Value> = resp.json().await?;
        Ok(data)
    }

    /// Start a scheduled task
    pub async fn start_scheduled_task(
        &self,
        server_url: &str,
        task_id: &str,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/ScheduledTasks/Running/{}",
            server_url.trim_end_matches('/'),
            task_id
        );
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to start scheduled task: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Stop a scheduled task
    pub async fn stop_scheduled_task(
        &self,
        server_url: &str,
        task_id: &str,
        token: &str,
    ) -> Result<()> {
        let url = format!(
            "{}/ScheduledTasks/Running/{}",
            server_url.trim_end_matches('/'),
            task_id
        );
        let resp = self
            .client
            .delete(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to stop scheduled task: HTTP {}", resp.status());
        }
        Ok(())
    }

    /// Fetch activity logs
    pub async fn get_activity_logs(
        &self,
        server_url: &str,
        limit: u32,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let url = format!(
            "{}/System/ActivityLog/Entries",
            server_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .get(&url)
            .query(&[("Limit", limit.to_string())])
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch activity logs: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        let items = data["Items"].as_array().cloned().unwrap_or_default();
        Ok(items)
    }

    /// Fetch server system information
    pub async fn get_system_info(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<serde_json::Value> {
        let url = format!("{}/System/Info", server_url.trim_end_matches('/'));
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch system info: HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        Ok(data)
    }

    /// Fetch virtual folders
    pub async fn get_virtual_folders(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let url = format!(
            "{}/Library/VirtualFolders",
            server_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to fetch virtual folders: HTTP {}", resp.status());
        }
        let data: Vec<serde_json::Value> = resp.json().await?;
        Ok(data)
    }

    /// Trigger metadata refresh (searches/replaces metadata & pulls missing images cleanly).
    pub async fn refresh_metadata(
        &self,
        server_url: &str,
        item_id: &str,
        token: &str,
    ) -> Result<()> {
        self.send_refresh_metadata_request(
            server_url,
            item_id,
            "FullRefresh",
            "FullRefresh",
            true,
            false,
            token,
        )
        .await
    }

    /// Trigger library refresh scan
    pub async fn refresh_library(&self, server_url: &str, token: &str) -> Result<()> {
        let url = format!("{}/Library/Refresh", server_url.trim_end_matches('/'));
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Failed to refresh library: HTTP {}", resp.status());
        }
        Ok(())
    }

    const RICH_FIELDS: &'static str = "Overview,Genres,MediaStreams,MediaSources,ProductionLocations,OriginalTitle,CommunityRating,OfficialRating,PrimaryImageAspectRatio,UserData,Album,AlbumId,Artists,AlbumArtist,ChildCount,DateCreated,BackdropImageTags,ParentBackdropItemId,ParentBackdropImageTags,ParentLogoItemId,ParentLogoImageTag,ParentThumbItemId,ParentThumbImageTag,SeriesThumbImageTag,ImageTags,ProviderIds";

    /// Normalized Continue Watching / Resume items
    pub async fn fetch_continue_watching(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/Users/{}/Items/Resume?Limit=16&MediaTypes=Video&Fields={}",
            clean,
            crate::backend::normalizer::encode_path_segment(user_id),
            Self::RICH_FIELDS
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: serde_json::Value = Self::send_json(resp, "Fetch resume media").await?;
        let items = res["Items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|v| normalize_jellyfin_item(v, &clean))
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    /// Home asks for all shows. Play on a series asks only for that show's
    /// next episode, even when it is far down the account's Next Up list.
    pub async fn fetch_next_up(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        limit: usize,
        series_id: Option<&str>,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let mut url = format!(
            "{}/Shows/NextUp?userId={}&Limit={}&Fields={}",
            clean,
            urlencoding::encode(user_id),
            limit,
            Self::RICH_FIELDS
        );
        if let Some(series) = series_id {
            url.push_str("&seriesId=");
            url.push_str(&urlencoding::encode(series));
        }
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: serde_json::Value = Self::send_json(resp, "Fetch next up media").await?;
        let items = res["Items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|v| normalize_jellyfin_item(v, &clean))
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    /// Page size used when walking a library with `StartIndex`.
    const LIBRARY_PAGE_SIZE: usize = 500;
    /// Safety ceiling for "fetch everything" library walks.
    const LIBRARY_MAX_ITEMS: usize = 100_000;

    /// Normalized library items (full JSON normalization so ratings/codecs/metadata aren't stripped).
    ///
    /// `limit: None` fetches the whole library, paging with `StartIndex` until the server's
    /// `TotalRecordCount` is reached; `Some(n)` returns at most `n` items (also paged when large).
    pub async fn fetch_library_media(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        parent_id: Option<&str>,
        collection_type: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let mut query_params = vec![
            ("Recursive", "true".to_string()),
            ("Fields", Self::RICH_FIELDS.to_string()),
        ];

        if let Some(pid) = parent_id {
            let stripped = pid.replace('-', "");
            if stripped.len() == 32 && stripped.chars().all(|c| c.is_ascii_hexdigit()) {
                query_params.push(("ParentId", stripped));
            }
        }

        match collection_type {
            Some("recently_added") => {
                query_params.push(("IncludeItemTypes", "Movie,Series".to_string()));
                query_params.push(("SortBy", "DateCreated".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("recently_added_movies") => {
                query_params.push(("IncludeItemTypes", "Movie".to_string()));
                query_params.push(("SortBy", "DateCreated".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("recently_added_shows") => {
                query_params.push(("IncludeItemTypes", "Series".to_string()));
                query_params.push(("SortBy", "DateCreated".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("tvshows") => {
                query_params.push(("IncludeItemTypes", "Series".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("movies") => {
                query_params.push(("IncludeItemTypes", "Movie".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("music") | Some("music_albums") => {
                query_params.push(("IncludeItemTypes", "MusicAlbum".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("music_songs") | Some("songs") => {
                query_params.push(("IncludeItemTypes", "Audio".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("collections") | Some("boxsets") => {
                query_params.push(("IncludeItemTypes", "BoxSet,Movie,Series".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("homevideos") => {
                query_params.push(("IncludeItemTypes", "Video,Movie,MusicVideo".to_string()));
                query_params.push(("SortBy", "DateCreated,SortName".to_string()));
                query_params.push(("SortOrder", "Descending".to_string()));
            }
            Some("musicvideos") => {
                query_params.push(("IncludeItemTypes", "MusicVideo,Video".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("youtube") => {
                query_params.push(("IncludeItemTypes", "Movie,Video".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            Some("playlists") => {
                query_params.push(("IncludeItemTypes", "Playlist".to_string()));
                query_params.push(("SortBy", "SortName".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
            _ => {
                query_params.push((
                    "IncludeItemTypes",
                    "Movie,Series,Video,MusicVideo,BoxSet,MusicAlbum".to_string(),
                ));
                query_params.push(("SortBy", "SortName,DateCreated".to_string()));
                query_params.push(("SortOrder", "Ascending".to_string()));
            }
        }

        let url = format!(
            "{}/Users/{}/Items",
            clean,
            crate::backend::normalizer::encode_path_segment(user_id)
        );
        let wanted = limit.map_or(Self::LIBRARY_MAX_ITEMS, |n| {
            (n as usize).min(Self::LIBRARY_MAX_ITEMS)
        });
        let mut items: Vec<MediaItem> = Vec::new();
        while items.len() < wanted {
            let page_limit = (wanted - items.len()).min(Self::LIBRARY_PAGE_SIZE);
            let mut page_params = query_params.clone();
            page_params.push(("StartIndex", items.len().to_string()));
            page_params.push(("Limit", page_limit.to_string()));
            let resp = self
                .client
                .get(&url)
                .query(&page_params)
                .headers(Self::auth_headers(server_url, Some(token)))
                .send_tracked()
                .await?;
            let res: serde_json::Value = Self::send_json(resp, "Fetch library media").await?;
            let page = res["Items"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let page_len = page.len();
            items.extend(page.iter().map(|v| normalize_jellyfin_item(v, &clean)));
            let total = res["TotalRecordCount"].as_u64().map(|t| t as usize);
            if !library_page_has_more(items.len(), page_len, page_limit, total, wanted) {
                if let Some(t) = total.filter(|&t| limit.is_none() && t > items.len()) {
                    log::warn!(
                        "Library {:?} truncated at {} of {} items",
                        collection_type,
                        items.len(),
                        t
                    );
                }
                break;
            }
        }
        Ok(items)
    }

    /// Fetch latest items in a library
    pub async fn fetch_latest_media(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        parent_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let mut query = vec![
            ("Limit", limit.to_string()),
            ("Fields", Self::RICH_FIELDS.to_string()),
        ];
        if let Some(pid) = parent_id
            && !pid.is_empty()
        {
            query.push(("ParentId", pid.to_string()));
        }
        let url = format!("{}/Users/{}/Items/Latest", clean, user_id);
        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(45))
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Latest items HTTP {}", resp.status());
        }
        let arr: Vec<serde_json::Value> = resp.json().await?;
        Ok(arr
            .iter()
            .map(|v| normalize_jellyfin_item(v, &clean))
            .collect())
    }

    async fn query_user_items(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        extra_params: &[(&str, &str)],
        limit: u32,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let limit_str = limit.to_string();
        let mut query: Vec<(&str, &str)> = vec![
            ("Recursive", "true"),
            ("Limit", &limit_str),
            ("Fields", Self::RICH_FIELDS),
            ("SortBy", "ParentIndexNumber,IndexNumber,SortName"),
            ("SortOrder", "Ascending"),
        ];
        for &(k, v) in extra_params {
            if !v.is_empty() {
                query.push((k, v));
            }
        }
        let url = format!(
            "{}/Users/{}/Items",
            clean,
            crate::backend::normalizer::encode_path_segment(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: serde_json::Value = Self::send_json(resp, "Fetch child items").await?;
        Ok(res["Items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|v| normalize_jellyfin_item(v, &clean))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The movies and shows `person` worked on, newest first. On the server the person came from,
    /// pass their id; other servers know them by name only.
    pub async fn fetch_person_filmography(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        person: PersonFilter<'_>,
        limit: u32,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let limit_str = limit.to_string();
        let mut query: Vec<(&str, &str)> = vec![
            ("Recursive", "true"),
            ("IncludeItemTypes", "Movie,Series"),
            ("Limit", &limit_str),
            ("Fields", Self::RICH_FIELDS),
            ("SortBy", "ProductionYear,PremiereDate,SortName"),
            ("SortOrder", "Descending,Descending,Ascending"),
        ];
        match person {
            PersonFilter::Id(id) => query.push(("PersonIds", id)),
            PersonFilter::Name(name) => query.push(("Person", name)),
        }
        let url = format!(
            "{}/Users/{}/Items",
            clean,
            crate::backend::normalizer::encode_path_segment(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(45))
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let res: serde_json::Value = Self::send_json(resp, "Fetch filmography").await?;
        Ok(res["Items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|v| normalize_jellyfin_item(v, &clean))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Fetch items belonging to a parent (e.g. album songs, playlist tracks, boxset items, artist albums)
    pub async fn fetch_child_items(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        parent_id: Option<&str>,
        artist_ids: Option<&str>,
        genres: Option<&str>,
        include_item_types: Option<&str>,
        limit: u32,
    ) -> Result<Vec<MediaItem>> {
        let mut extra: Vec<(&str, &str)> = Vec::new();
        if let Some(pid) = parent_id.filter(|s| !s.is_empty()) {
            extra.push(("ParentId", pid));
        }
        if let Some(aid) = artist_ids.filter(|s| !s.is_empty()) {
            extra.push(("ArtistIds", aid));
        }
        if let Some(g) = genres.filter(|s| !s.is_empty()) {
            extra.push(("Genres", g));
        }
        if let Some(t) = include_item_types.filter(|s| !s.is_empty()) {
            extra.push(("IncludeItemTypes", t));
        }
        self.query_user_items(server_url, user_id, token, &extra, limit)
            .await
    }

    /// Fetch tracks for an album, playlist, collection, or audio suggestion reliably.
    ///
    /// Jellyfin `MusicAlbum` entries often link tracks via `AlbumId` (`AlbumIds`) rather than
    /// folder hierarchy (`ParentId`), especially with multi-disc folders or merged metadata tags.
    pub async fn fetch_container_tracks(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        container: &MediaItem,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let kind = container
            .media_type
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();

        if kind == "audio" {
            if let Some(aid) = container.album_id.as_deref().filter(|s| !s.is_empty()) {
                let mut tracks = self
                    .query_user_items(
                        server_url,
                        user_id,
                        token,
                        &[("AlbumIds", aid), ("IncludeItemTypes", "Audio")],
                        1000,
                    )
                    .await
                    .unwrap_or_default();
                if !tracks.is_empty() {
                    sort_music_tracks(&mut tracks);
                    return Ok(tracks);
                }
            }
            return Ok(vec![container.clone()]);
        }

        if kind == "playlist" {
            let url = format!(
                "{}/Playlists/{}/Items",
                clean,
                crate::backend::normalizer::encode_path_segment(&container.id)
            );
            if let Ok(resp) = self
                .client
                .get(&url)
                .query(&[
                    ("userId", user_id),
                    ("Fields", Self::RICH_FIELDS),
                    ("Limit", "500"),
                ])
                .headers(Self::auth_headers(server_url, Some(token)))
                .send_tracked()
                .await
                && let Ok(res) =
                    Self::send_json::<serde_json::Value>(resp, "Fetch playlist items").await
            {
                let items: Vec<MediaItem> = res["Items"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .map(|v| normalize_jellyfin_item(v, &clean))
                            .collect()
                    })
                    .unwrap_or_default();
                if !items.is_empty() {
                    return Ok(items);
                }
            }
            let fallback = self
                .query_user_items(
                    server_url,
                    user_id,
                    token,
                    &[("ParentId", &container.id)],
                    500,
                )
                .await?;
            return Ok(fallback);
        }

        if kind == "boxset" {
            let direct = self
                .query_user_items(
                    server_url,
                    user_id,
                    token,
                    &[("ParentId", &container.id), ("IncludeItemTypes", "Audio")],
                    500,
                )
                .await
                .unwrap_or_default();
            if !direct.is_empty() {
                return Ok(direct);
            }
            let children = self
                .query_user_items(
                    server_url,
                    user_id,
                    token,
                    &[("ParentId", &container.id)],
                    500,
                )
                .await?;
            let mut tracks: Vec<MediaItem> = children
                .iter()
                .filter(|c| is_playable_music_child(c))
                .cloned()
                .collect();
            for alb in children
                .iter()
                .filter(|c| {
                    c.media_type
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("MusicAlbum"))
                })
                .take(12)
            {
                if let Ok(mut alb_tracks) = self
                    .query_user_items(
                        server_url,
                        user_id,
                        token,
                        &[("AlbumIds", &alb.id), ("IncludeItemTypes", "Audio")],
                        500,
                    )
                    .await
                {
                    sort_music_tracks(&mut alb_tracks);
                    tracks.extend(alb_tracks);
                }
            }
            return Ok(tracks);
        }

        // Standard album path: try AlbumIds first, then ParentId, then relaxed ParentId, then SearchTerm.
        let mut tracks = self
            .query_user_items(
                server_url,
                user_id,
                token,
                &[("AlbumIds", &container.id), ("IncludeItemTypes", "Audio")],
                1000,
            )
            .await
            .unwrap_or_default();

        if tracks.is_empty() {
            tracks = self
                .query_user_items(
                    server_url,
                    user_id,
                    token,
                    &[("ParentId", &container.id), ("IncludeItemTypes", "Audio")],
                    1000,
                )
                .await
                .unwrap_or_default();
        }

        if tracks.is_empty() {
            let relaxed = self
                .query_user_items(
                    server_url,
                    user_id,
                    token,
                    &[("ParentId", &container.id)],
                    1000,
                )
                .await
                .unwrap_or_default();
            tracks = relaxed
                .into_iter()
                .filter(is_playable_music_child)
                .collect();
        }

        if tracks.is_empty()
            && !container.title.trim().is_empty()
            && let Ok(candidates) = self
                .query_user_items(
                    server_url,
                    user_id,
                    token,
                    &[
                        ("SearchTerm", container.title.trim()),
                        ("IncludeItemTypes", "Audio"),
                    ],
                    300,
                )
                .await
        {
            tracks = candidates
                .into_iter()
                .filter(|t| track_matches_album(t, container))
                .collect();
        }

        sort_music_tracks(&mut tracks);
        Ok(tracks)
    }

    /// Fetch tracks for a music artist or album artist with `AlbumArtistIds` / `ParentId` fallbacks.
    pub async fn fetch_artist_tracks(
        &self,
        server_url: &str,
        user_id: &str,
        token: &str,
        artist_id: &str,
        artist_name: &str,
        library: &str,
    ) -> Result<Vec<MediaItem>> {
        let mut tracks = Vec::new();
        for field in ["ArtistIds", "AlbumArtistIds", "SearchTerm"] {
            if field == "SearchTerm" && artist_name.trim().is_empty() {
                continue;
            }
            let value = if field == "SearchTerm" {
                artist_name.trim()
            } else {
                artist_id
            };
            let query = [
                (field, value),
                ("IncludeItemTypes", "Audio"),
                ("ParentId", library),
            ];
            tracks = self
                .query_user_items(server_url, user_id, token, &query, 500)
                .await
                .unwrap_or_default();
            if field == "SearchTerm" {
                tracks.retain(|t| track_matches_artist(t, artist_name));
            }
            if !tracks.is_empty() {
                break;
            }
        }
        Ok(tracks)
    }

    /// Fetch normalized music artists / album artists
    pub async fn fetch_music_artists_typed(
        &self,
        server_url: &str,
        user_id: &str,
        parent_id: Option<&str>,
        is_album_artist: bool,
        token: &str,
    ) -> Result<Vec<MusicArtist>> {
        let clean = normalize_server_url(server_url);
        let raw = self
            .get_music_artists(&clean, user_id, parent_id, is_album_artist, token)
            .await?;
        let artists = raw
            .into_iter()
            .map(|v| {
                let id = v["Id"].as_str().unwrap_or_default().to_string();
                let name = v["Name"].as_str().unwrap_or("Unknown Artist").to_string();
                let tag = v["ImageTags"]["Primary"].as_str().map(|s| s.to_string());
                let poster_url = Some(build_image_url(
                    &clean,
                    &id,
                    "Primary",
                    tag.as_deref(),
                    Some(600),
                    Some(90),
                ));
                let btag = v["BackdropImageTags"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|x| x.as_str());
                let backdrop_url = Some(build_image_url(
                    &clean,
                    &id,
                    "Backdrop/0",
                    btag,
                    Some(1280),
                    Some(85),
                ));
                let genres = v["Genres"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                MusicArtist {
                    id,
                    name,
                    overview: v["Overview"].as_str().map(|s| s.to_string()),
                    genres,
                    primary_image_tag: tag,
                    backdrop_image_tags: None,
                    poster_url,
                    backdrop_url,
                    albums_count: v["AlbumCount"].as_u64().map(|n| n as u32),
                    origin_server_id: None,
                    origin_server_name: None,
                    merged_origins: Vec::new(),
                }
            })
            .collect();
        Ok(artists)
    }

    /// Fetch music genres
    pub async fn fetch_music_genres(
        &self,
        server_url: &str,
        user_id: &str,
        parent_id: Option<&str>,
        token: &str,
    ) -> Result<Vec<MusicGenreItem>> {
        let clean = normalize_server_url(server_url);
        let mut query = vec![
            ("userId", user_id.to_string()),
            ("Recursive", "true".to_string()),
        ];
        if let Some(pid) = parent_id
            && !pid.is_empty()
        {
            query.push(("ParentId", pid.to_string()));
        }
        let url = format!("{}/MusicGenres", clean);
        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(45))
            .query(&query)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("Music genres HTTP {}", resp.status());
        }
        let data: serde_json::Value = resp.json().await?;
        let items = data["Items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|g| MusicGenreItem {
                        id: g["Id"].as_str().unwrap_or_default().to_string(),
                        name: g["Name"].as_str().unwrap_or("Genre").to_string(),
                        album_count: g["AlbumCount"].as_i64().map(|n| n as i32),
                        song_count: g["SongCount"].as_i64().map(|n| n as i32),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    /// Fetch full typed item details including series episode preview resolution/codec aggregation
    pub async fn fetch_typed_item_details(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        token: &str,
    ) -> Result<MediaItem> {
        let clean = normalize_server_url(server_url);
        let raw = self
            .get_item_details(&clean, user_id, item_id, token)
            .await?;
        let mut details = normalize_jellyfin_item(&raw, &clean);

        let is_series = details
            .media_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Series"))
            .unwrap_or(false);
        if is_series
            && let Ok(eps) = self
                .get_series_episodes_preview(&clean, item_id, user_id, token, Some(10))
                .await
        {
            let mut best_res = String::new();
            let mut best_rank = -1;
            let mut picked_audio = None;
            let mut run_sum: i64 = 0;
            let mut run_count: i64 = 0;

            for ep_raw in &eps {
                let ep = normalize_jellyfin_item(ep_raw, &clean);
                let r = resolution_rank(&ep.resolution);
                if r > best_rank {
                    best_rank = r;
                    best_res = ep.resolution.clone();
                }
                if picked_audio.is_none()
                    && !ep.audio_codec.is_empty()
                    && ep.audio_codec != "AAC Stereo"
                {
                    picked_audio = Some(ep.audio_codec.clone());
                }
                if let Some(secs) = ep.total_duration_seconds
                    && secs > 0
                {
                    run_sum += secs;
                    run_count += 1;
                }
            }
            if !best_res.is_empty() {
                details.resolution = best_res;
            }
            if let Some(aud) = picked_audio {
                details.audio_codec = aud;
            }
            if run_count > 0 && details.total_duration_seconds.unwrap_or(0) == 0 {
                let avg_secs = run_sum / run_count;
                details.total_duration_seconds = Some(avg_secs);
                details.duration_minutes = avg_secs / 60;
            }
        }
        Ok(details)
    }

    pub async fn fetch_typed_show_seasons(
        &self,
        server_url: &str,
        user_id: &str,
        series_id: &str,
        token: &str,
    ) -> Result<Vec<SeasonItem>> {
        let clean = normalize_server_url(server_url);
        let raw = self
            .get_show_seasons(&clean, user_id, series_id, token)
            .await?;
        Ok(raw
            .iter()
            .map(|s| normalize_season_item(s, &clean))
            .collect())
    }

    pub async fn fetch_typed_season_episodes(
        &self,
        server_url: &str,
        user_id: &str,
        series_id: &str,
        season_id: &str,
        token: &str,
    ) -> Result<Vec<MediaItem>> {
        let clean = normalize_server_url(server_url);
        let raw = self
            .get_season_episodes(&clean, user_id, series_id, season_id, token)
            .await?;
        Ok(raw
            .iter()
            .map(|ep| normalize_jellyfin_item(ep, &clean))
            .collect())
    }

    /// Fetch an item's skippable segments (intro, credits, recap...). Jellyfin 10.10+ serves them
    /// at `/MediaSegments/{itemId}`, which is how segment plugins such as Intro Skipper reach
    /// clients. Older servers lack the route (404), which reads as "no segments".
    pub async fn fetch_media_segments(
        &self,
        server_url: &str,
        item_id: &str,
        token: &str,
    ) -> Result<Vec<MediaSegment>> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/MediaSegments/{}",
            clean,
            crate::backend::normalizer::encode_path_segment(item_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        let data: serde_json::Value = Self::send_json(resp, "Loading media segments").await?;
        Ok(super::models::parse_media_segments(&data))
    }

    /// The trickplay frames generated for `source_id` (the version being played) of `item_id`,
    /// at the resolution closest to `target_width`. `None` when the server made none for it,
    /// including servers older than Jellyfin 10.9, which ignore the field.
    pub async fn fetch_trickplay_info(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        source_id: Option<&str>,
        target_width: u32,
        token: &str,
    ) -> Result<Option<super::models::TrickplayInfo>> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/Items?ids={}&userId={}&Fields=Trickplay&enableImages=false&enableUserData=false",
            clean,
            urlencoding::encode(item_id),
            urlencoding::encode(user_id)
        );
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        let data: serde_json::Value = Self::send_json(resp, "Loading trickplay info").await?;
        let item = data["Items"]
            .as_array()
            .and_then(|items| items.iter().find(|it| it["Id"].as_str() == Some(item_id)));
        Ok(item.and_then(|it| super::models::parse_trickplay(it, source_id, target_width)))
    }

    /// One trickplay sheet of `item_id` at `width`: a JPEG grid of frames.
    pub async fn fetch_trickplay_sheet(
        &self,
        server_url: &str,
        item_id: &str,
        source_id: Option<&str>,
        width: u32,
        index: u32,
        token: &str,
    ) -> Result<Vec<u8>> {
        /// Jellyfin's 10 × 10 sheets of 320-pixel frames are about 1 MB.
        const MAX_SHEET_BYTES: usize = 32 * 1024 * 1024;
        let clean = normalize_server_url(server_url);
        let mut url = format!(
            "{}/Videos/{}/Trickplay/{}/{}.jpg",
            clean,
            crate::backend::normalizer::encode_path_segment(item_id),
            width,
            index
        );
        if let Some(source) = source_id {
            url.push_str("?MediaSourceId=");
            url.push_str(&urlencoding::encode(source));
        }
        let mut resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(&clean, Some(token)))
            .send_tracked()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            anyhow::bail!("Loading trickplay sheet {} failed (HTTP {})", index, status);
        }
        let declared = resp.content_length().unwrap_or(0);
        if declared > MAX_SHEET_BYTES as u64 {
            anyhow::bail!("Trickplay sheet {} is too large", index);
        }
        // Read in chunks so the limit also holds for a body sent without a length.
        let mut body = Vec::with_capacity(declared as usize);
        while let Some(chunk) = resp.chunk().await? {
            if body.len() + chunk.len() > MAX_SHEET_BYTES {
                anyhow::bail!("Trickplay sheet {} is too large", index);
            }
            body.extend_from_slice(&chunk);
        }
        crate::http::note_server_reachable();
        Ok(body)
    }

    pub async fn fetch_typed_item_images(
        &self,
        server_url: &str,
        item_id: &str,
        token: &str,
    ) -> Result<Vec<LocalImageItem>> {
        let raw = self.get_item_images(server_url, item_id, token).await?;
        Ok(raw
            .into_iter()
            .map(|v| LocalImageItem {
                image_type: v["ImageType"].as_str().unwrap_or("Primary").to_string(),
                image_index: v["ImageIndex"].as_i64().map(|n| n as i32),
                width: v["Width"].as_i64().map(|n| n as i32),
                height: v["Height"].as_i64().map(|n| n as i32),
                size: v["Size"].as_i64(),
            })
            .collect())
    }

    pub async fn fetch_typed_server_sessions(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<ServerSessionInfo>> {
        let clean = normalize_server_url(server_url);
        let raw = self.get_server_sessions(&clean, token).await?;
        let mut sessions: Vec<ServerSessionInfo> = raw
            .into_iter()
            .map(|v| {
                let now_playing = if v["NowPlayingItem"].is_object() {
                    Some(normalize_jellyfin_item(&v["NowPlayingItem"], &clean))
                } else {
                    None
                };
                let play_state = if v["PlayState"].is_object() {
                    Some(ServerPlayState {
                        position_ticks: v["PlayState"]["PositionTicks"].as_i64(),
                        can_seek: v["PlayState"]["CanSeek"].as_bool(),
                        is_paused: v["PlayState"]["IsPaused"].as_bool(),
                        is_muted: v["PlayState"]["IsMuted"].as_bool(),
                        volume_level: v["PlayState"]["VolumeLevel"].as_i64().map(|x| x as i32),
                        play_method: v["PlayState"]["PlayMethod"].as_str().map(|s| s.to_string()),
                    })
                } else {
                    None
                };
                let transcoding_info = if v["TranscodingInfo"].is_object() {
                    let ti = &v["TranscodingInfo"];
                    Some(TranscodingInfo {
                        bitrate: ti["Bitrate"].as_i64(),
                        completion_percentage: ti["CompletionPercentage"]
                            .as_f64()
                            .map(|x| x as f32),
                        width: ti["Width"].as_i64().map(|x| x as i32),
                        height: ti["Height"].as_i64().map(|x| x as i32),
                        audio_codec: ti["AudioCodec"].as_str().map(|s| s.to_string()),
                        video_codec: ti["VideoCodec"].as_str().map(|s| s.to_string()),
                        is_video_direct: ti["IsVideoDirect"].as_bool(),
                        is_audio_direct: ti["IsAudioDirect"].as_bool(),
                        transcode_reasons: ti["TranscodeReasons"].as_array().map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        }),
                    })
                } else {
                    None
                };
                ServerSessionInfo {
                    id: v["Id"].as_str().unwrap_or_default().to_string(),
                    user_id: v["UserId"].as_str().map(|s| s.to_string()),
                    user_name: v["UserName"].as_str().map(|s| s.to_string()),
                    client: v["Client"].as_str().map(|s| s.to_string()),
                    device_name: v["DeviceName"].as_str().map(|s| s.to_string()),
                    device_id: v["DeviceId"].as_str().map(|s| s.to_string()),
                    application_version: v["ApplicationVersion"].as_str().map(|s| s.to_string()),
                    remote_end_point: v["RemoteEndPoint"].as_str().map(|s| s.to_string()),
                    is_active: v["IsActive"].as_bool(),
                    last_activity_date: v["LastActivityDate"].as_str().map(|s| s.to_string()),
                    now_playing_item: now_playing,
                    play_state,
                    transcoding_info,
                    transcode_reasons: v["TranscodeReasons"].as_array().map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    }),
                }
            })
            .filter(|s| s.now_playing_item.is_some() || s.is_active != Some(false))
            .collect();
        sessions.sort_by(|a, b| {
            b.now_playing_item
                .is_some()
                .cmp(&a.now_playing_item.is_some())
                .then_with(|| b.last_activity_date.cmp(&a.last_activity_date))
        });
        Ok(sessions)
    }

    pub async fn fetch_typed_scheduled_tasks(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<ScheduledTaskInfo>> {
        let raw = self.get_scheduled_tasks(server_url, token).await?;
        Ok(raw
            .into_iter()
            .map(|v| {
                let last_execution_result = if v["LastExecutionResult"].is_object() {
                    Some(TaskExecutionResult {
                        start_time_utc: v["LastExecutionResult"]["StartTimeUtc"]
                            .as_str()
                            .map(|s| s.to_string()),
                        end_time_utc: v["LastExecutionResult"]["EndTimeUtc"]
                            .as_str()
                            .map(|s| s.to_string()),
                        status: v["LastExecutionResult"]["Status"]
                            .as_str()
                            .map(|s| s.to_string()),
                    })
                } else {
                    None
                };
                ScheduledTaskInfo {
                    id: v["Id"].as_str().unwrap_or_default().to_string(),
                    name: v["Name"].as_str().unwrap_or("Task").to_string(),
                    state: v["State"].as_str().unwrap_or("Idle").to_string(),
                    current_progress_percentage: v["CurrentProgressPercentage"]
                        .as_f64()
                        .map(|x| x as f32),
                    description: v["Description"].as_str().map(|s| s.to_string()),
                    category: v["Category"].as_str().map(|s| s.to_string()),
                    last_execution_result,
                }
            })
            .collect())
    }

    pub async fn fetch_typed_activity_logs(
        &self,
        server_url: &str,
        limit: u32,
        token: &str,
    ) -> Result<Vec<ActivityLogEntry>> {
        let raw = self.get_activity_logs(server_url, limit, token).await?;
        Ok(raw
            .into_iter()
            .map(|v| ActivityLogEntry {
                id: v["Id"].as_i64().unwrap_or(0),
                name: v["Name"].as_str().unwrap_or_default().to_string(),
                overview: v["Overview"].as_str().map(|s| s.to_string()),
                short_overview: v["ShortOverview"].as_str().map(|s| s.to_string()),
                log_type: v["Type"].as_str().map(|s| s.to_string()),
                date: v["Date"].as_str().unwrap_or_default().to_string(),
                severity: v["Severity"].as_str().map(|s| s.to_string()),
            })
            .collect())
    }

    pub async fn fetch_typed_system_info(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<ServerSystemInfo> {
        let v = self.get_system_info(server_url, token).await?;
        Ok(ServerSystemInfo {
            server_name: v["ServerName"].as_str().unwrap_or("Jellyfin").to_string(),
            version: v["Version"].as_str().unwrap_or_default().to_string(),
            id: v["Id"].as_str().unwrap_or_default().to_string(),
            operating_system: v["OperatingSystem"].as_str().map(|s| s.to_string()),
            architecture: v["SystemArchitecture"]
                .as_str()
                .or(v["Architecture"].as_str())
                .map(|s| s.to_string()),
            local_address: v["LocalAddress"].as_str().map(|s| s.to_string()),
            wan_address: v["WanAddress"].as_str().map(|s| s.to_string()),
            web_socket_port_number: v["WebSocketPortNumber"].as_i64().map(|x| x as i32),
            has_pending_restart: v["HasPendingRestart"].as_bool(),
            can_self_restart: v["CanSelfRestart"].as_bool(),
        })
    }

    pub async fn fetch_typed_virtual_folders(
        &self,
        server_url: &str,
        token: &str,
    ) -> Result<Vec<ServerVirtualFolder>> {
        let raw = self.get_virtual_folders(server_url, token).await?;
        Ok(raw
            .into_iter()
            .map(|v| ServerVirtualFolder {
                name: v["Name"].as_str().unwrap_or("Library").to_string(),
                locations: v["Locations"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default(),
                collection_type: v["CollectionType"].as_str().map(|s| s.to_string()),
                item_id: v["ItemId"].as_str().map(|s| s.to_string()),
                primary_image_item_id: v["PrimaryImageItemId"].as_str().map(|s| s.to_string()),
            })
            .collect())
    }

    /// Fetch the raw BaseItemDto for editing all metadata fields & provider IDs.
    pub async fn fetch_editable_metadata(
        &self,
        server_url: &str,
        user_id: &str,
        item_id: &str,
        token: &str,
    ) -> Result<EditableItemMetadata> {
        let clean = normalize_server_url(server_url);
        let url = format!("{}/Users/{}/Items/{}", clean, user_id, item_id);
        let resp = self
            .client
            .get(&url)
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!("HTTP {}: {}", status.as_u16(), body));
        }
        let dto: serde_json::Value = resp.json().await?;
        Ok(EditableItemMetadata::from_dto(dto))
    }

    /// Persist edited metadata back to Jellyfin via `POST /Items/{itemId}`.
    pub async fn save_item_metadata(
        &self,
        server_url: &str,
        item_id: &str,
        metadata: &EditableItemMetadata,
        token: &str,
    ) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let patched = metadata.to_patched_dto().map_err(|e| anyhow::anyhow!(e))?;
        let url = format!("{}/Items/{}", clean, item_id);
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(45))
            .headers(Self::auth_headers(server_url, Some(token)))
            .json(&patched)
            .send_tracked()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!(
                "Failed to save metadata (HTTP {}): {}",
                status.as_u16(),
                body
            ));
        }
        Ok(())
    }

    /// Trigger a metadata refresh on an item with configurable replace flags.
    pub async fn refresh_item_metadata_with_options(
        &self,
        server_url: &str,
        item_id: &str,
        replace_all_metadata: bool,
        replace_all_images: bool,
        token: &str,
    ) -> Result<()> {
        let meta_mode = if replace_all_metadata {
            "FullRefresh"
        } else {
            "Default"
        };
        let img_mode = if replace_all_images {
            "FullRefresh"
        } else {
            "Default"
        };
        self.send_refresh_metadata_request(
            server_url,
            item_id,
            meta_mode,
            img_mode,
            replace_all_metadata,
            replace_all_images,
            token,
        )
        .await
    }

    async fn send_refresh_metadata_request(
        &self,
        server_url: &str,
        item_id: &str,
        metadata_mode: &str,
        image_mode: &str,
        replace_all_metadata: bool,
        replace_all_images: bool,
        token: &str,
    ) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/Items/{}/Refresh?MetadataRefreshMode={}&ImageRefreshMode={}&ReplaceAllMetadata={}&ReplaceAllImages={}",
            clean, item_id, metadata_mode, image_mode, replace_all_metadata, replace_all_images
        );
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .headers(Self::auth_headers(server_url, Some(token)))
            .send_tracked()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!(
                "Failed to refresh metadata (HTTP {}): {}",
                status.as_u16(),
                body
            ));
        }
        Ok(())
    }

    /// Query Jellyfin metadata providers (`/Items/RemoteSearch/{Type}`).
    /// Returns `(target_item_id, targeting_parent_series, results)`.
    pub async fn remote_search_metadata(
        &self,
        server_url: &str,
        query: &RemoteMetadataSearchQuery,
        token: &str,
    ) -> Result<(String, bool, Vec<RemoteMetadataSearchResult>)> {
        let clean = normalize_server_url(server_url);
        let (endpoint, target_id, targeting_parent_series) =
            remote_search_target(&query.item_id, &query.item_type, query.series_id.as_deref());

        let mut provider_ids = serde_json::Map::new();
        for (k, v) in [
            ("Imdb", query.imdb_id.trim()),
            ("Tmdb", query.tmdb_id.trim()),
            ("Tvdb", query.tvdb_id.trim()),
        ] {
            if !v.is_empty() {
                provider_ids.insert(k.to_string(), serde_json::Value::String(v.to_string()));
            }
        }

        let mut search_info = serde_json::Map::new();
        let trimmed_name = query.name.trim();
        if !trimmed_name.is_empty() {
            search_info.insert(
                "Name".to_string(),
                serde_json::Value::String(trimmed_name.to_string()),
            );
        }
        if let Some(y) = query.year {
            search_info.insert(
                "Year".to_string(),
                serde_json::Value::Number((y as i64).into()),
            );
        }
        if !provider_ids.is_empty() {
            search_info.insert(
                "ProviderIds".to_string(),
                serde_json::Value::Object(provider_ids),
            );
        }

        let body = serde_json::json!({
            "SearchInfo": serde_json::Value::Object(search_info),
            "ItemId": target_id,
            "IncludeDisabledProviders": false
        });

        let url = format!("{}/Items/RemoteSearch/{}", clean, endpoint);
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(45))
            .headers(Self::auth_headers(server_url, Some(token)))
            .json(&body)
            .send_tracked()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    anyhow::anyhow!("Remote metadata search timed out after 45s")
                } else {
                    anyhow::Error::new(e)
                }
            })?;
        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!(
                "Identify search failed (HTTP {}): {}",
                status.as_u16(),
                err_body
            ));
        }
        let arr: Vec<serde_json::Value> = resp.json().await.unwrap_or_default();
        Ok((
            target_id.to_string(),
            targeting_parent_series,
            rank_and_filter_remote_search_results(parse_remote_search_results(&arr), query),
        ))
    }

    /// Apply a chosen `RemoteSearchResult` via `POST /Items/RemoteSearch/Apply/{targetItemId}`.
    pub async fn apply_remote_search_result(
        &self,
        server_url: &str,
        target_item_id: &str,
        result: &RemoteMetadataSearchResult,
        replace_all_images: bool,
        token: &str,
    ) -> Result<()> {
        let clean = normalize_server_url(server_url);
        let url = format!(
            "{}/Items/RemoteSearch/Apply/{}?replaceAllImages={}",
            clean, target_item_id, replace_all_images
        );
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(120))
            .headers(Self::auth_headers(server_url, Some(token)))
            .json(&result.raw_json)
            .send_tracked()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    anyhow::anyhow!(
                        "Timed out after 120s waiting for Jellyfin to finish applying metadata"
                    )
                } else {
                    anyhow::Error::new(e)
                }
            })?;
        let status = resp.status();
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!(
                "Failed to apply identification (HTTP {}): {}",
                status.as_u16(),
                err_body
            ));
        }
        Ok(())
    }
}

fn is_playable_music_child(item: &MediaItem) -> bool {
    let kind = item.media_type.as_deref().unwrap_or("");
    !kind.eq_ignore_ascii_case("Folder")
        && !kind.eq_ignore_ascii_case("MusicAlbum")
        && !kind.eq_ignore_ascii_case("MusicArtist")
        && !kind.eq_ignore_ascii_case("Playlist")
        && !kind.eq_ignore_ascii_case("BoxSet")
        && !kind.eq_ignore_ascii_case("PhotoAlbum")
        && !kind.eq_ignore_ascii_case("CollectionFolder")
}

pub(crate) fn track_matches_album(track: &MediaItem, album: &MediaItem) -> bool {
    if track.album_id.as_deref() == Some(album.id.as_str()) {
        return true;
    }
    let Some(t_album) = track.album.as_deref().map(str::trim) else {
        return false;
    };
    if !t_album.eq_ignore_ascii_case(album.title.trim()) {
        return false;
    }
    let Some(expected_artist) = album
        .album_artist
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    track_matches_artist(track, expected_artist)
}

pub(crate) fn track_matches_artist(track: &MediaItem, artist_name: &str) -> bool {
    let target = artist_name.trim();
    if target.is_empty() {
        return false;
    }
    if track
        .album_artist
        .as_deref()
        .map(str::trim)
        .is_some_and(|a| a.eq_ignore_ascii_case(target))
    {
        return true;
    }
    track
        .artists
        .as_ref()
        .is_some_and(|list| list.iter().any(|a| a.trim().eq_ignore_ascii_case(target)))
}

pub(crate) fn sort_music_tracks(items: &mut [MediaItem]) {
    items.sort_by(|a, b| {
        a.season_number
            .unwrap_or(1)
            .cmp(&b.season_number.unwrap_or(1))
            .then_with(|| {
                a.episode_number
                    .unwrap_or(i32::MAX)
                    .cmp(&b.episode_number.unwrap_or(i32::MAX))
            })
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn series_play_scopes_next_up_without_changing_home() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for scoped in [true, false] {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    assert!(buf.len() < 8192 && sock.read_buf(&mut buf).await.unwrap() > 0);
                }
                let request = String::from_utf8(buf).unwrap();
                let path = request.split_whitespace().nth(1).unwrap();
                assert!(path.starts_with("/Shows/NextUp?userId=user&"));
                assert!(request.contains("Token=\"test-token\""));
                if scoped {
                    assert!(path.contains("&Limit=1&"));
                    assert!(path.ends_with("&seriesId=a%26b"));
                } else {
                    assert!(path.contains("&Limit=16&"));
                    assert!(!path.contains("seriesId"));
                }
                let body =
                    r#"{"Items":[{"Id":"ep","SeriesId":"a&b","Type":"Episode","Name":"Pilot"}]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let jf = JellyfinService::new();
        for (limit, series) in [(1, Some("a&b")), (16, None)] {
            let episodes = jf
                .fetch_next_up(&url, "user", "test-token", limit, series)
                .await
                .unwrap();
            assert_eq!(episodes[0].series_id.as_deref(), Some("a&b"));
        }
        server.await.unwrap();
    }

    async fn spawn_mock_info_server(
        name: &'static str,
        id: &'static str,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            for _ in 0..4 {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let body = format!(
                        r#"{{"ServerName":"{}","Version":"12.4.0","Id":"{}","LocalAddress":"http://{}"}}"#,
                        name, id, addr
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            }
        });
        (format!("http://{}", addr), handle)
    }

    #[tokio::test]
    async fn quick_connect_initiates_polls_and_signs_in_with_the_secret() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let seen_srv = seen.clone();
        let srv = tokio::spawn(async move {
            let mut polls = 0;
            for _ in 0..5 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let line = req.lines().next().unwrap_or("").to_string();
                seen_srv.lock().await.push(line.clone());
                let (status, body) = if line.starts_with("POST /QuickConnect/Initiate") {
                    (
                        "200 OK",
                        r#"{"Secret":"s3cret","Code":"123456","Authenticated":false}"#.to_string(),
                    )
                } else if line.starts_with("GET /QuickConnect/Connect?secret=s3cret") {
                    polls += 1;
                    let ok = if polls > 1 { "true" } else { "false" };
                    (
                        "200 OK",
                        format!(r#"{{"Secret":"s3cret","Code":"123456","Authenticated":{ok}}}"#),
                    )
                } else if line.starts_with("POST /Users/AuthenticateWithQuickConnect")
                    && req.contains(r#""Secret":"s3cret""#)
                {
                    (
                        "200 OK",
                        r#"{"AccessToken":"tok-qc","ServerId":"srv1","User":{"Id":"u1","Name":"viewer"}}"#.to_string(),
                    )
                } else {
                    ("404 Not Found", String::new())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let base = format!("http://{addr}");
        let jf = JellyfinService::new();
        let started = jf.quick_connect_initiate(&base).await.expect("initiate");
        assert_eq!(started.code, "123456");
        assert!(
            !jf.quick_connect_status(&base, &started.secret)
                .await
                .unwrap()
                .authenticated
        );
        assert!(
            jf.quick_connect_status(&base, &started.secret)
                .await
                .unwrap()
                .authenticated
        );
        let auth = jf
            .authenticate_with_quick_connect(&base, &started.secret)
            .await
            .expect("sign in");
        assert_eq!(auth.access_token, "tok-qc");
        assert_eq!(auth.user.name, "viewer");
        assert!(jf.quick_connect_status(&base, "expired").await.is_err());
        srv.abort();
    }

    #[tokio::test]
    async fn quick_connect_authorize_uses_the_active_session_token() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            assert!(
                req.lines()
                    .next()
                    .unwrap_or("")
                    .starts_with("POST /QuickConnect/Authorize?code=654321")
            );
            assert!(req.contains(r#"Token="active-token""#));
            let body = "true";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(response.as_bytes()).await.unwrap();
        });

        JellyfinService::new()
            .quick_connect_authorize(&format!("http://{addr}"), "active-token", "654321")
            .await
            .expect("active Jellyfin session should authorize the code");
        srv.await.unwrap();
    }

    #[tokio::test]
    async fn clearing_a_resume_point_sends_only_the_position_to_the_items_user_data() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                // Headers, then as much body as Content-Length says.
                loop {
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        if n == 0 { break } else { continue }
                    };
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if body.len() >= len || n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&req).to_string();
                let line = text.lines().next().unwrap_or("").to_string();
                let body = text
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b.to_string())
                    .unwrap_or_default();
                let status = if line.contains("/UserItems/old-server/") {
                    "404 Not Found"
                } else {
                    "200 OK"
                };
                seen.push((line, text.contains(r#"Token="tok-a""#), body));
                let _ = sock
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await;
            }
            seen
        });

        let base = format!("http://{addr}");
        let jf = JellyfinService::new();
        jf.set_resume_position(&base, "u 1", "movie-1", 0, "tok-a")
            .await
            .expect("cleared");
        let err = jf
            .set_resume_position(&base, "u 1", "old-server", 0, "tok-a")
            .await
            .expect_err("a server without the endpoint says so");
        assert!(err.to_string().contains("10.9"), "{err}");

        let seen = srv.await.unwrap();
        assert!(
            seen[0]
                .0
                .starts_with("POST /UserItems/movie-1/UserData?userId=u%201 "),
            "{:?}",
            seen[0].0
        );
        assert!(seen[0].1, "the user's own token is sent");
        let body: serde_json::Value = serde_json::from_str(&seen[0].2).unwrap();
        assert_eq!(body, serde_json::json!({ "PlaybackPositionTicks": 0 }));
    }

    #[tokio::test]
    async fn trickplay_requests_use_the_played_version_the_token_and_a_size_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let seen_srv = seen.clone();
        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let line = req.lines().next().unwrap_or("").to_string();
                seen_srv.lock().await.push(line.clone());
                let info = |count: u32| {
                    format!(
                        r#"{{"320":{{"Width":320,"Height":180,"TileWidth":10,"TileHeight":10,"ThumbnailCount":{count},"Interval":10000}}}}"#
                    )
                };
                let head = |status: &str, ctype: &str, len: usize| {
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    )
                };
                let resp: Vec<u8> = if !req.contains(r#"Token="tok-a""#) {
                    head("401 Unauthorized", "text/plain", 0).into_bytes()
                } else if line.starts_with("GET /Items?ids=item1&userId=u1&Fields=Trickplay") {
                    let body = format!(
                        r#"{{"Items":[{{"Id":"item1","Trickplay":{{"src-a":{},"src-b":{}}}}}]}}"#,
                        info(300),
                        info(450)
                    );
                    [
                        head("200 OK", "application/json", body.len()).into_bytes(),
                        body.into_bytes(),
                    ]
                    .concat()
                } else if line
                    .starts_with("GET /Videos/item1/Trickplay/320/3.jpg?MediaSourceId=src-b ")
                {
                    let body = b"\xFF\xD8sheet-three".to_vec();
                    [head("200 OK", "image/jpeg", body.len()).into_bytes(), body].concat()
                } else if line.starts_with("GET /Videos/item1/Trickplay/320/4.jpg") {
                    head("200 OK", "image/jpeg", 64 * 1024 * 1024).into_bytes()
                } else {
                    head("404 Not Found", "text/plain", 0).into_bytes()
                };
                let _ = sock.write_all(&resp).await;
            }
        });

        let base = format!("http://{addr}");
        let jf = JellyfinService::new();
        let info = jf
            .fetch_trickplay_info(&base, "u1", "item1", Some("src-b"), 320, "tok-a")
            .await
            .expect("trickplay info")
            .expect("the played version has trickplay");
        assert_eq!(
            (info.width, info.height, info.thumbnail_count),
            (320, 180, 450)
        );
        assert_eq!(
            jf.fetch_trickplay_info(&base, "u1", "item1", Some("src-c"), 320, "tok-a")
                .await
                .unwrap(),
            None,
            "another version's frames are never used"
        );
        let sheet = jf
            .fetch_trickplay_sheet(&base, "item1", Some("src-b"), 320, 3, "tok-a")
            .await
            .expect("sheet");
        assert_eq!(sheet, b"\xFF\xD8sheet-three");
        let err = jf
            .fetch_trickplay_sheet(&base, "item1", Some("src-b"), 320, 4, "tok-a")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("too large"));
        assert_eq!(seen.lock().await.len(), 4);
        srv.abort();
    }

    #[tokio::test]
    async fn quick_connect_network_errors_do_not_retain_the_secret() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let secret = "sensitive-polling-code";
        let error = JellyfinService::new()
            .quick_connect_status(&url, secret)
            .await
            .unwrap_err();
        assert!(!format!("{error:#}").contains(secret));
        assert!(!user_facing_error(&error).contains(secret));
    }

    #[test]
    fn user_facing_errors_hide_urls_and_parser_internals() {
        // Bare transport error: reqwest's Display includes the URL; the UI text must not.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let refused = rt
            .block_on(
                reqwest::Client::new()
                    .get("http://127.0.0.1:1/Users/Me?x=1")
                    .send(),
            )
            .unwrap_err();
        let msg = user_facing_error(&anyhow::Error::new(refused));
        assert!(msg.starts_with("Can't reach the server ("), "{msg}");
        assert!(!msg.contains("127.0.0.1"), "{msg}");

        // Our own context wins; serde detail stays in the log.
        let serde_err = serde_json::from_str::<JellyfinUser>("{}").unwrap_err();
        let wrapped = anyhow::Error::new(serde_err)
            .context("Authenticate failed: the server sent an unexpected response");
        assert_eq!(
            user_facing_error(&wrapped),
            "Authenticate failed: the server sent an unexpected response"
        );

        // Plain messages pass through.
        assert_eq!(
            user_facing_error(&anyhow::anyhow!("Invalid username or password.")),
            "Invalid username or password."
        );
    }

    #[test]
    fn user_policy_admin_flag_is_parsed_and_optional() {
        let admin: JellyfinUser = serde_json::from_value(serde_json::json!({
            "Id": "u1", "Name": "a", "Policy": { "IsAdministrator": true, "IsDisabled": false }
        }))
        .unwrap();
        assert_eq!(admin.is_administrator(), Some(true));
        let user: JellyfinUser = serde_json::from_value(serde_json::json!({
            "Id": "u2", "Name": "b", "Policy": { "EnableAllFolders": true }
        }))
        .unwrap();
        assert_eq!(user.is_administrator(), Some(false));
        let unknown: JellyfinUser =
            serde_json::from_value(serde_json::json!({ "Id": "u3", "Name": "c" })).unwrap();
        assert_eq!(unknown.is_administrator(), None);
    }

    #[test]
    fn library_paging_stops_at_total_wanted_or_short_page() {
        assert!(library_page_has_more(500, 500, 500, Some(1203), 100_000));
        assert!(!library_page_has_more(1203, 203, 500, Some(1203), 100_000));
        assert!(!library_page_has_more(500, 500, 500, Some(1203), 500));
        assert!(!library_page_has_more(500, 0, 500, Some(1203), 100_000));
        assert!(library_page_has_more(500, 500, 500, None, 100_000));
        assert!(!library_page_has_more(620, 120, 500, None, 100_000));
    }

    /// Mock `/Users/{id}/Items` that honours StartIndex/Limit over `total` synthetic movies.
    async fn spawn_mock_library_server(total: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16 * 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let q = url::Url::parse(&format!("http://x{}", target)).unwrap();
                let get = |k: &str| {
                    q.query_pairs()
                        .find(|(kk, _)| kk == k)
                        .and_then(|(_, v)| v.parse::<usize>().ok())
                };
                let start = get("StartIndex").unwrap_or(0);
                let limit = get("Limit").unwrap_or(100).min(500);
                let end = (start + limit).min(total);
                let items: Vec<String> = (start..end)
                    .map(|i| {
                        format!(
                            r#"{{"Id":"m{:05}","Name":"Movie {}","Type":"Movie"}}"#,
                            i, i
                        )
                    })
                    .collect();
                let body = format!(
                    r#"{{"Items":[{}],"TotalRecordCount":{}}}"#,
                    items.join(","),
                    total
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        format!("http://{}", addr)
    }

    #[tokio::test]
    async fn fetch_library_media_pages_past_first_page() {
        let jf = JellyfinService::new();
        let url = spawn_mock_library_server(1203).await;
        let all = jf
            .fetch_library_media(&url, "u1", "tok", None, Some("movies"), None)
            .await
            .expect("paged fetch");
        assert_eq!(all.len(), 1203);
        assert_eq!(all.first().map(|m| m.id.as_str()), Some("m00000"));
        assert_eq!(all.last().map(|m| m.id.as_str()), Some("m01202"));
        let capped = jf
            .fetch_library_media(&url, "u1", "tok", None, Some("movies"), Some(700))
            .await
            .expect("capped fetch");
        assert_eq!(capped.len(), 700);
    }

    #[tokio::test]
    async fn verified_endpoint_prioritizes_local_and_fails_over_to_remote() {
        let jf = JellyfinService::new();
        let (local_url, h_loc) = spawn_mock_info_server("CreamPi", "srv-1").await;
        let (remote_url, h_rem) = spawn_mock_info_server("CreamPi", "srv-1").await;

        // 1. Both reachable -> prioritizes Local
        let res_both = jf
            .resolve_verified_endpoint(Some(&local_url), Some(&remote_url), None)
            .await
            .expect("should pick local");
        assert_eq!(res_both.url, local_url);
        assert!(res_both.is_local);

        // 2. Local closed/unreachable -> seamlessly fails over to Remote
        let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = closed_listener.local_addr().unwrap();
        drop(closed_listener);
        let dead_local = format!("http://{}", closed_addr);

        let res_failover = jf
            .resolve_verified_endpoint(Some(&dead_local), Some(&remote_url), None)
            .await
            .expect("should fall back to remote");
        assert_eq!(res_failover.url, remote_url);

        h_loc.abort();
        h_rem.abort();
    }

    #[tokio::test]
    async fn refresh_metadata_uses_full_refresh_enum_values_and_succeeds_on_204() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();

        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let _ = tx.send(req);
                let _ = sock
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await;
            }
        });

        let jf = JellyfinService::new();
        let base_url = format!("http://{}/", addr);
        jf.refresh_metadata(&base_url, "item-wire-1", "tok-123")
            .await
            .expect("refresh_metadata should accept 204 No Content");

        let raw_req = rx.await.expect("mock server should receive request");
        let first_line = raw_req.lines().next().unwrap_or("");
        assert!(
            first_line.starts_with("POST /Items/item-wire-1/Refresh?"),
            "{first_line}"
        );
        assert!(
            first_line.contains("MetadataRefreshMode=FullRefresh"),
            "{first_line}"
        );
        assert!(
            first_line.contains("ImageRefreshMode=FullRefresh"),
            "{first_line}"
        );
        assert!(
            !first_line.contains("MetadataRefreshMode=Full&"),
            "{first_line}"
        );
        assert!(
            !first_line.contains("ImageRefreshMode=Full&"),
            "{first_line}"
        );

        srv.abort();
    }

    #[tokio::test]
    async fn serialized_reporter_orders_start_progress_stopped_with_full_payloads() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::<(
            String,
            serde_json::Value,
        )>::new()));
        let cap_srv = captured.clone();

        let srv = tokio::spawn(async move {
            for _ in 0..3 {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let hdr = String::from_utf8_lossy(&buf[..pos]).into_owned();
                            let content_len = hdr
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            while buf.len() < pos + 4 + content_len {
                                let m = sock.read(&mut tmp).await.unwrap_or(0);
                                if m == 0 {
                                    break;
                                }
                                buf.extend_from_slice(&tmp[..m]);
                            }
                            let path = hdr
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("")
                                .to_string();
                            let body_slice = &buf[pos + 4..buf.len().min(pos + 4 + content_len)];
                            let json: serde_json::Value =
                                serde_json::from_slice(body_slice).unwrap_or_default();
                            cap_srv.lock().await.push((path, json));
                            let _ = sock
                                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                                .await;
                            break;
                        }
                    }
                }
            }
        });

        let jf = std::sync::Arc::new(JellyfinService::new());
        let meta = PlaybackReportMeta::new("movie-42", Some("ms-42".into()));
        let reporter = PlaybackSessionReporter::spawn_with_handle(
            jf,
            format!("http://{}", addr),
            "tok-abc".into(),
            meta.clone(),
            120.0,
            tokio::runtime::Handle::current(),
        );

        reporter.report_progress(125.5, false, "timeupdate");
        if let Some(stop_fut) = reporter.stop_future(1842.2) {
            stop_fut.await;
        }

        let log = captured.lock().await;
        assert_eq!(log.len(), 3);
        assert_eq!(log[0].0, "/Sessions/Playing");
        assert_eq!(log[1].0, "/Sessions/Playing/Progress");
        assert_eq!(log[2].0, "/Sessions/Playing/Stopped");

        for (_, payload) in log.iter() {
            assert_eq!(payload["ItemId"], "movie-42");
            assert_eq!(payload["MediaSourceId"], "ms-42");
            assert_eq!(payload["PlaySessionId"], meta.play_session_id);
        }
        assert_eq!(log[1].1["PositionTicks"], 1_255_000_000_i64);
        assert_eq!(log[1].1["IsPaused"], false);
        assert_eq!(log[1].1["VolumeLevel"], 100);
        assert_eq!(log[1].1["IsMuted"], false);
        assert_eq!(log[1].1["EventName"], "timeupdate");
        assert_eq!(log[2].1["PositionTicks"], 18_422_000_000_i64);
        assert_eq!(log[2].1["Failed"], false);

        srv.abort();
    }

    #[test]
    fn effective_playback_stop_secs_preserves_resume_if_unloaded_and_uses_duration_on_eof() {
        // Closed before file loaded after resuming from 30m -> preserve 1800s instead of wiping to 0
        assert_eq!(
            effective_playback_stop_secs(0.0, 0.0, false, false, 1800.0),
            1800.0
        );
        // Normal partial watch -> exact position
        assert_eq!(
            effective_playback_stop_secs(1432.5, 5400.0, true, false, 0.0),
            1432.5
        );
        // Reached EOF -> duration
        assert_eq!(
            effective_playback_stop_secs(5397.2, 5400.0, true, true, 0.0),
            5400.0
        );
    }

    #[tokio::test]
    async fn fetch_container_tracks_uses_album_ids_and_rescues_when_parent_id_empty() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_paths = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let seen_srv = seen_paths.clone();

        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("")
                        .to_string();
                    seen_srv.lock().await.push(path.clone());

                    let body = if path.contains("AlbumIds=alb-the-bends") {
                        r#"{"Items":[
                            {"Id":"t2","Name":"The Bends","Type":"Audio","AlbumId":"alb-the-bends","Album":"The Bends","AlbumArtist":"Radiohead","IndexNumber":2,"ParentIndexNumber":1},
                            {"Id":"t1","Name":"Planet Telex","Type":"Audio","AlbumId":"alb-the-bends","Album":"The Bends","AlbumArtist":"Radiohead","IndexNumber":1,"ParentIndexNumber":1}
                        ]}"#
                    } else {
                        r#"{"Items":[]}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            }
        });

        let jf = JellyfinService::new();
        let album = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "alb-the-bends",
                "Name": "The Bends",
                "Type": "MusicAlbum",
                "AlbumArtist": "Radiohead"
            }),
            &format!("http://{}", addr),
        );

        let tracks = jf
            .fetch_container_tracks(&format!("http://{}", addr), "uid-1", "tok", &album)
            .await
            .expect("should fetch album tracks");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].title, "Planet Telex");
        assert_eq!(tracks[1].title, "The Bends");

        let logged = seen_paths.lock().await;
        assert!(logged.iter().any(|p| p.contains("AlbumIds=alb-the-bends")));
        srv.abort();
    }

    #[test]
    fn track_matches_album_checks_album_id_or_title_and_artist() {
        let album = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "alb-bends",
                "Name": "The Bends",
                "Type": "MusicAlbum",
                "AlbumArtist": "Radiohead"
            }),
            "http://127.0.0.1:8096",
        );
        let matching_by_id = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "tr-1",
                "Name": "High and Dry",
                "Type": "Audio",
                "AlbumId": "alb-bends",
                "Album": "Different Box Tag",
                "AlbumArtist": "Radiohead"
            }),
            "http://127.0.0.1:8096",
        );
        let matching_by_tag = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "tr-2",
                "Name": "Fake Plastic Trees",
                "Type": "Audio",
                "Album": "The Bends",
                "Artists": ["Radiohead"]
            }),
            "http://127.0.0.1:8096",
        );
        let wrong_artist = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "tr-3",
                "Name": "The Bends",
                "Type": "Audio",
                "Album": "The Bends",
                "AlbumArtist": "Other Band"
            }),
            "http://127.0.0.1:8096",
        );

        assert!(track_matches_album(&matching_by_id, &album));
        assert!(track_matches_album(&matching_by_tag, &album));
        assert!(!track_matches_album(&wrong_artist, &album));
    }
}
