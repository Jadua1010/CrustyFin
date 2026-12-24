#![allow(dead_code)]

use crate::backend::models::SourceKey;
use crate::i18n::{tr, trf};

use gpui::{AppContext, Context, Entity, Pixels, Point, Subscription, WeakEntity};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::backend::{
    audio_ranker,
    cache::{CacheManager, default_cache_dir},
    downloads::{DownloadManager, DownloadPlaybackServer, DownloadStatus, OfflineDownload},
    inbuilt_player::{ExternalSubtitle, InbuiltMpvPlayer, InbuiltPlaybackRequest, PlayerSnapshot},
    jellyfin::{
        JellyfinService, PlaybackReportMeta, PlaybackSessionReporter, SyncPlayGroupInfo,
        effective_playback_stop_secs,
    },
    models::{
        CastMember, ColorSchemeMode, CustomThemeSpec, FederationSettings, FontScaleMode,
        HERO_HEIGHT_PCT_MAX, HERO_HEIGHT_PCT_MIN, HiddenNextUp, HomeSectionKind, InterfaceFontMode,
        JellyfinPublicUser, JellyfinServer, JellyfinSession, LibraryView, LiveStreamInfo,
        LiveTvChannel, MediaItem, MpvEngineSettings, MusicArtist, MusicGenreItem, MusicMode,
        PipPlacement, PlaybackEngineMode, SeasonItem, SubtitleStyleSettings, ThemePreferences,
        UiScaleMode, UserHomePreferences, UserMediaPreferences,
    },
    mpv_runner,
    normalizer::{
        is_probable_local_url, normalize_jellyfin_item, normalize_server_url, server_host_label,
        server_urls_equal, set_client_device_id,
    },
    remote_control::{
        self, RemoteControlCommand, RemoteGeneralCommand, RemotePlayRequest,
        RemotePlaystateCommand, SyncPlayCommand, SyncPlayQueueUpdate,
    },
    seerr::SeerrService,
    syncplay::{
        clock_sync::ClockSync, controller::PlaybackController, scheduler::SyncPlayCommandScheduler,
    },
};
use crate::ui::components::inbuilt_player_view::{InbuiltPlaybackSession, InbuiltPlayerView};
use crate::ui::widgets::text_input::TextInputMenuRequest;

mod federation;
pub use federation::{FederatedEndpointState, PoolView};
mod home_rows;
pub use home_rows::HomeRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MusicRepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl MusicRepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

pub struct MusicPlayerState {
    pub player: Arc<InbuiltMpvPlayer>,
    pub reporter: PlaybackSessionReporter,
    pub current_item: MediaItem,
    pub queue: Vec<MediaItem>,
    pub current_index: usize,
    pub shuffle: bool,
    pub shuffle_order: Vec<usize>,
    pub repeat: MusicRepeatMode,
    pub art_expanded: bool,
    pub queue_open: bool,
    pub report_started: bool,
    pub last_report_at: Instant,
    pub last_report_paused: Option<bool>,
    pub last_report_secs: f64,
}

#[derive(Debug, Clone)]
pub struct MusicDrillSnapshot {
    pub title: String,
    pub subtitle: Option<String>,
    pub item: Option<MediaItem>,
    pub items: Vec<MediaItem>,
}

#[derive(Debug, Clone)]
pub struct NavHistoryEntry {
    pub active_view_id: String,
    pub details_item: Option<MediaItem>,
    pub selected_season_id: Option<String>,
    pub music_sub_view: MusicSubView,
    pub music_drill: Option<MusicDrillSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogFilterMode {
    All,
    Unwatched,
    Favorites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogSortBy {
    TitleAsc,
    TitleDesc,
    RatingDesc,
    YearDesc,
    YearAsc,
    DurationDesc,
}

impl CatalogSortBy {
    pub fn label(self) -> &'static str {
        match self {
            Self::TitleAsc => tr("Title (A–Z)"),
            Self::TitleDesc => tr("Title (Z–A)"),
            Self::RatingDesc => tr("Highest Rated"),
            Self::YearDesc => tr("Release Year (New)"),
            Self::YearAsc => tr("Release Year (Old)"),
            Self::DurationDesc => tr("Longest Duration"),
        }
    }

    pub fn all() -> [Self; 6] {
        [
            Self::TitleAsc,
            Self::TitleDesc,
            Self::RatingDesc,
            Self::YearDesc,
            Self::YearAsc,
            Self::DurationDesc,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicSubView {
    Albums,
    Suggestions,
    AlbumArtists,
    Artists,
    Playlists,
    Songs,
    Genres,
    Collections,
}

impl MusicSubView {
    pub fn label(self) -> &'static str {
        match self {
            Self::Albums => tr("Albums"),
            Self::Suggestions => tr("Suggestions"),
            Self::AlbumArtists => tr("Album artists"),
            Self::Artists => tr("Artists"),
            Self::Playlists => tr("Playlists"),
            Self::Songs => tr("Songs"),
            Self::Genres => tr("Genres"),
            Self::Collections => tr("Collections"),
        }
    }

    pub fn all() -> [Self; 8] {
        [
            Self::Albums,
            Self::AlbumArtists,
            Self::Artists,
            Self::Playlists,
            Self::Songs,
            Self::Genres,
            Self::Collections,
            Self::Suggestions,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewCategory {
    Home,
    Discover,
    Downloads,
    Movies,
    TvShows,
    YouTube,
    Music,
    Playlists,
    LiveTv,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveModal {
    StartupWizard,
    /// `sign_in_to`: open on signing in to that saved server rather than the overview.
    ProfileSwitcher {
        sign_in_to: Option<String>,
    },
    Settings(SettingsTab),
    QuickSearch,
    ServerDashboard,
    /// `origin`: the server the item is on (`None` for the signed-in server).
    EditImages {
        item_id: String,
        item_name: String,
        item_type: Option<String>,
        origin: Option<String>,
    },
    EditMetadata {
        item_id: String,
        item_name: String,
        item_type: Option<String>,
        initial_identify: bool,
        origin: Option<String>,
    },
    /// Item id and the server it is on.
    MediaInfo(String, Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    HomeLayout,
    Preferences,
    Engine,
}

#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub item: MediaItem,
    pub position: Point<Pixels>,
}

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub id: u64,
    pub message: String,
    pub is_error: bool,
    /// A button on the toast, such as Undo.
    pub action: Option<ToastAction>,
}

/// What a toast's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastAction {
    /// Put back what a removal (by its id) took off Continue Watching or Next Up.
    UndoRemoval(u64),
}

impl ToastAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::UndoRemoval(_) => tr("Undo"),
        }
    }
}

pub fn classify_library(view: &LibraryView) -> ViewCategory {
    let ct = view.collection_type.as_deref().unwrap_or("").to_lowercase();
    let name_l = view.name.to_lowercase();
    if name_l.contains("youtube") {
        ViewCategory::YouTube
    } else if ct == "movies" {
        ViewCategory::Movies
    } else if ct == "tvshows" {
        ViewCategory::TvShows
    } else if ct == "music" {
        ViewCategory::Music
    } else if ct == "playlists" {
        ViewCategory::Playlists
    } else if ct == "livetv" {
        ViewCategory::LiveTv
    } else if !ct.is_empty() {
        ViewCategory::Other
    } else if name_l.contains("movie") {
        ViewCategory::Movies
    } else if name_l.contains("tv")
        || name_l.contains("show")
        || name_l.contains("series")
        || name_l.contains("anime")
    {
        ViewCategory::TvShows
    } else if name_l.contains("music") && !name_l.contains("video") {
        ViewCategory::Music
    } else if name_l.contains("playlist") {
        ViewCategory::Playlists
    } else {
        ViewCategory::Other
    }
}

#[derive(Clone, Copy)]
enum UserChange {
    Watched(bool),
    Favorite(bool),
    Progress(i64),
}

fn syncplay_queue_update_requires_playback(
    reason: Option<&str>,
    item_changed: bool,
    playlist_item_changed: bool,
) -> bool {
    match reason {
        Some("NewPlaylist" | "SetCurrentItem" | "NextItem" | "PreviousItem") => true,
        _ => item_changed || playlist_item_changed,
    }
}

fn syncplay_queue_update_is_stale(
    incoming_update: Option<&str>,
    current_update: Option<&str>,
    starts_new_playback: bool,
) -> bool {
    let (Some(incoming), Some(current)) = (
        incoming_update.and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok()),
        current_update.and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok()),
    ) else {
        return false;
    };
    incoming < current || (incoming == current && !starts_new_playback)
}

fn syncplay_clock_measurement(
    request_sent_ms: i64,
    response_received_ms: i64,
    request_reception: &str,
    response_transmission: &str,
) -> Option<(i64, i64)> {
    ClockSync::measure(
        request_sent_ms,
        response_received_ms,
        request_reception,
        response_transmission,
    )
}

fn syncplay_command_delay_ms(
    when_ms: Option<i64>,
    local_now_ms: i64,
    server_time_offset_ms: i64,
) -> u64 {
    ClockSync::delay_until(when_ms, local_now_ms, server_time_offset_ms).as_millis() as u64
}

fn syncplay_command_position_secs(
    command: &str,
    position_ticks: Option<i64>,
    when_ms: Option<i64>,
    server_now_ms: i64,
) -> Option<f64> {
    ClockSync::command_position_secs(command, position_ticks, when_ms, server_now_ms)
}

pub struct CrustyFinState {
    pub cache: Arc<CacheManager>,
    pub jellyfin: Arc<JellyfinService>,
    pub downloads: Vec<OfflineDownload>,
    pub downloads_error: Option<String>,
    pub auto_remove_downloads_when_watched: bool,
    downloads_manager: Option<Arc<DownloadManager>>,
    download_reconcile_running: bool,
    download_reconcile_last_at: Option<Instant>,
    offline_playback: Option<ActiveOfflinePlayback>,
    pub seerr: Option<SeerrService>,
    pub seerr_init_error: Option<String>,

    // Auth / Servers / Profiles
    pub saved_servers: Vec<JellyfinServer>,
    pub saved_profiles: Vec<JellyfinSession>,
    pub active_session: Option<JellyfinSession>,
    pub syncplay_group: Option<SyncPlayGroupInfo>,
    syncplay_item_id: Option<String>,
    syncplay_playlist_item_id: Option<String>,
    syncplay_pending_local_item_id: Option<String>,
    syncplay_queue_last_update: Option<String>,
    syncplay_queue_request_epoch: Arc<AtomicU64>,
    pending_syncplay_command: Option<SyncPlayCommand>,
    syncplay_command_epoch: Arc<AtomicU64>,
    syncplay_command_scheduler: SyncPlayCommandScheduler,
    pub(crate) syncplay_command_lock: Arc<tokio::sync::Mutex<()>>,
    pub(crate) syncplay_server_time_offset_ms: i64,
    pub(crate) syncplay_clock_ready: bool,
    syncplay_clock_generation: u64,
    pub syncplay_menu_open: bool,
    pub syncplay_groups_loading: bool,
    syncplay_action_pending: bool,
    pub syncplay_groups: Vec<SyncPlayGroupInfo>,
    remote_control_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    remote_control_generation: u64,
    pub public_users_cache: Vec<JellyfinPublicUser>,
    pub is_initializing: bool,
    pub session_auth_failed: bool,
    /// From the signed-in user's policy; `None` until known (admin-only actions stay visible).
    pub user_is_admin: Option<bool>,
    pub server_online: bool,
    load_epoch: u64,
    pub(super) catalog_revision: u64,
    availability_epoch: u64,
    pub view_epoch: u64,
    details_epoch: u64,
    /// The last `load_content` could not reach the server; reload once it is back.
    content_load_failed: bool,
    /// The open details page could not be fetched; re-fetch once the server is back.
    details_fetch_failed: bool,
    pub server_ping_ms: Option<u64>,
    pub server_version: Option<String>,
    /// Unified Library: which other servers are shown with the signed-in one.
    pub federation_settings: FederationSettings,
    /// The servers being shown (the signed-in one first) and how each is doing.
    pub federated_sessions: Vec<FederatedEndpointState>,
    /// Each server's last Home/catalog load, kept so one server can be reloaded and re-merged.
    federation_snapshots: HashMap<String, federation::MemberSnapshot>,

    // Settings
    pub media_prefs: UserMediaPreferences,
    pub mpv_settings: MpvEngineSettings,
    pub subtitle_settings: SubtitleStyleSettings,
    pub home_prefs: UserHomePreferences,
    pub theme_prefs: ThemePreferences,
    pub music_mode: MusicMode,
    pub music_volume_pct: u8,
    pub system_is_light: bool,

    // Navigation
    pub library_views: Vec<LibraryView>,
    pub active_view_id: String, // "home" or LibraryView.id
    pub selected_media_for_details: Option<MediaItem>,
    /// What the person on a person's page worked on, from every server, newest first.
    pub person_filmography: Vec<MediaItem>,
    pub details_loading: bool,
    pub details_seasons: Vec<SeasonItem>,
    pub selected_season_id: Option<String>,
    pub details_episodes: Vec<MediaItem>,
    pub details_episodes_loading: bool,
    pub selected_source: Option<SourceKey>,
    pub selected_audio_stream_index: Option<i32>,
    pub selected_subtitle_stream_index: Option<Option<i32>>, // None = auto, Some(None) = off, Some(Some(idx)) = explicit
    pub details_more_menu_open: bool,
    pub details_show_season_posters: bool,
    pub details_season_dropdown_open: bool,
    pub open_sort_dropdown: Option<&'static str>,
    pub details_episode_search: String,
    pub details_episodes_unwatched_only: bool,
    pub details_episode_chunk: Option<usize>,
    pub nav_back_stack: Vec<NavHistoryEntry>,
    pub nav_forward_stack: Vec<NavHistoryEntry>,

    // Home / Catalog state
    pub content_generation: u64,
    pub launch_seed: u64,
    pub is_loading_content: bool,
    pub hero_items: Vec<MediaItem>,
    pub hero_index: usize,
    pub prev_hero_index: Option<usize>,
    pub hero_transition_epoch: u64,
    /// When the hero last changed slide, for its change animations.
    pub hero_changed_at: Option<std::time::Instant>,
    pub hero_elapsed_ms: u64,
    pub hero_hover_mask: u8,
    pub hero_hovered: bool,
    pub continue_watching: Vec<MediaItem>,
    pub next_up_shows: Vec<MediaItem>,
    pub recently_added: Vec<MediaItem>,
    pub recently_added_movies: Vec<MediaItem>,
    pub recently_added_shows: Vec<MediaItem>,
    pub movies_catalog: Vec<MediaItem>,
    pub shows_catalog: Vec<MediaItem>,
    pub youtube_catalog: Vec<MediaItem>,
    pub playlists_catalog: Vec<MediaItem>,
    pub playlists_loading: bool,
    pub live_tv_channels: Vec<LiveTvChannel>,
    pub live_tv_loading: bool,
    pub live_tv_error: Option<String>,
    pub live_tv_loaded_at: Option<Instant>,
    /// The channel being tuned, so a second click doesn't open a second tuner stream.
    pub live_tv_tuning: Option<String>,
    pub library_items: HashMap<String, Vec<MediaItem>>,
    pub library_loading: HashSet<String>,

    // Catalog filter state (Movies, Shows & Custom Collections)
    pub movies_filter: CatalogFilterMode,
    pub movies_sort: CatalogSortBy,
    pub movies_genre: Option<String>,
    pub movies_visible_limit: usize,
    pub shows_filter: CatalogFilterMode,
    pub shows_sort: CatalogSortBy,
    pub shows_genre: Option<String>,
    pub shows_visible_limit: usize,
    pub custom_filter: CatalogFilterMode,
    pub custom_sort: CatalogSortBy,
    pub custom_genre: Option<String>,
    pub custom_visible_limit: usize,
    pub youtube_search: String,

    // Music Catalog state
    pub music_sub_view: MusicSubView,
    pub music_albums: Vec<MediaItem>,
    pub music_suggestions: Vec<MediaItem>,
    pub music_artists: Vec<MusicArtist>,
    pub music_album_artists: Vec<MusicArtist>,
    pub music_playlists: Vec<MediaItem>,
    pub music_songs: Vec<MediaItem>,
    pub music_genres: Vec<MusicGenreItem>,
    pub music_collections: Vec<MediaItem>,
    pub music_loading: bool,
    pub music_search: String,
    pub music_drill_title: Option<String>,
    pub music_drill_subtitle: Option<String>,
    pub music_drill_item: Option<MediaItem>,
    pub music_drill_items: Vec<MediaItem>,
    pub music_player: Option<MusicPlayerState>,
    pub music_volume: f64,
    pub music_muted: bool,

    // Overlay / Modal / Player / Toast state
    pub active_modal: Option<ActiveModal>,
    pub context_menu: Option<ContextMenuState>,
    pub text_input_menu: Option<TextInputMenuRequest>,
    pub active_inbuilt_player: Option<Entity<InbuiltPlayerView>>,
    pub active_pip_window: Option<gpui::AnyWindowHandle>,
    pub active_pip_session: Option<InbuiltPlaybackSession>,
    pub active_external_sessions: Vec<Arc<Mutex<ExternalPlaybackRecord>>>,
    pub pip_release_sub: Option<Subscription>,
    /// Where the picture-in-picture window was last left, to open it there again.
    pub pip_placement: Option<PipPlacement>,
    /// Counts changes to `pip_placement`, so only the last of a burst (a drag) is saved.
    pip_placement_gen: u64,
    pub main_window_handle: Option<gpui::AnyWindowHandle>,
    pub season_scroll_epoch: u64,
    pub toast: Option<ToastMessage>,
    pub next_toast_id: u64,
    pub recent_scroll_offset: f32,
    /// Shows each account took off Next Up on this device.
    pub next_up_hidden: Vec<HiddenNextUp>,
    /// The last title taken off Continue Watching or Next Up, until its Undo is used or replaced.
    row_removal: Option<home_rows::RowRemoval>,
    next_removal_id: u64,
}

struct ActiveOfflinePlayback {
    item_key: String,
    server: DownloadPlaybackServer,
}

/// The app setting holding the interface language's code.
const UI_LANGUAGE_KEY: &str = "ui_language";

impl CrustyFinState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let cache_dir = default_cache_dir();
        let mut cache_open_error: Option<String> = None;
        let cache = Arc::new(match CacheManager::new(&cache_dir) {
            Ok(c) => c,
            Err(err) => {
                // Don't brick startup on a locked/corrupt/unwritable database: run with a
                // temporary in-memory cache and tell the user their settings won't persist.
                log::error!("Failed to open Jadua Media Client cache database: {err:#}");
                cache_open_error = Some(format!("{err}"));
                CacheManager::new_in_memory(&cache_dir)
                    .expect("in-memory SQLite cache must always be constructible")
            }
        });
        let (downloads_manager, downloads, downloads_error) =
            match DownloadManager::new(cache.clone()) {
                Ok(manager) => {
                    let downloads = manager.snapshot();
                    (Some(Arc::new(manager)), downloads, None)
                }
                Err(error) => {
                    log::error!("Could not initialize encrypted downloads: {error:#}");
                    (None, Vec::new(), Some(format!("{error:#}")))
                }
            };
        let auto_remove_downloads_when_watched =
            match cache.get_setting("auto_remove_downloads_when_watched") {
                Ok(Some(value)) => value == "true",
                Ok(None) => false,
                Err(error) => {
                    log::warn!("Could not read the auto-remove downloads setting: {error:#}");
                    false
                }
            };
        let client_dev_id = cache.get_or_create_device_id();
        set_client_device_id(&client_dev_id);
        if let Some(lang) = cache
            .get_setting(UI_LANGUAGE_KEY)
            .ok()
            .flatten()
            .and_then(|code| crate::i18n::Language::from_code(&code))
        {
            crate::i18n::set_language(lang);
        }
        let jellyfin = Arc::new(JellyfinService::new());
        let saved_seerr_cookie = match cache.get_setting("seerr_session_cookie") {
            Ok(cookie) => cookie,
            Err(error) => {
                log::warn!("Could not restore the saved Seerr session: {error:#}");
                None
            }
        };
        let saved_seerr_username = match cache.get_setting("seerr_username") {
            Ok(username) => username,
            Err(error) => {
                log::warn!("Could not restore the saved Seerr username: {error:#}");
                None
            }
        };
        let (seerr, seerr_init_error) = match SeerrService::new(
            saved_seerr_cookie.as_deref(),
            saved_seerr_username.as_deref(),
        ) {
            Ok(service) => (Some(service), None),
            Err(error) => (None, Some(error.to_string())),
        };

        let saved_servers: Vec<JellyfinServer> = cache
            .get_saved_servers()
            .unwrap_or_default()
            .into_iter()
            .filter(|server| server.matches_url(crate::backend::REQUIRED_JELLYFIN_URL))
            .collect();
        let saved_profiles: Vec<JellyfinSession> = cache
            .get_saved_profiles()
            .unwrap_or_default()
            .into_iter()
            .filter(|profile| {
                server_urls_equal(&profile.server_url, crate::backend::REQUIRED_JELLYFIN_URL)
            })
            .collect();
        let active_session = cache.get_active_session().filter(|session| {
            server_urls_equal(&session.server_url, crate::backend::REQUIRED_JELLYFIN_URL)
        });
        let (media_prefs, home_prefs) = if let Some(sess) = active_session.as_ref() {
            (
                cache.get_user_media_prefs(&sess.server_url, &sess.user_id),
                cache.get_user_home_prefs(&sess.server_url, &sess.user_id),
            )
        } else {
            (cache.get_media_prefs(), UserHomePreferences::default())
        };
        let mpv_settings = cache.get_mpv_settings();
        let pip_placement = cache.get_pip_placement();
        let subtitle_settings = cache.get_subtitle_settings();
        let theme_prefs = cache.get_theme_preferences();
        let music_mode = cache.get_music_mode();
        let music_volume_pct = cache.get_music_volume_pct();
        let federation_settings = FederationSettings::default();
        crate::ui::theme::apply_theme_preferences(&theme_prefs, false);
        crate::ui::theme::set_active_font_scale(home_prefs.font_scale.factor());

        let launch_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xCAFEBABE);

        let initial_modal = if saved_servers.is_empty() {
            Some(ActiveModal::StartupWizard)
        } else if active_session.is_none() {
            Some(ActiveModal::ProfileSwitcher { sign_in_to: None })
        } else {
            None
        };

        let mut state = Self {
            cache,
            jellyfin,
            downloads,
            downloads_error,
            auto_remove_downloads_when_watched,
            downloads_manager,
            download_reconcile_running: false,
            download_reconcile_last_at: None,
            offline_playback: None,
            seerr,
            seerr_init_error,
            saved_servers,
            saved_profiles,
            active_session,
            syncplay_group: None,
            syncplay_item_id: None,
            syncplay_playlist_item_id: None,
            syncplay_pending_local_item_id: None,
            syncplay_queue_last_update: None,
            syncplay_queue_request_epoch: Arc::new(AtomicU64::new(0)),
            pending_syncplay_command: None,
            syncplay_command_epoch: Arc::new(AtomicU64::new(0)),
            syncplay_command_scheduler: SyncPlayCommandScheduler::default(),
            syncplay_command_lock: Arc::new(tokio::sync::Mutex::new(())),
            syncplay_server_time_offset_ms: 0,
            syncplay_clock_generation: 0,
            syncplay_clock_ready: false,
            syncplay_menu_open: false,
            syncplay_groups_loading: false,
            syncplay_action_pending: false,
            syncplay_groups: Vec::new(),
            remote_control_cancel: None,
            remote_control_generation: 0,
            public_users_cache: Vec::new(),
            is_initializing: true,
            session_auth_failed: false,
            user_is_admin: None,
            server_online: false,
            load_epoch: 0,
            catalog_revision: 0,
            availability_epoch: 0,
            view_epoch: 0,
            details_epoch: 0,
            content_load_failed: false,
            details_fetch_failed: false,
            server_ping_ms: None,
            server_version: None,
            federation_settings,
            federated_sessions: Vec::new(),
            federation_snapshots: HashMap::new(),
            media_prefs,
            mpv_settings,
            subtitle_settings,
            home_prefs,
            theme_prefs,
            music_mode,
            music_volume_pct,
            system_is_light: false,
            library_views: Vec::new(),
            active_view_id: "home".to_string(),
            selected_media_for_details: None,
            person_filmography: Vec::new(),
            details_loading: false,
            details_seasons: Vec::new(),
            selected_season_id: None,
            details_episodes: Vec::new(),
            details_episodes_loading: false,
            selected_source: None,
            selected_audio_stream_index: None,
            selected_subtitle_stream_index: None,
            details_more_menu_open: false,
            details_show_season_posters: false,
            details_season_dropdown_open: false,
            open_sort_dropdown: None,
            details_episode_search: String::new(),
            details_episodes_unwatched_only: false,
            details_episode_chunk: None,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            content_generation: 0,
            launch_seed,
            is_loading_content: false,
            hero_items: Vec::new(),
            hero_index: 0,
            prev_hero_index: None,
            hero_transition_epoch: 0,
            hero_changed_at: None,
            hero_elapsed_ms: 0,
            hero_hover_mask: 0,
            hero_hovered: false,
            continue_watching: Vec::new(),
            next_up_shows: Vec::new(),
            recently_added: Vec::new(),
            recently_added_movies: Vec::new(),
            recently_added_shows: Vec::new(),
            movies_catalog: Vec::new(),
            shows_catalog: Vec::new(),
            youtube_catalog: Vec::new(),
            playlists_catalog: Vec::new(),
            playlists_loading: false,
            live_tv_channels: Vec::new(),
            live_tv_loading: false,
            live_tv_error: None,
            live_tv_loaded_at: None,
            live_tv_tuning: None,
            library_items: HashMap::new(),
            library_loading: HashSet::new(),
            movies_filter: CatalogFilterMode::All,
            movies_sort: CatalogSortBy::TitleAsc,
            movies_genre: None,
            movies_visible_limit: 80,
            shows_filter: CatalogFilterMode::All,
            shows_sort: CatalogSortBy::TitleAsc,
            shows_genre: None,
            shows_visible_limit: 80,
            custom_filter: CatalogFilterMode::All,
            custom_sort: CatalogSortBy::TitleAsc,
            custom_genre: None,
            custom_visible_limit: 80,
            youtube_search: String::new(),
            music_sub_view: MusicSubView::Albums,
            music_albums: Vec::new(),
            music_suggestions: Vec::new(),
            music_artists: Vec::new(),
            music_album_artists: Vec::new(),
            music_playlists: Vec::new(),
            music_songs: Vec::new(),
            music_genres: Vec::new(),
            music_collections: Vec::new(),
            music_loading: false,
            music_search: String::new(),
            music_drill_title: None,
            music_drill_subtitle: None,
            music_drill_item: None,
            music_drill_items: Vec::new(),
            music_player: None,
            music_volume: 85.0,
            music_muted: false,
            active_modal: initial_modal,
            context_menu: None,
            text_input_menu: None,
            active_inbuilt_player: None,
            active_pip_window: None,
            active_pip_session: None,
            active_external_sessions: Vec::new(),
            pip_release_sub: None,
            pip_placement,
            pip_placement_gen: 0,
            main_window_handle: None,
            season_scroll_epoch: 0,
            toast: None,
            next_toast_id: 1,
            recent_scroll_offset: 0.0,
            next_up_hidden: Vec::new(),
            row_removal: None,
            next_removal_id: 1,
        };

        state.next_up_hidden = state.cache.get_hidden_next_up();
        state.read_profile_links();
        state.start_background_tasks(cx);
        if let Some(err) = cache_open_error {
            state.show_toast(trf("Couldn't open the Jadua Media Client database ({}). Running with a temporary cache, so sign-ins and settings won't be saved this session.", &[&err]), true, cx);
        }
        state
    }

    fn start_background_tasks(&mut self, cx: &mut Context<Self>) {
        // Validate saved session & load content if present
        if self.active_session.is_some() {
            if let Some(session) = self.active_session.clone() {
                self.start_remote_control(session, cx);
            }
            self.load_content(cx);
        } else {
            self.is_initializing = false;
        }

        // Connectivity monitor. Free while everything works: it only probes the server after a
        // transport failure was reported, or every 10 s while the server is marked offline.
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this
                    .update(cx, |state, cx| state.tick_connectivity_monitor(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Start Hero auto-advance timer (50ms tick ensures smooth transitions without end-of-slide stall)
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let ok = this.update(cx, |state, cx| {
                    if state.tick_hero_auto_advance(50) {
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn start_remote_control(&mut self, session: JellyfinSession, cx: &mut Context<Self>) {
        self.stop_remote_control();
        let generation = self.remote_control_generation;
        let (events_tx, mut events_rx) = futures::channel::mpsc::unbounded();
        self.remote_control_cancel = Some(remote_control::start_remote_control(
            session,
            self.jellyfin.clone(),
            events_tx,
        ));
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            use futures::StreamExt;
            while let Some(command) = events_rx.next().await {
                let result = this.update(cx, |state, cx| {
                    if state.remote_control_generation == generation {
                        state.handle_remote_control(command, cx);
                    }
                });
                if result.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn toggle_syncplay_menu(&mut self, cx: &mut Context<Self>) {
        self.syncplay_menu_open = !self.syncplay_menu_open;
        if self.syncplay_menu_open {
            self.refresh_syncplay_groups(cx);
        }
        cx.notify();
    }

    pub(crate) fn set_syncplay_group(
        &mut self,
        group: Option<SyncPlayGroupInfo>,
        cx: &mut Context<Self>,
    ) {
        let group_changed = self.syncplay_group.as_ref().map(|g| &g.group_id)
            != group.as_ref().map(|g| &g.group_id);
        self.syncplay_group = group.clone();
        if group_changed {
            if let Some(group) = group.as_ref() {
                log::info!(
                    "[SyncPlay] joined group_id={} name={}",
                    group.group_id,
                    group.group_name
                );
            } else {
                log::info!("[SyncPlay] left group");
            }
        }
        if group_changed || group.is_none() {
            self.syncplay_item_id = None;
            self.syncplay_playlist_item_id = None;
            self.syncplay_pending_local_item_id = None;
            self.syncplay_queue_last_update = None;
            self.pending_syncplay_command = None;
            self.syncplay_command_scheduler.reset();
            self.syncplay_queue_request_epoch
                .fetch_add(1, Ordering::Relaxed);
            self.syncplay_command_epoch.fetch_add(1, Ordering::Relaxed);
            self.syncplay_clock_generation = self.syncplay_clock_generation.wrapping_add(1);
            self.syncplay_clock_ready = false;
            self.syncplay_server_time_offset_ms = 0;
            if group.is_some() {
                self.syncplay_sync_server_clock(cx);
            }
        }
        if let Some(session) = self.active_pip_session.as_mut() {
            session.syncplay_group = group;
            session.syncplay_playlist_item_id = self.syncplay_playlist_item_id.clone();
        }
    }

    fn syncplay_sync_server_clock(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session.clone() else {
            self.syncplay_clock_ready = true;
            return;
        };
        let jellyfin = self.jellyfin.clone();
        let generation = self.syncplay_clock_generation;
        cx.spawn(async move |this, cx| {
            let mut samples = Vec::new();
            for _ in 0..3 {
                let request_sent_ms = chrono::Utc::now().timestamp_millis();
                let result = crate::tokio_rt::run_tokio({
                    let jellyfin = jellyfin.clone();
                    let server_url = session.server_url.clone();
                    let token = session.token.clone();
                    async move { jellyfin.syncplay_server_time(&server_url, &token).await }
                })
                .await;
                let response_received_ms = chrono::Utc::now().timestamp_millis();
                match result {
                    Ok(server_time) => {
                        if let Some(sample) = syncplay_clock_measurement(
                            request_sent_ms,
                            response_received_ms,
                            &server_time.request_reception_time,
                            &server_time.response_transmission_time,
                        ) {
                            samples.push(sample);
                        }
                    }
                    Err(error) => {
                        log::warn!("Could not synchronize the SyncPlay clock: {error:#}");
                        break;
                    }
                }
            }
            let best_sample = samples.into_iter().min_by_key(|(delay, _)| *delay);
            let should_resync = this.update(cx, |state, cx| {
                if state.syncplay_clock_generation != generation || state.syncplay_group.is_none() {
                    return false;
                }
                let was_ready = state.syncplay_clock_ready;
                match best_sample {
                    Some((round_trip_ms, offset_ms)) => {
                        state.syncplay_server_time_offset_ms = offset_ms;
                        log::info!(
                            "[SyncPlay] clock synchronized group_id={} offset_ms={} round_trip_ms={}",
                            state
                                .syncplay_group
                                .as_ref()
                                .map(|group| group.group_id.as_str())
                                .unwrap_or_default(),
                            offset_ms,
                            round_trip_ms
                        );
                    }
                    None if !was_ready => state.show_toast(
                        tr("Could not synchronize SyncPlay timing; playback may be less accurate"),
                        true,
                        cx,
                    ),
                    None => {}
                }
                state.syncplay_clock_ready = true;
                if let Some(command) = state.pending_syncplay_command.take() {
                    state.apply_syncplay_command(command, cx);
                }
                cx.notify();
                true
            });
            if matches!(should_resync, Ok(true)) {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let _ = this.update(cx, |state, cx| {
                    if state.syncplay_clock_generation == generation
                        && state.syncplay_group.is_some()
                    {
                        state.syncplay_sync_server_clock(cx);
                    }
                });
            }
        })
        .detach();
    }

    fn update_active_syncplay_view(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.active_inbuilt_player.clone() {
            let group = self.syncplay_group.clone();
            let playlist_item_id = self.syncplay_playlist_item_id.clone();
            let _ = view.update(cx, |view, _| {
                view.set_syncplay_group(group);
                view.set_syncplay_playlist_item_id(playlist_item_id);
            });
        }
    }

    fn set_syncplay_queue_item(
        &mut self,
        request: Option<&RemotePlayRequest>,
        last_update: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let item_id = request.map(|item| item.item_id.clone());
        let playlist_item_id = request.and_then(|item| item.playlist_item_id.clone());
        if self.syncplay_item_id != item_id || self.syncplay_playlist_item_id != playlist_item_id {
            self.syncplay_command_epoch.fetch_add(1, Ordering::Relaxed);
        }
        self.syncplay_item_id = item_id;
        self.syncplay_playlist_item_id = playlist_item_id;
        if last_update.is_some() {
            self.syncplay_queue_last_update = last_update;
        }
        let playlist_item_id = self.syncplay_playlist_item_id.clone();
        let item_id = self.syncplay_item_id.as_deref();
        if let Some(view) = self.active_inbuilt_player.clone() {
            let playlist_item_id = playlist_item_id.clone();
            let _ = view.update(cx, |view, _| {
                let current_item_id = view.media_session().map(|session| session.item.id.as_str());
                if item_id.is_none() || current_item_id == item_id {
                    view.set_syncplay_playlist_item_id(playlist_item_id);
                }
            });
        }
        if let Some(session) = self.active_pip_session.as_mut() {
            if item_id.is_none() || session.item.id == item_id.unwrap_or_default() {
                session.syncplay_playlist_item_id = self.syncplay_playlist_item_id.clone();
            }
        }
    }

    pub(crate) fn queue_local_item_for_syncplay<F>(
        &mut self,
        item: &MediaItem,
        resume: bool,
        on_queued: F,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(&mut Self, &mut Context<Self>) + Send + 'static,
    {
        let Some(group) = self.syncplay_group.as_ref() else {
            return;
        };
        let Some(item_session) = self.session_for_item(item) else {
            self.show_toast(tr("The server this title is on isn't connected"), true, cx);
            return;
        };
        let Some(active_session) = self.active_session.as_ref() else {
            self.show_toast(tr("Connect to a server first"), true, cx);
            return;
        };
        if item_session.user_id != active_session.user_id
            || !server_urls_equal(&item_session.server_url, &active_session.server_url)
        {
            self.show_toast(
                tr("SyncPlay requires playback on the active Jellyfin server"),
                true,
                cx,
            );
            return;
        }

        let item_id = item.id.clone();
        let position_ticks = if resume {
            item.playback_position_seconds
                .unwrap_or_default()
                .max(0)
                .saturating_mul(10_000_000)
        } else {
            0
        };
        let server_url = item_session.server_url.clone();
        let token = item_session.token.clone();
        let group_id = group.group_id.clone();
        let jellyfin = self.jellyfin.clone();
        let command_lock = self.syncplay_command_lock.clone();
        let queue_request_epoch = self
            .syncplay_queue_request_epoch
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let queue_request_epoch_source = self.syncplay_queue_request_epoch.clone();
        self.syncplay_pending_local_item_id = Some(item_id.clone());
        self.syncplay_command_epoch.fetch_add(1, Ordering::Relaxed);
        cx.spawn(async move |this, cx| {
            let queue_item_id = item_id.clone();
            let result = crate::tokio_rt::run_tokio(async move {
                let _guard = command_lock.lock().await;
                if queue_request_epoch_source.load(Ordering::Relaxed) != queue_request_epoch {
                    return Ok(false);
                }
                jellyfin
                    .syncplay_set_queue(
                        &server_url,
                        std::slice::from_ref(&queue_item_id),
                        0,
                        position_ticks,
                        &token,
                    )
                    .await?;
                Ok(true)
            })
            .await;
            let queued = this.update(cx, |state, cx| {
                if state.syncplay_group.as_ref().map(|group| &group.group_id) != Some(&group_id)
                    || state.syncplay_queue_request_epoch.load(Ordering::Relaxed)
                        != queue_request_epoch
                {
                    return false;
                }
                match result {
                    Ok(false) => false,
                    Ok(true) => {
                        on_queued(state, cx);
                        true
                    }
                    Err(error) => {
                        if state.syncplay_pending_local_item_id.as_deref() == Some(item_id.as_str())
                        {
                            state.syncplay_pending_local_item_id = None;
                        }
                        state.show_toast(
                            trf(
                                "SyncPlay failed: {}",
                                &[&crate::backend::jellyfin::user_facing_error(&error)],
                            ),
                            true,
                            cx,
                        );
                        false
                    }
                }
            });
            if !matches!(queued, Ok(true)) {
                return;
            }
            cx.background_executor().timer(Duration::from_secs(8)).await;
            let _ = this.update(cx, |state, cx| {
                if state.syncplay_group.as_ref().map(|group| &group.group_id) == Some(&group_id)
                    && state.syncplay_queue_request_epoch.load(Ordering::Relaxed)
                        == queue_request_epoch
                    && state.syncplay_pending_local_item_id.as_deref() == Some(item_id.as_str())
                {
                    state.syncplay_pending_local_item_id = None;
                    state.show_toast(
                        tr("SyncPlay queue update was not received; other devices may not switch"),
                        true,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(crate) fn send_syncplay_command_for_item(
        &mut self,
        item: &MediaItem,
        command: &'static str,
        position_secs: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.syncplay_group.as_ref() else {
            return;
        };
        if self.syncplay_item_id.as_deref() != Some(item.id.as_str()) {
            return;
        }
        let Some(item_session) = self.session_for_item(item) else {
            self.show_toast(tr("The server this title is on isn't connected"), true, cx);
            return;
        };
        let Some(active_session) = self.active_session.as_ref() else {
            self.show_toast(tr("Connect to a server first"), true, cx);
            return;
        };
        if item_session.user_id != active_session.user_id
            || !server_urls_equal(&item_session.server_url, &active_session.server_url)
        {
            self.show_toast(
                tr("SyncPlay requires playback on the active Jellyfin server"),
                true,
                cx,
            );
            return;
        }

        let server_url = item_session.server_url.clone();
        let token = item_session.token.clone();
        let group_id = group.group_id.clone();
        let jellyfin = self.jellyfin.clone();
        let command_lock = self.syncplay_command_lock.clone();
        let position_ticks = position_secs.map(|secs| (secs.max(0.0) * 10_000_000.0) as i64);
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                let _guard = command_lock.lock().await;
                jellyfin
                    .syncplay_playback_command(&server_url, command, position_ticks, &token)
                    .await
            })
            .await;
            if let Err(error) = result {
                let _ = this.update(cx, |state, cx| {
                    if state.syncplay_group.as_ref().map(|group| &group.group_id) == Some(&group_id)
                    {
                        state.show_toast(
                            trf(
                                "SyncPlay failed: {}",
                                &[&crate::backend::jellyfin::user_facing_error(&error)],
                            ),
                            true,
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn report_syncplay_status_for_item(
        &mut self,
        item: &MediaItem,
        playlist_item_id: &str,
        buffering: bool,
        position_secs: f64,
        is_playing: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(group) = self.syncplay_group.as_ref() else {
            return false;
        };
        if !self.syncplay_clock_ready
            || self.syncplay_playlist_item_id.as_deref() != Some(playlist_item_id)
            || self.syncplay_item_id.as_deref() != Some(item.id.as_str())
        {
            return false;
        }
        let Some(item_session) = self.session_for_item(item) else {
            return false;
        };
        let Some(active_session) = self.active_session.as_ref() else {
            return false;
        };
        if item_session.user_id != active_session.user_id
            || !server_urls_equal(&item_session.server_url, &active_session.server_url)
        {
            return false;
        }

        let server_url = item_session.server_url.clone();
        let token = item_session.token.clone();
        let group_id = group.group_id.clone();
        let playlist_item_id = playlist_item_id.to_string();
        let jellyfin = self.jellyfin.clone();
        let server_time_offset_ms = self.syncplay_server_time_offset_ms;
        let position_ticks = (position_secs.max(0.0) * 10_000_000.0) as i64;
        log::info!(
            "[SyncPlay] reporting group_id={} status={} playlist_item_id={} position_ticks={} is_playing={}",
            group.group_id,
            if buffering { "buffering" } else { "ready" },
            playlist_item_id,
            position_ticks,
            is_playing
        );
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin
                    .syncplay_playback_status(
                        &server_url,
                        buffering,
                        position_ticks,
                        is_playing,
                        &playlist_item_id,
                        server_time_offset_ms,
                        &token,
                    )
                    .await
            })
            .await;
            if let Err(error) = result {
                let _ = this.update(cx, |state, cx| {
                    if state.syncplay_group.as_ref().map(|group| &group.group_id) == Some(&group_id)
                    {
                        state.show_toast(
                            trf(
                                "SyncPlay failed: {}",
                                &[&crate::backend::jellyfin::user_facing_error(&error)],
                            ),
                            true,
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
        true
    }

    pub fn refresh_syncplay_groups(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session.clone() else {
            return;
        };
        let jellyfin = self.jellyfin.clone();
        self.syncplay_groups_loading = true;
        let server_url = session.server_url;
        let token = session.token;
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin.syncplay_groups(&server_url, &token).await
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.syncplay_groups_loading = false;
                match result {
                    Ok(groups) => state.syncplay_groups = groups,
                    Err(error) => state.show_toast(
                        trf(
                            "SyncPlay failed: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&error)],
                        ),
                        true,
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn join_syncplay_group(&mut self, group: SyncPlayGroupInfo, cx: &mut Context<Self>) {
        if self.syncplay_action_pending {
            return;
        }
        let Some(session) = self.active_session.clone() else {
            return;
        };
        let jellyfin = self.jellyfin.clone();
        self.syncplay_groups_loading = true;
        self.syncplay_action_pending = true;
        let previous_group = self.syncplay_group.clone();
        self.set_syncplay_group(Some(group.clone()), cx);
        self.update_active_syncplay_view(cx);
        let server_url = session.server_url;
        let token = session.token;
        let group_id = group.group_id.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin
                    .syncplay_join_group(&server_url, &group_id, &token)
                    .await?;
                let groups = jellyfin.syncplay_groups(&server_url, &token).await;
                Ok::<_, anyhow::Error>(groups)
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.syncplay_groups_loading = false;
                state.syncplay_action_pending = false;
                match result {
                    Ok(groups_result) => {
                        let joined_group = groups_result
                            .as_ref()
                            .ok()
                            .and_then(|groups| {
                                groups
                                    .iter()
                                    .find(|candidate| candidate.group_id == group.group_id)
                                    .cloned()
                            })
                            .unwrap_or_else(|| group.clone());
                        state.set_syncplay_group(Some(joined_group), cx);
                        state.update_active_syncplay_view(cx);
                        match groups_result {
                            Ok(groups) => state.syncplay_groups = groups,
                            Err(error) => state.show_toast(
                                trf(
                                    "SyncPlay failed: {}",
                                    &[&crate::backend::jellyfin::user_facing_error(&error)],
                                ),
                                true,
                                cx,
                            ),
                        }
                    }
                    Err(error) => {
                        state.set_syncplay_group(previous_group.clone(), cx);
                        state.update_active_syncplay_view(cx);
                        state.show_toast(
                            trf(
                                "SyncPlay failed: {}",
                                &[&crate::backend::jellyfin::user_facing_error(&error)],
                            ),
                            true,
                            cx,
                        )
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_syncplay_group_for_item(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        if self.syncplay_group.is_some() || self.syncplay_action_pending {
            return;
        }
        let Some(account) = self.active_session.clone() else {
            return;
        };
        let Some(item_account) = self.session_for_item(&item) else {
            self.show_toast(
                tr("This item is not available on the active Jellyfin server"),
                true,
                cx,
            );
            return;
        };
        if item_account.user_id != account.user_id
            || !server_urls_equal(&item_account.server_url, &account.server_url)
        {
            self.show_toast(
                tr("This item is not available on the active Jellyfin server"),
                true,
                cx,
            );
            return;
        }

        let jellyfin = self.jellyfin.clone();
        let server_url = account.server_url;
        let token = account.token;
        let group_name = format!("{}'s Watch Party", account.username);
        let item_id = item.id;
        let start_position_ticks = item
            .playback_position_seconds
            .unwrap_or_default()
            .max(0)
            .saturating_mul(10_000_000);
        self.syncplay_groups_loading = true;
        self.syncplay_action_pending = true;
        cx.spawn(async move |this, cx| {
            let create_jellyfin = jellyfin.clone();
            let create_url = server_url.clone();
            let create_token = token.clone();
            let create_name = group_name.clone();
            let created = crate::tokio_rt::run_tokio(async move {
                create_jellyfin
                    .syncplay_create_group(&create_url, &create_name, &create_token)
                    .await
            })
            .await;
            let created = this.update(cx, |state, cx| match created {
                Ok(group) => {
                    state.set_syncplay_group(Some(group.clone()), cx);
                    state.update_active_syncplay_view(cx);
                    Ok(group)
                }
                Err(error) => {
                    state.syncplay_groups_loading = false;
                    state.syncplay_action_pending = false;
                    state.show_toast(
                        trf(
                            "SyncPlay failed: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&error)],
                        ),
                        true,
                        cx,
                    );
                    Err(())
                }
            });
            let Ok(group) = created else {
                return;
            };
            let Ok(group) = group else {
                return;
            };

            let queue_jellyfin = jellyfin.clone();
            let queue_url = server_url.clone();
            let queue_token = token.clone();
            let setup = crate::tokio_rt::run_tokio(async move {
                queue_jellyfin
                    .syncplay_set_queue(
                        &queue_url,
                        std::slice::from_ref(&item_id),
                        0,
                        start_position_ticks,
                        &queue_token,
                    )
                    .await
            })
            .await;
            if let Err(error) = setup {
                log::warn!("Could not set the new SyncPlay queue: {error:#}");
                let _ = crate::tokio_rt::run_tokio(async move {
                    jellyfin.syncplay_leave_group(&server_url, &token).await
                })
                .await;
                let _ = this.update(cx, |state, cx| {
                    state.set_syncplay_group(None, cx);
                    state.update_active_syncplay_view(cx);
                    state.syncplay_groups_loading = false;
                    state.syncplay_action_pending = false;
                    state.show_toast(
                        trf(
                            "SyncPlay failed: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&error)],
                        ),
                        true,
                        cx,
                    );
                    cx.notify();
                });
                return;
            }
            let _ = this.update(cx, |state, cx| {
                state.syncplay_groups_loading = false;
                state.syncplay_action_pending = false;
                state.syncplay_menu_open = true;
                state.set_syncplay_group(Some(group), cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn leave_syncplay_group(&mut self, cx: &mut Context<Self>) {
        if self.syncplay_action_pending {
            return;
        }
        let Some(session) = self.active_session.clone() else {
            return;
        };
        let jellyfin = self.jellyfin.clone();
        self.syncplay_groups_loading = true;
        self.syncplay_action_pending = true;
        let server_url = session.server_url;
        let token = session.token;
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin.syncplay_leave_group(&server_url, &token).await
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.syncplay_groups_loading = false;
                state.syncplay_action_pending = false;
                match result {
                    Ok(()) => {
                        state.set_syncplay_group(None, cx);
                        state.update_active_syncplay_view(cx);
                        state.refresh_syncplay_groups(cx);
                    }
                    Err(error) => state.show_toast(
                        trf(
                            "SyncPlay failed: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&error)],
                        ),
                        true,
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_remote_control(&mut self) {
        self.remote_control_generation = self.remote_control_generation.wrapping_add(1);
        if let Some(cancel) = self.remote_control_cancel.take() {
            let _ = cancel.send(());
        }
    }

    fn handle_remote_control(&mut self, command: RemoteControlCommand, cx: &mut Context<Self>) {
        match command {
            RemoteControlCommand::Play(request) => self.play_remote_item(request, cx),
            RemoteControlCommand::Playstate {
                command,
                seek_position_ticks,
            } => self.apply_remote_playstate(command, seek_position_ticks, cx),
            RemoteControlCommand::General(command) => {
                self.apply_remote_general_command(command, cx)
            }
            RemoteControlCommand::SyncPlay(command) => {
                if self.syncplay_group.is_some() && self.syncplay_command_scheduler.accept(&command)
                {
                    self.apply_syncplay_command(command, cx);
                }
            }
            RemoteControlCommand::SyncPlayQueue(update) => {
                self.apply_syncplay_queue_update(update, cx)
            }
            RemoteControlCommand::SyncPlayGroupChanged => {
                if self.syncplay_group.is_some() {
                    self.refresh_syncplay_groups(cx);
                }
            }
            RemoteControlCommand::SyncPlayGroupError(message) => {
                self.set_syncplay_group(None, cx);
                self.update_active_syncplay_view(cx);
                self.show_toast(tr(message), true, cx);
            }
            RemoteControlCommand::SyncPlayGroupLeft => {
                self.set_syncplay_group(None, cx);
                self.update_active_syncplay_view(cx);
            }
        }
    }

    fn apply_syncplay_queue_update(&mut self, update: SyncPlayQueueUpdate, cx: &mut Context<Self>) {
        if self.syncplay_group.is_none() {
            return;
        }
        let item_changed = self.syncplay_item_id
            != update
                .current_item
                .as_ref()
                .map(|item| item.item_id.clone());
        let playlist_item_changed = self.syncplay_playlist_item_id
            != update
                .current_item
                .as_ref()
                .and_then(|item| item.playlist_item_id.clone());
        let should_apply = syncplay_queue_update_requires_playback(
            update.reason.as_deref(),
            item_changed,
            playlist_item_changed,
        );
        if syncplay_queue_update_is_stale(
            update.last_update.as_deref(),
            self.syncplay_queue_last_update.as_deref(),
            should_apply,
        ) {
            return;
        }
        log::info!(
            "[SyncPlay] queue update group_id={} reason={} item_id={} playlist_item_id={}",
            self.syncplay_group
                .as_ref()
                .map(|group| group.group_id.as_str())
                .unwrap_or_default(),
            update.reason.as_deref().unwrap_or("unknown"),
            update
                .current_item
                .as_ref()
                .map(|item| item.item_id.as_str())
                .unwrap_or_default(),
            update
                .current_item
                .as_ref()
                .and_then(|item| item.playlist_item_id.as_deref())
                .unwrap_or_default()
        );
        let reposition_current_item = matches!(
            update.reason.as_deref(),
            Some("NewPlaylist" | "SetCurrentItem" | "NextItem" | "PreviousItem")
        ) || item_changed
            || playlist_item_changed;
        let queued_item_id = update
            .current_item
            .as_ref()
            .map(|item| item.item_id.as_str());
        let locally_starting_item = self
            .syncplay_pending_local_item_id
            .as_deref()
            .is_some_and(|item_id| Some(item_id) == queued_item_id);
        if locally_starting_item {
            self.syncplay_pending_local_item_id = None;
        }
        self.set_syncplay_queue_item(update.current_item.as_ref(), update.last_update, cx);
        if let Some(command) = self.pending_syncplay_command.take() {
            self.apply_syncplay_command(command, cx);
        }
        if should_apply
            && !locally_starting_item
            && let Some(request) = update.current_item
        {
            self.play_syncplay_item(request, reposition_current_item, cx);
        }
    }

    fn play_syncplay_item(
        &mut self,
        request: RemotePlayRequest,
        reposition_current_item: bool,
        cx: &mut Context<Self>,
    ) {
        let current_item_id = self
            .active_pip_session
            .as_ref()
            .map(|session| session.item.id.clone())
            .or_else(|| {
                self.active_inbuilt_player.clone().and_then(|view| {
                    view.update(cx, |view, _| {
                        view.media_session().map(|session| session.item.id.clone())
                    })
                })
            });
        if current_item_id.as_deref() == Some(request.item_id.as_str()) {
            let position = request.start_position_ticks.max(0) as f64 / 10_000_000.0;
            if reposition_current_item {
                if let Some(session) = self.active_pip_session.as_ref() {
                    PlaybackController::new(session.player.clone()).seek(position);
                } else if let Some(view) = self.active_inbuilt_player.clone() {
                    let _ = view.update(cx, |view, _| {
                        if let Some(session) = view.media_session() {
                            PlaybackController::new(session.player.clone()).seek(position);
                        }
                    });
                }
            }
            return;
        }
        self.play_remote_item(request, cx);
    }

    fn apply_syncplay_command(&mut self, command: SyncPlayCommand, cx: &mut Context<Self>) {
        if self.syncplay_group.is_none() {
            return;
        }
        if !self.syncplay_clock_ready {
            self.pending_syncplay_command = Some(command);
            return;
        }
        if let Some(playlist_item_id) = command.playlist_item_id.as_deref()
            && self.syncplay_playlist_item_id.as_deref() != Some(playlist_item_id)
        {
            return;
        }
        let player = self
            .active_pip_session
            .as_ref()
            .map(|session| session.player.clone())
            .or_else(|| {
                self.active_inbuilt_player.clone().and_then(|view| {
                    view.update(cx, |view, _| {
                        view.media_session().map(|session| session.player.clone())
                    })
                })
            });
        let Some(player) = player else {
            if command.playlist_item_id.is_some() {
                self.pending_syncplay_command = Some(command);
            }
            return;
        };
        let controller = PlaybackController::new(player);
        if let Some(playlist_item_id) = command.playlist_item_id.as_deref() {
            let active_playlist_item_id = self
                .active_pip_session
                .as_ref()
                .and_then(|session| session.syncplay_playlist_item_id.clone())
                .or_else(|| {
                    self.active_inbuilt_player.as_ref().and_then(|view| {
                        view.update(cx, |view, _| {
                            view.media_session()
                                .and_then(|session| session.syncplay_playlist_item_id.clone())
                        })
                    })
                });
            if active_playlist_item_id.as_deref() != Some(playlist_item_id) {
                self.pending_syncplay_command = Some(command);
                return;
            }
        }
        if command.playlist_item_id.is_none() && self.syncplay_playlist_item_id.is_none() {
            return;
        }

        let expected_paused = match command.command.as_str() {
            "Pause" | "Stop" => Some(true),
            "Play" | "Unpause" => Some(false),
            _ => None,
        };
        if let (Some(expected_paused), Some(view)) =
            (expected_paused, self.active_inbuilt_player.clone())
        {
            let _ = view.update(cx, |view, _| {
                view.set_syncplay_expected_paused(expected_paused);
            });
        }

        let command_epoch = self
            .syncplay_command_epoch
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let command_epoch_source = self.syncplay_command_epoch.clone();
        let now = chrono::Utc::now().timestamp_millis();
        let server_time_offset_ms = self.syncplay_server_time_offset_ms;
        let when_ms = command
            .when
            .as_deref()
            .and_then(|when| chrono::DateTime::parse_from_rfc3339(when).ok())
            .map(|when| when.timestamp_millis());
        let delay_ms = syncplay_command_delay_ms(when_ms, now, server_time_offset_ms);
        let position_ticks = command.position_ticks;
        let command_name = command.command;
        let group_id = self
            .syncplay_group
            .as_ref()
            .map(|group| group.group_id.clone())
            .unwrap_or_default();
        log::info!(
            "[SyncPlay] command scheduled group_id={} command={} when={} delay_ms={} clock_offset_ms={}",
            group_id,
            command_name,
            command.when.as_deref().unwrap_or("immediate"),
            delay_ms,
            server_time_offset_ms
        );

        crate::tokio_rt::runtime().handle().spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            if command_epoch_source.load(Ordering::Relaxed) != command_epoch {
                return;
            }
            let server_now_ms = chrono::Utc::now()
                .timestamp_millis()
                .saturating_add(server_time_offset_ms);
            let position_secs = syncplay_command_position_secs(
                &command_name,
                position_ticks,
                when_ms,
                server_now_ms,
            );
            log::info!(
                "[SyncPlay] executing group_id={} command={} position_secs={:?}",
                group_id,
                command_name,
                position_secs
            );
            if let Some(position) = position_secs
                && matches!(command_name.as_str(), "Play" | "Unpause")
            {
                controller.seek(position);
            }
            match command_name.as_str() {
                "Play" | "Unpause" => controller.play(),
                "Pause" => {
                    if let Some(position) = position_secs {
                        controller.seek(position);
                    }
                    controller.pause();
                }
                "Seek" => {
                    if let Some(position) = position_secs {
                        controller.seek(position);
                    }
                }
                "Stop" => controller.stop(),
                _ => {}
            }
        });
    }

    fn play_remote_item(&mut self, request: RemotePlayRequest, cx: &mut Context<Self>) {
        let Some(session) = self.active_session.clone() else {
            return;
        };
        let jellyfin = self.jellyfin.clone();
        let generation = self.remote_control_generation;
        let item_id = request.item_id.clone();
        let syncplay_queue_item = request.playlist_item_id.is_some();
        let server_url = session.server_url.clone();
        let user_id = session.user_id.clone();
        let token = session.token.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let item_result = crate::tokio_rt::run_tokio(async move {
                let raw = jellyfin
                    .get_item_details(&server_url, &user_id, &item_id, &token)
                    .await?;
                anyhow::ensure!(
                    raw["Id"].as_str().is_some_and(|id| !id.is_empty()),
                    "Jellyfin returned an invalid item"
                );
                let item = normalize_jellyfin_item(&raw, &server_url);
                anyhow::ensure!(
                    item.media_type.as_deref().is_some_and(|kind| [
                        "Movie",
                        "Episode",
                        "Video",
                        "Audio",
                        "MusicVideo",
                        "Series"
                    ]
                    .iter()
                    .any(|supported| kind.eq_ignore_ascii_case(supported))),
                    "This item type cannot be cast to the desktop player"
                );
                Ok::<_, anyhow::Error>(item)
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                if state.remote_control_generation != generation {
                    return;
                }
                let mut item = match item_result {
                    Ok(item) => item,
                    Err(error) => {
                        state.show_toast(
                            trf("Remote playback failed: {}", &[&error.to_string()]),
                            true,
                            cx,
                        );
                        return;
                    }
                };
                item.origin_user_id = Some(session.user_id.clone());
                item.origin_server_id = Some(state.origin_tag_for_session(&session).server_id);
                item.playback_position_seconds = (request.start_position_ticks > 0)
                    .then_some(request.start_position_ticks / 10_000_000);

                let source_override =
                    match request.media_source_id.as_deref() {
                        Some(source_id) => match item.media_sources.as_deref().and_then(|sources| {
                            sources.iter().find(|source| source.id == source_id)
                        }) {
                            Some(source) => Some(source.key()),
                            None => {
                                state.show_toast(
                                    tr("The requested media version is no longer available"),
                                    true,
                                    cx,
                                );
                                return;
                            }
                        },
                        None => None,
                    };
                let subtitle_override = request
                    .subtitle_stream_index
                    .map(|index| (index >= 0).then_some(index));
                let resume = request.start_position_ticks > 0;
                if item
                    .media_type
                    .as_deref()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("Series"))
                {
                    state.play_item(
                        item,
                        source_override,
                        request.audio_stream_index,
                        subtitle_override,
                        resume,
                        cx,
                    );
                } else if item
                    .media_type
                    .as_deref()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("Audio"))
                {
                    state.start_music_track_at(
                        vec![item],
                        0,
                        false,
                        Vec::new(),
                        MusicRepeatMode::Off,
                        false,
                        false,
                        source_override,
                        request.audio_stream_index,
                        resume,
                        cx,
                    );
                } else {
                    let mut mpv_settings = state.mpv_settings.clone();
                    mpv_settings.playback_mode = PlaybackEngineMode::Inbuilt;
                    let media_prefs = state.media_prefs.clone();
                    state.spawn_mpv_for_item(
                        item,
                        source_override,
                        request.audio_stream_index,
                        subtitle_override,
                        resume,
                        media_prefs,
                        mpv_settings,
                        None,
                        syncplay_queue_item,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn apply_remote_playstate(
        &mut self,
        command: RemotePlaystateCommand,
        seek_position_ticks: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.active_pip_session.clone() {
            let player = session.player.clone();
            if self.syncplay_group.is_some() {
                let syncplay_command = match &command {
                    RemotePlaystateCommand::Pause => Some(("Pause", None)),
                    RemotePlaystateCommand::Unpause => Some(("Unpause", None)),
                    RemotePlaystateCommand::PlayPause => Some((
                        if player.snapshot().paused {
                            "Unpause"
                        } else {
                            "Pause"
                        },
                        None,
                    )),
                    RemotePlaystateCommand::Seek => {
                        seek_position_ticks.map(|ticks| ("Seek", Some(ticks as f64 / 10_000_000.0)))
                    }
                    RemotePlaystateCommand::Rewind => {
                        Some(("Seek", Some(player.snapshot().position_secs - 10.0)))
                    }
                    RemotePlaystateCommand::FastForward => {
                        Some(("Seek", Some(player.snapshot().position_secs + 30.0)))
                    }
                    RemotePlaystateCommand::PreviousTrack => Some(("Seek", Some(0.0))),
                    RemotePlaystateCommand::Stop => Some(("Stop", None)),
                    RemotePlaystateCommand::NextTrack => None,
                };
                if let Some((syncplay_command, position)) = syncplay_command {
                    self.send_syncplay_command_for_item(
                        &session.item,
                        syncplay_command,
                        position,
                        cx,
                    );
                }
                return;
            }
            match command {
                RemotePlaystateCommand::Pause => player.set_paused(true),
                RemotePlaystateCommand::Unpause => player.set_paused(false),
                RemotePlaystateCommand::PlayPause => player.toggle_pause(),
                RemotePlaystateCommand::Seek => {
                    if let Some(ticks) = seek_position_ticks {
                        player.seek_absolute(ticks as f64 / 10_000_000.0);
                    }
                }
                RemotePlaystateCommand::Rewind => player.seek_relative(-10.0),
                RemotePlaystateCommand::FastForward => player.seek_relative(30.0),
                RemotePlaystateCommand::PreviousTrack => player.seek_absolute(0.0),
                RemotePlaystateCommand::NextTrack => {}
                RemotePlaystateCommand::Stop => self.close_active_pip_window(true, cx),
            }
            cx.notify();
            return;
        }
        if let Some(view) = self.active_inbuilt_player.clone() {
            if command == RemotePlaystateCommand::Stop {
                if self.syncplay_group.is_some() {
                    let item = view.update(cx, |view, _| {
                        view.media_session().map(|session| session.item.clone())
                    });
                    if let Some(item) = item {
                        self.send_syncplay_command_for_item(&item, "Stop", None, cx);
                    }
                } else {
                    cx.defer(move |app| {
                        let _ = view.update(app, |view, cx| view.close_player(None, cx));
                    });
                }
            } else {
                let _ = view.update(cx, |view, cx| {
                    view.apply_remote_playstate(command, seek_position_ticks, cx)
                });
            }
            return;
        }
        if self.music_player.is_some() {
            if matches!(
                &command,
                RemotePlaystateCommand::NextTrack | RemotePlaystateCommand::PreviousTrack
            ) {
                match command {
                    RemotePlaystateCommand::NextTrack => self.music_next_track(false, cx),
                    RemotePlaystateCommand::PreviousTrack => self.music_prev_track(cx),
                    _ => unreachable!(),
                }
                return;
            }
        }
        if let Some(music) = self.music_player.as_ref() {
            let player = music.player.clone();
            match command {
                RemotePlaystateCommand::Pause => player.set_paused(true),
                RemotePlaystateCommand::Unpause => player.set_paused(false),
                RemotePlaystateCommand::PlayPause => player.toggle_pause(),
                RemotePlaystateCommand::Seek => {
                    if let Some(ticks) = seek_position_ticks {
                        player.seek_absolute(ticks as f64 / 10_000_000.0);
                    }
                }
                RemotePlaystateCommand::Rewind => player.seek_relative(-10.0),
                RemotePlaystateCommand::FastForward => player.seek_relative(30.0),
                RemotePlaystateCommand::PreviousTrack | RemotePlaystateCommand::NextTrack => {}
                RemotePlaystateCommand::Stop => self.stop_music_player(cx),
            }
            cx.notify();
        }
    }

    fn apply_remote_general_command(
        &mut self,
        command: RemoteGeneralCommand,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.active_pip_session.as_ref() {
            if !matches!(command, RemoteGeneralCommand::SetSubtitleStreamIndex(_)) {
                apply_remote_general_to_player(&session.player, command);
            }
            cx.notify();
        } else if let Some(view) = self.active_inbuilt_player.clone() {
            let _ = view.update(cx, |view, cx| {
                view.apply_remote_general_command(command, cx)
            });
        } else {
            match command {
                RemoteGeneralCommand::SetVolume(volume) => self.music_set_volume(volume, cx),
                RemoteGeneralCommand::Mute(muted) => {
                    self.music_muted = muted;
                    if let Some(music) = self.music_player.as_ref() {
                        music.player.set_muted(muted);
                    }
                    cx.notify();
                }
                RemoteGeneralCommand::ToggleMute => self.music_toggle_mute(cx),
                RemoteGeneralCommand::SetSubtitleStreamIndex(_) => {}
            }
        }
    }

    pub fn active_view_category(&self) -> ViewCategory {
        if self.active_view_id == "home" {
            return ViewCategory::Home;
        }
        if self.active_view_id == "discover" {
            return ViewCategory::Discover;
        }
        if self.active_view_id == "downloads" {
            return ViewCategory::Downloads;
        }
        if let Some(v) = self
            .library_views
            .iter()
            .find(|v| v.id == self.active_view_id)
        {
            classify_library(v)
        } else {
            ViewCategory::Home
        }
    }

    pub fn show_toast(
        &mut self,
        message: impl Into<String>,
        is_error: bool,
        cx: &mut Context<Self>,
    ) {
        self.push_toast(message.into(), is_error, None, cx);
    }

    /// A toast with a button. It stays up longer, to leave time to use it.
    pub fn show_toast_with_action(
        &mut self,
        message: impl Into<String>,
        action: ToastAction,
        cx: &mut Context<Self>,
    ) {
        self.push_toast(message.into(), false, Some(action), cx);
    }

    fn push_toast(
        &mut self,
        message: String,
        is_error: bool,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) {
        self.next_toast_id += 1;
        let toast_id = self.next_toast_id;
        self.toast = Some(ToastMessage {
            id: toast_id,
            message,
            is_error,
            action,
        });
        cx.notify();

        let shown_ms = if action.is_some() { 7000 } else { 3500 };
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(shown_ms))
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.toast.as_ref().map(|t| t.id) == Some(toast_id) {
                    state.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn tick_connectivity_monitor(&mut self, cx: &mut Context<Self>) {
        if !self.is_loading_content && !self.is_initializing && self.active_session.is_some() {
            self.tick_federation_members(crate::http::take_network_trouble(), cx);
        }
        if self.active_session.is_some()
            && self.server_online
            && self
                .download_reconcile_last_at
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(5 * 60))
        {
            self.reconcile_downloads(cx);
        }
    }

    pub fn persist_from_cache(&mut self) {
        self.saved_servers = self
            .cache
            .get_saved_servers()
            .unwrap_or_default()
            .into_iter()
            .filter(|server| server.matches_url(crate::backend::REQUIRED_JELLYFIN_URL))
            .collect();
        self.saved_profiles = self
            .cache
            .get_saved_profiles()
            .unwrap_or_default()
            .into_iter()
            .filter(|profile| {
                server_urls_equal(&profile.server_url, crate::backend::REQUIRED_JELLYFIN_URL)
            })
            .collect();
        // Removing a profile or server also drops the shows it took off Next Up.
        self.next_up_hidden = self.cache.get_hidden_next_up();
    }

    pub fn endpoints_for_session(
        &self,
        session: &JellyfinSession,
    ) -> (Option<String>, Option<String>) {
        if let Some(srv) = self
            .saved_servers
            .iter()
            .find(|s| s.matches_url(&session.server_url))
        {
            let (mut l, mut r) = srv.normalized_endpoints();
            let active = normalize_server_url(&session.server_url);
            if !active.is_empty() && !srv.matches_url(&active) {
                if is_probable_local_url(&active) && l.is_none() {
                    l = Some(active);
                } else if r.is_none() {
                    r = Some(active);
                }
            }
            return (l, r);
        }
        let mut temp = JellyfinServer {
            id: session.server_id.clone().unwrap_or_default(),
            name: session.server_name.clone().unwrap_or_default(),
            url: session.server_url.clone(),
            local_url: session.local_url.clone(),
            remote_url: session.remote_url.clone(),
            last_connected: None,
            last_user_id: None,
            last_username: None,
            ping_ms: None,
            version: None,
        };
        if temp.local_url.is_none() && temp.remote_url.is_none() {
            let clean = normalize_server_url(&temp.url);
            if is_probable_local_url(&clean) {
                temp.local_url = Some(clean);
            } else if !clean.is_empty() {
                temp.remote_url = Some(clean);
            }
        }
        temp.normalized_endpoints()
    }

    /// Open Profiles & Servers, on signing in to `sign_in_to` (a saved server's address) if
    /// given.
    pub fn open_profile_switcher(&mut self, sign_in_to: Option<String>, cx: &mut Context<Self>) {
        self.active_modal = Some(ActiveModal::ProfileSwitcher { sign_in_to });
        cx.notify();
    }

    /// Whether the top bar says Offline: set by the connectivity monitor after failed probes
    /// (with several servers, only when none can be reached), and not while the first answer
    /// after signing in or switching is still on its way.
    pub fn shows_offline(&self) -> bool {
        self.active_session.is_some()
            && !self.any_server_online()
            && !self.is_initializing
            && !(self.is_loading_content && !self.content_load_failed)
    }

    pub fn server_display_label(&self, server: &JellyfinServer) -> String {
        let duplicate_name = self
            .saved_servers
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(&server.name))
            .count()
            > 1;
        if duplicate_name {
            let host = server_host_label(&server.url);
            if self.saved_servers.iter().any(|s| {
                s.id != server.id
                    && s.name.eq_ignore_ascii_case(&server.name)
                    && server_host_label(&s.url) == host
            }) {
                return format!("{} ({})", server.name, server.url);
            }
            if !host.is_empty() {
                return format!("{} ({})", server.name, host);
            }
        }
        server.name.clone()
    }

    pub fn active_server_display_label(&self) -> String {
        if let Some(sess) = self.active_session.as_ref() {
            if let Some(srv) = self
                .saved_servers
                .iter()
                .find(|s| s.matches_url(&sess.server_url))
            {
                let base = self.server_display_label(srv);
                if srv.has_dual_endpoints() {
                    let clean_base = base
                        .strip_suffix(" (Local)")
                        .or_else(|| base.strip_suffix(" (Remote)"))
                        .or_else(|| base.strip_suffix(" (local)"))
                        .or_else(|| base.strip_suffix(" (remote)"))
                        .unwrap_or(&base);
                    let route = if srv.is_endpoint_local(&sess.server_url) {
                        tr("Local")
                    } else {
                        tr("Remote")
                    };
                    return format!("{} · {}", clean_base, route);
                }
                return base;
            }
            let name = sess
                .server_name
                .clone()
                .unwrap_or_else(|| "Jellyfin".to_string());
            let duplicate_name = self
                .saved_servers
                .iter()
                .any(|s| !s.matches_url(&sess.server_url) && s.name.eq_ignore_ascii_case(&name));
            if duplicate_name {
                let host = server_host_label(&sess.server_url);
                if !host.is_empty() {
                    return format!("{} ({})", name, host);
                }
            }
            return name;
        }
        self.saved_servers
            .first()
            .map(|s| self.server_display_label(s))
            .unwrap_or_else(|| "Jellyfin".to_string())
    }

    pub fn clear_server_session_content(&mut self, cx: &mut Context<Self>) {
        // Closing players report to the original server without starting new writes.
        self.federated_sessions.clear();
        self.pip_release_sub = None;
        if let Some(prev_player) = self.active_inbuilt_player.take()
            && let Some((prev_sess, live_snap)) =
                prev_player.update(cx, |v, cx| v.close_from_state(cx))
        {
            self.stop_inbuilt_session(&prev_sess, &live_snap, false, cx);
        }
        if let Some(prev_pip) = self.active_pip_session.take() {
            let live_snap = prev_pip.player.snapshot();
            prev_pip.player.shutdown();
            self.stop_inbuilt_session(&prev_pip, &live_snap, false, cx);
        }
        if let Some(prev_win) = self.active_pip_window.take() {
            cx.defer(move |app| {
                let _ = prev_win.update(app, |_, win, _| {
                    win.remove_window();
                });
            });
        }
        self.server_online = false;
        self.server_ping_ms = None;
        self.user_is_admin = None;
        self.public_users_cache.clear();
        crate::ui::widgets::media_card::set_server_badges(false);
        self.live_tv_channels.clear();
        self.live_tv_loaded_at = None;
        self.live_tv_error = None;
        self.live_tv_tuning = None;
        self.live_tv_loading = false;
        self.is_initializing = false;
        self.details_fetch_failed = false;
        self.details_episode_search.clear();
        self.details_season_dropdown_open = false;
        self.content_load_failed = false;
        self.active_view_id = "home".to_owned();
        // Another profile's libraries must not stand in for this one's.
        self.federation_snapshots.clear();
        self.library_views.clear();
        self.hero_items.clear();
        self.hero_index = 0;
        self.prev_hero_index = None;
        self.hero_transition_epoch = 0;
        self.hero_changed_at = None;
        self.hero_elapsed_ms = 0;
        self.hero_hover_mask = 0;
        self.hero_hovered = false;
        self.continue_watching.clear();
        self.next_up_shows.clear();
        self.row_removal = None;
        self.recently_added.clear();
        self.recently_added_movies.clear();
        self.recently_added_shows.clear();
        self.movies_catalog.clear();
        self.shows_catalog.clear();
        self.youtube_catalog.clear();
        self.library_items.clear();
        self.library_loading.clear();
        self.movies_filter = CatalogFilterMode::All;
        self.movies_genre = None;
        self.shows_filter = CatalogFilterMode::All;
        self.shows_genre = None;
        self.custom_filter = CatalogFilterMode::All;
        self.custom_genre = None;
        self.youtube_search.clear();
        self.clear_scoped_catalogs();
        if let Some(mp) = self.music_player.take() {
            let snap = mp.player.snapshot();
            mp.player.shutdown();
            let pos = effective_playback_stop_secs(
                snap.position_secs,
                snap.duration_secs,
                snap.file_loaded,
                snap.eof_reached,
                mp.reporter.initial_position_secs(),
            );
            if let Some(fut) = mp.reporter.stop_future(pos) {
                crate::tokio_rt::runtime().spawn(async move {
                    let _ = fut.await;
                });
            }
        }
        self.selected_media_for_details = None;
        self.details_loading = false;
        self.details_seasons.clear();
        self.selected_season_id = None;
        self.details_episodes.clear();
        self.details_episodes_loading = false;
        self.selected_source = None;
        self.selected_audio_stream_index = None;
        self.selected_subtitle_stream_index = None;
        self.details_more_menu_open = false;
        self.context_menu = None;
        self.open_sort_dropdown = None;
        self.nav_back_stack.clear();
        self.nav_forward_stack.clear();
        self.recent_scroll_offset = 0.0;
    }

    pub fn activate_session(&mut self, session: JellyfinSession, cx: &mut Context<Self>) {
        let clean_url = normalize_server_url(&session.server_url);
        let switching_endpoint = self
            .active_session
            .as_ref()
            .map(|prev| !server_urls_equal(&prev.server_url, &clean_url))
            .unwrap_or(true);

        let mut norm_session = session;
        norm_session.server_url = clean_url.clone();
        if let Some(existing_srv) = self
            .saved_servers
            .iter()
            .find(|s| s.matches_url(&clean_url))
        {
            let (l, r) = existing_srv.normalized_endpoints();
            if norm_session.local_url.is_none() {
                norm_session.local_url = l;
            }
            if norm_session.remote_url.is_none() {
                norm_session.remote_url = r;
            }
        }

        if switching_endpoint {
            self.server_ping_ms = None;
            self.server_version = None;
        }

        let now_iso = chrono::Utc::now().to_rfc3339();
        let candidate_server = JellyfinServer {
            id: norm_session
                .server_id
                .clone()
                .unwrap_or_else(|| clean_url.clone()),
            name: norm_session
                .server_name
                .clone()
                .unwrap_or_else(|| "Jellyfin Server".to_string()),
            url: clean_url.clone(),
            local_url: norm_session.local_url.clone(),
            remote_url: norm_session.remote_url.clone(),
            last_connected: Some(now_iso),
            last_user_id: Some(norm_session.user_id.clone()),
            last_username: Some(norm_session.username.clone()),
            ping_ms: None,
            version: None,
        };
        if let Ok(saved_server) = self.cache.upsert_server_endpoints(
            &candidate_server,
            norm_session.server_id.as_deref(),
            true,
        ) {
            norm_session.server_name = Some(saved_server.name);
            norm_session.local_url = saved_server.local_url;
            norm_session.remote_url = saved_server.remote_url;
            if self.server_version.is_none() {
                self.server_version = saved_server.version;
            }
        } else {
            self.show_toast(
                tr("Could not verify the saved server. Check its addresses."),
                true,
                cx,
            );
            return;
        }

        if self
            .cache
            .save_profile(
                &norm_session.server_url,
                &norm_session.user_id,
                &norm_session.username,
                &norm_session.token,
                norm_session.server_name.as_deref(),
                norm_session.server_id.as_deref(),
                norm_session.primary_image_tag.as_deref(),
            )
            .is_err()
            || self.cache.set_active_session(Some(&norm_session)).is_err()
        {
            self.show_toast(tr("Could not save the signed-in profile"), true, cx);
            return;
        }

        self.content_generation = self.content_generation.wrapping_add(1);
        self.clear_server_session_content(cx);
        self.active_session = Some(norm_session.clone());
        self.start_remote_control(norm_session.clone(), cx);
        self.read_profile_links();
        self.session_auth_failed = false;
        self.media_prefs = self
            .cache
            .get_user_media_prefs(&norm_session.server_url, &norm_session.user_id);
        self.home_prefs = self
            .cache
            .get_user_home_prefs(&norm_session.server_url, &norm_session.user_id);
        crate::ui::theme::set_active_font_scale(self.home_prefs.font_scale.factor());
        self.active_view_id = "home".to_string();
        self.active_modal = None;
        self.persist_from_cache();
        self.load_content(cx);
        cx.notify();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.content_generation = self.content_generation.wrapping_add(1);
        self.offline_playback = None;
        self.stop_remote_control();
        if let Some(sess) = self.session_for_origin(None) {
            let jf = self.jellyfin.clone();
            let u = sess.server_url.clone();
            let t = sess.token.clone();
            cx.spawn(async move |_: WeakEntity<Self>, _cx| {
                let _ = crate::tokio_rt::run_tokio(async move { jf.logout_session(&u, &t).await })
                    .await;
            })
            .detach();
        }
        let delete_failed = self.active_session.as_ref().is_some_and(|sess| {
            self.cache
                .delete_profile(Some(&sess.server_url), &sess.user_id)
                .is_err()
        });
        if self.cache.set_active_session(None).is_err() || delete_failed {
            self.show_toast(
                tr("Could not remove the saved sign-in from this device"),
                true,
                cx,
            );
        }
        self.active_session = None;
        self.read_profile_links();
        self.session_auth_failed = false;
        self.user_is_admin = None;
        self.server_ping_ms = None;
        self.server_version = None;
        self.is_loading_content = false;
        self.clear_server_session_content(cx);
        self.home_prefs = crate::backend::models::UserHomePreferences::default();
        self.persist_from_cache();
        if self.saved_servers.is_empty() {
            self.active_modal = Some(ActiveModal::StartupWizard);
            cx.notify();
        } else {
            self.open_profile_switcher(None, cx);
        }
    }

    /// Load the Home rows and catalogs from every server being shown (just the signed-in one
    /// unless the Unified Library is on), each failing over between its LAN and remote address.
    pub fn load_content(&mut self, cx: &mut Context<Self>) {
        if self.active_session.is_none() || self.session_auth_failed {
            return;
        }
        self.reconcile_downloads(cx);
        self.rebuild_federation_pool();
        let req_gen = self.content_generation;
        self.is_loading_content = true;
        let jf = self.jellyfin.clone();
        self.load_epoch = self.load_epoch.wrapping_add(1);
        let epoch = self.load_epoch;
        let targets = self.member_targets();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            use futures::StreamExt;
            let mut pending = targets
                .into_iter()
                .map(|target| {
                    crate::tokio_rt::run_tokio(federation::load_member_snapshot(jf.clone(), target))
                })
                .collect::<futures::stream::FuturesUnordered<_>>();
            while let Some(snap) = pending.next().await {
                if !this
                    .update(cx, |state, cx| {
                        if state.content_generation != req_gen || state.load_epoch != epoch {
                            return false;
                        }
                        state.is_loading_content = !pending.is_empty();
                        state.apply_member_snapshot(snap, cx);
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Load the Music tab from every server whose music library it shows.
    pub fn load_music_catalog(&mut self, cx: &mut Context<Self>) {
        if self.active_session.is_none() {
            return;
        }
        let req_gen = self.content_generation;
        let view_epoch = self.view_epoch;
        let Some(view) = self
            .active_library_view()
            .filter(|v| classify_library(v) == ViewCategory::Music)
        else {
            return;
        };
        let sources = view.targets();

        self.music_loading = true;
        cx.notify();

        let jf = self.jellyfin.clone();
        let pool = self.pool_view();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let parts = crate::tokio_rt::run_tokio(async move {
                let futs: Vec<_> = sources
                    .into_iter()
                    .filter_map(|(server_id, view_id)| {
                        let (tag, sess) = pool.get(Some(&server_id))?.clone();
                        let jf = jf.clone();
                        Some(async move {
                            let (url, uid, tok) = (sess.server_url, sess.user_id, sess.token);
                            let p = Some(view_id.as_str());
                            let (albums, sug, art, aart, pl, songs, genres, cols) = tokio::join!(
                                jf.fetch_library_media(
                                    &url,
                                    &uid,
                                    &tok,
                                    p,
                                    Some("music_albums"),
                                    None
                                ),
                                jf.fetch_latest_media(&url, &uid, &tok, p, 32),
                                jf.fetch_music_artists_typed(&url, &uid, p, false, &tok),
                                jf.fetch_music_artists_typed(&url, &uid, p, true, &tok),
                                jf.fetch_library_media(
                                    &url,
                                    &uid,
                                    &tok,
                                    p,
                                    Some("playlists"),
                                    None
                                ),
                                jf.fetch_library_media(
                                    &url,
                                    &uid,
                                    &tok,
                                    p,
                                    Some("music_songs"),
                                    None
                                ),
                                jf.fetch_music_genres(&url, &uid, p, &tok),
                                jf.fetch_library_media(
                                    &url,
                                    &uid,
                                    &tok,
                                    p,
                                    Some("collections"),
                                    None
                                ),
                            );
                            let items = |r: anyhow::Result<Vec<MediaItem>>| {
                                let mut list = r.unwrap_or_default();
                                crate::backend::federation::tag_items(&mut list, &tag);
                                list
                            };
                            let artists = |r: anyhow::Result<Vec<MusicArtist>>| {
                                let mut list = r.unwrap_or_default();
                                crate::backend::federation::tag_artists(&mut list, &tag);
                                list
                            };
                            MusicPart {
                                albums: items(albums),
                                suggestions: items(sug),
                                artists: artists(art),
                                album_artists: artists(aart),
                                playlists: items(pl),
                                songs: items(songs),
                                genres: genres.unwrap_or_default(),
                                collections: items(cols),
                            }
                        })
                    })
                    .collect();
                futures::future::join_all(futs).await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen || state.view_epoch != view_epoch {
                    return;
                }
                use crate::backend::federation as fed;
                let titled = |lists: Vec<Vec<MediaItem>>| {
                    let mut all: Vec<MediaItem> = lists.into_iter().flatten().collect();
                    fed::sort_by_title(&mut all);
                    all
                };
                let by_name = |lists: Vec<Vec<MusicArtist>>| {
                    let mut all = fed::merge_artists(lists);
                    all.sort_by_cached_key(|a| a.name.to_lowercase());
                    all
                };
                let mut albums = Vec::new();
                let mut suggestions = Vec::new();
                let mut artists = Vec::new();
                let mut album_artists = Vec::new();
                let mut playlists = Vec::new();
                let mut songs = Vec::new();
                let mut genres = Vec::new();
                let mut collections = Vec::new();
                for part in parts {
                    albums.push(part.albums);
                    suggestions.push(part.suggestions);
                    artists.push(part.artists);
                    album_artists.push(part.album_artists);
                    playlists.push(part.playlists);
                    songs.push(part.songs);
                    genres.push(part.genres);
                    collections.push(part.collections);
                }
                state.music_albums = {
                    let multi = albums.len() > 1;
                    let mut m = fed::merge_catalog(albums);
                    if multi {
                        fed::sort_by_title(&mut m);
                    }
                    m
                };
                state.music_suggestions = fed::merge_recent(suggestions, 32);
                state.music_artists = federation::combine(artists, by_name);
                state.music_album_artists = federation::combine(album_artists, by_name);
                state.music_playlists = federation::combine(playlists, titled);
                state.music_songs = federation::combine(songs, titled);
                state.music_genres = federation::combine(genres, fed::merge_genres);
                state.music_collections = federation::combine(collections, titled);
                state.music_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn clear_music_drill(&mut self) {
        self.music_drill_title = None;
        self.music_drill_subtitle = None;
        self.music_drill_item = None;
        self.music_drill_items.clear();
    }

    /// Load the Live TV guide from every server with Live TV.
    pub fn load_live_tv(&mut self, cx: &mut Context<Self>) {
        if self.active_session.is_none() {
            return;
        }
        let req_gen = self.content_generation;
        let availability_epoch = self.availability_epoch;
        self.live_tv_loading = true;
        cx.notify();
        let jf = self.jellyfin.clone();
        let pool = self.pool_view();
        // Servers with a Live TV library; every server while the libraries aren't known yet.
        let live_servers: HashSet<String> = self
            .library_views
            .iter()
            .filter(|v| classify_library(v) == ViewCategory::LiveTv)
            .flat_map(|v| {
                v.federated_sources
                    .iter()
                    .map(|s| s.server_id.clone())
                    .chain(v.origin_server_id.clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        let targets: Vec<_> = pool
            .members()
            .iter()
            .filter(|(t, _)| {
                pool.members().len() == 1
                    || live_servers.is_empty()
                    || live_servers.contains(&t.server_id)
            })
            .cloned()
            .collect();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                let results = futures::future::join_all(targets.into_iter().map(|(tag, sess)| {
                    let jf = jf.clone();
                    async move {
                        let mut channels = jf
                            .get_live_tv_channels(&sess.server_url, &sess.user_id, &sess.token)
                            .await?;
                        crate::backend::federation::tag_channels(&mut channels, &tag);
                        anyhow::Ok(channels)
                    }
                }))
                .await;
                let mut channels = Vec::new();
                let mut first_err = None;
                let mut any_ok = false;
                for r in results {
                    match r {
                        Ok(list) => {
                            any_ok = true;
                            channels.extend(list);
                        }
                        Err(e) if first_err.is_none() => first_err = Some(e),
                        Err(_) => {}
                    }
                }
                match first_err {
                    Some(e) if !any_ok => Err(e),
                    _ => Ok(channels),
                }
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen
                    || state.availability_epoch != availability_epoch
                {
                    return;
                }
                state.live_tv_loading = false;
                match res {
                    Ok(channels) => {
                        state.live_tv_channels = channels;
                        state.live_tv_error = None;
                        state.live_tv_loaded_at = Some(Instant::now());
                    }
                    Err(e) => {
                        state.live_tv_error = Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the server to tune `channel`, then plays it like any other video.
    pub fn play_live_channel(&mut self, channel: LiveTvChannel, cx: &mut Context<Self>) {
        let pool = self.pool_view();
        let Some((tag, sess)) = pool.get(channel.origin_server_id.as_deref()).cloned() else {
            self.show_toast(tr("Connect to a server first"), true, cx);
            return;
        };
        if self.live_tv_tuning.is_some() {
            return;
        }
        self.live_tv_tuning = Some(channel.ui_key());
        self.show_toast(trf("Tuning {}…", &[&channel.name]), false, cx);
        let jf = self.jellyfin.clone();
        let channel_id = channel.id.clone();
        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let server_url = sess.server_url.clone();
            let res =
                crate::tokio_rt::run_tokio(
                    async move { jf.open_live_stream(&sess.server_url, &sess.user_id, &channel_id, &sess.token).await },
                )
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation {
                    return;
                }
                state.live_tv_tuning = None;
                match res {
                    Ok(live) => {
                        let mut item = normalize_jellyfin_item(
                            &serde_json::json!({
                                "Id": channel.id,
                                "Name": channel.name,
                                "Type": "TvChannel",
                                "Overview": channel.program.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
                            }),
                            &server_url,
                        );
                        crate::backend::federation::tag_item(&mut item, &tag);
                        let prefs = state.media_prefs.clone();
                        let mpv_cfg = state.mpv_settings.clone();
                        state.spawn_mpv_for_item(
                            item,
                            None,
                            None,
                            None,
                            false,
                            prefs,
                            mpv_cfg,
                            Some(live),
                            false,
                            cx,
                        );
                    }
                    Err(e) => {
                        state.show_toast(crate::backend::jellyfin::user_facing_error(&e), true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_playlists_catalog(&mut self, cx: &mut Context<Self>) {
        if self.active_session.is_none() {
            return;
        }
        let req_gen = self.content_generation;
        let view_epoch = self.view_epoch;
        let pool = self.pool_view();
        let Some(view) = self
            .active_library_view()
            .filter(|v| classify_library(v) == ViewCategory::Playlists)
        else {
            return;
        };
        let sources = view.targets();

        self.playlists_loading = true;
        cx.notify();

        let jf = self.jellyfin.clone();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let lists = crate::tokio_rt::run_tokio(async move {
                pool.fan_out(sources, move |_, sess, view_id| {
                    let jf = jf.clone();
                    async move {
                        let parent = Some(view_id.as_str()).filter(|v| !v.is_empty());
                        jf.fetch_library_media(
                            &sess.server_url,
                            &sess.user_id,
                            &sess.token,
                            parent,
                            Some("playlists"),
                            None,
                        )
                        .await
                    }
                })
                .await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen || state.view_epoch != view_epoch {
                    return;
                }
                state.playlists_catalog = federation::combine(lists, |l| {
                    let mut all: Vec<MediaItem> = l.into_iter().flatten().collect();
                    crate::backend::federation::sort_by_title(&mut all);
                    all
                });
                state.playlists_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn active_library_view(&self) -> Option<&LibraryView> {
        self.library_views
            .iter()
            .find(|v| v.id == self.active_view_id)
    }

    pub fn active_view_title(&self, fallback: &str) -> String {
        self.active_library_view()
            .map(|v| v.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn active_movies_items(&self) -> &[MediaItem] {
        if let Some(items) = self.library_items.get(&self.active_view_id) {
            return items;
        }
        &self.movies_catalog
    }

    pub fn active_movies_loading(&self) -> bool {
        self.library_loading.contains(&self.active_view_id)
            || ((self.is_loading_content || self.is_initializing)
                && self.active_movies_items().is_empty())
    }

    pub fn active_shows_items(&self) -> &[MediaItem] {
        if let Some(items) = self.library_items.get(&self.active_view_id) {
            return items;
        }
        &self.shows_catalog
    }

    pub fn active_shows_loading(&self) -> bool {
        self.library_loading.contains(&self.active_view_id)
            || ((self.is_loading_content || self.is_initializing)
                && self.active_shows_items().is_empty())
    }

    pub fn active_custom_items(&self) -> &[MediaItem] {
        self.library_items
            .get(&self.active_view_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    pub fn active_custom_loading(&self) -> bool {
        self.library_loading.contains(&self.active_view_id)
    }

    pub fn library_item_for_tmdb_id(&self, tmdb_id: i64) -> Option<MediaItem> {
        let tmdb_id = tmdb_id.to_string();
        self.movies_catalog
            .iter()
            .chain(self.library_items.values().flatten())
            .chain(self.shows_catalog.iter())
            .find(|item| item.provider_id("Tmdb") == Some(tmdb_id.as_str()))
            .cloned()
    }

    pub fn open_library_item_by_tmdb_id(&mut self, tmdb_id: i64, cx: &mut Context<Self>) -> bool {
        let tmdb_id_string = tmdb_id.to_string();
        let matching_view = self.library_items.iter().find_map(|(view_id, items)| {
            items
                .iter()
                .find(|item| item.provider_id("Tmdb") == Some(tmdb_id_string.as_str()))
                .cloned()
                .map(|item| (Some(view_id.clone()), item))
        });
        let Some((view_id, item)) = matching_view.or_else(|| {
            self.library_item_for_tmdb_id(tmdb_id).map(|item| {
                let item_category = if item.media_type.as_deref().is_some_and(|kind| {
                    kind.eq_ignore_ascii_case("series") || kind.eq_ignore_ascii_case("tv")
                }) {
                    ViewCategory::TvShows
                } else {
                    ViewCategory::Movies
                };
                let view_id = if self.active_view_category() == item_category {
                    Some(self.active_view_id.clone())
                } else {
                    self.library_views
                        .iter()
                        .find(|view| classify_library(view) == item_category)
                        .map(|view| view.id.clone())
                };
                (view_id, item)
            })
        }) else {
            return false;
        };

        if let Some(view_id) = view_id
            && self.active_view_id != view_id
        {
            self.select_nav_view(view_id, cx);
        }
        self.open_details(item, cx);
        true
    }

    pub fn ordered_nav_views(&self) -> Vec<(LibraryView, bool)> {
        let hidden: HashSet<&str> = self
            .home_prefs
            .hidden_nav_views
            .iter()
            .map(|s| s.as_str())
            .collect();
        let mut by_id: HashMap<&str, &LibraryView> = self
            .library_views
            .iter()
            .map(|v| (v.id.as_str(), v))
            .collect();
        let mut ordered = Vec::with_capacity(self.library_views.len());
        for id in &self.home_prefs.nav_view_order {
            if let Some(v) = by_id.remove(id.as_str()) {
                ordered.push((v.clone(), !hidden.contains(v.id.as_str())));
            }
        }
        for v in &self.library_views {
            if by_id.contains_key(v.id.as_str()) {
                ordered.push((v.clone(), !hidden.contains(v.id.as_str())));
            }
        }
        ordered
    }

    pub fn visible_nav_views(&self) -> Vec<LibraryView> {
        self.ordered_nav_views()
            .into_iter()
            .filter_map(|(view, visible)| if visible { Some(view) } else { None })
            .collect()
    }

    pub fn set_nav_view_visible(&mut self, view_id: &str, visible: bool, cx: &mut Context<Self>) {
        self.home_prefs = self.home_prefs.normalized();
        if visible {
            self.home_prefs.hidden_nav_views.retain(|id| id != view_id);
        } else {
            if !self
                .home_prefs
                .hidden_nav_views
                .iter()
                .any(|id| id == view_id)
            {
                self.home_prefs.hidden_nav_views.push(view_id.to_string());
            }
            if self.active_view_id == view_id {
                self.active_view_id = "home".to_string();
            }
        }
        self.save_home_prefs();
        cx.notify();
    }

    pub fn move_nav_view(&mut self, view_id: &str, delta: isize, cx: &mut Context<Self>) {
        let mut order: Vec<String> = self
            .ordered_nav_views()
            .into_iter()
            .map(|(v, _)| v.id)
            .collect();
        let Some(pos) = order.iter().position(|id| id == view_id) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || target >= order.len() as isize {
            return;
        }
        let item = order.remove(pos);
        order.insert(target as usize, item);
        self.home_prefs.nav_view_order = order;
        self.home_prefs = self.home_prefs.normalized();
        self.save_home_prefs();
        cx.notify();
    }

    pub fn reset_nav_views(&mut self, cx: &mut Context<Self>) {
        self.home_prefs.hidden_nav_views.clear();
        self.home_prefs.nav_view_order.clear();
        self.home_prefs = self.home_prefs.normalized();
        self.save_home_prefs();
        cx.notify();
    }

    /// Load one library tab, from every server whose library it shows.
    pub fn load_library_view_items(&mut self, view: LibraryView, cx: &mut Context<Self>) {
        if self.active_session.is_none() {
            return;
        }
        if self.library_loading.contains(&view.id) {
            return;
        }
        let req_gen = self.content_generation;
        let availability_epoch = self.availability_epoch;
        let vid = view.id.clone();
        self.library_loading.insert(vid.clone());
        cx.notify();

        let jf = self.jellyfin.clone();
        let pool = self.pool_view();
        let ct = view.collection_type.clone();
        let yt_fallback = if ct.is_none() && view.name.to_lowercase().contains("youtube") {
            Some("youtube".to_string())
        } else {
            ct
        };
        let sources = view.targets();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let lists = crate::tokio_rt::run_tokio(async move {
                pool.fan_out(sources, move |_, sess, view_id| {
                    let jf = jf.clone();
                    let kind = yt_fallback.clone();
                    async move {
                        jf.fetch_library_media(
                            &sess.server_url,
                            &sess.user_id,
                            &sess.token,
                            Some(&view_id),
                            kind.as_deref(),
                            None,
                        )
                        .await
                    }
                })
                .await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen
                    || state.availability_epoch != availability_epoch
                {
                    return;
                }
                let items = {
                    let multi = lists.len() > 1;
                    let mut merged = crate::backend::federation::merge_catalog(lists);
                    if multi {
                        crate::backend::federation::sort_by_title(&mut merged);
                    }
                    merged
                };
                state.library_loading.remove(&view.id);
                forget_catalog_memos();
                state.library_items.insert(view.id.clone(), items);
                cx.notify();
            });
        })
        .detach();
    }

    fn capture_nav_entry(&self) -> NavHistoryEntry {
        NavHistoryEntry {
            active_view_id: self.active_view_id.clone(),
            details_item: self.selected_media_for_details.clone(),
            selected_season_id: self.selected_season_id.clone(),
            music_sub_view: self.music_sub_view,
            music_drill: self
                .music_drill_title
                .as_ref()
                .map(|title| MusicDrillSnapshot {
                    title: title.clone(),
                    subtitle: self.music_drill_subtitle.clone(),
                    item: self.music_drill_item.clone(),
                    items: self.music_drill_items.clone(),
                }),
        }
    }

    fn same_nav_location(a: &NavHistoryEntry, b: &NavHistoryEntry) -> bool {
        a.active_view_id == b.active_view_id
            && a.details_item
                .as_ref()
                .map(|m| (&m.origin_server_id, &m.id))
                == b.details_item
                    .as_ref()
                    .map(|m| (&m.origin_server_id, &m.id))
            && a.music_sub_view == b.music_sub_view
            && a.music_drill.as_ref().map(|d| d.title.as_str())
                == b.music_drill.as_ref().map(|d| d.title.as_str())
    }

    /// Record the current location onto the Back stack (and clear Forward) before navigating.
    pub fn push_nav_history(&mut self) {
        let snap = self.capture_nav_entry();
        nav_push_entry(&mut self.nav_back_stack, &mut self.nav_forward_stack, snap);
    }

    fn clear_scoped_catalogs(&mut self) {
        self.view_epoch = self.view_epoch.wrapping_add(1);
        self.playlists_catalog.clear();
        self.playlists_loading = false;
        self.music_albums.clear();
        self.music_suggestions.clear();
        self.music_artists.clear();
        self.music_album_artists.clear();
        self.music_playlists.clear();
        self.music_songs.clear();
        self.music_genres.clear();
        self.music_collections.clear();
        self.music_loading = false;
        self.music_search.clear();
        self.clear_music_drill();
    }

    fn invalidate_scoped_views(&mut self, cx: &mut Context<Self>) {
        self.availability_epoch = self.availability_epoch.wrapping_add(1);
        self.clear_scoped_catalogs();
        self.library_items.clear();
        self.library_loading.clear();
        self.live_tv_channels.clear();
        self.live_tv_loaded_at = None;
        self.live_tv_loading = false;
        if self.active_view_id != "home" {
            self.ensure_active_view_loaded(cx);
        }
        if let Some(item) = self.selected_media_for_details.clone() {
            if item.is_person() {
                // Every connected server is asked, by name when the person's own is offline.
                if self.pool_view().members().is_empty() {
                    self.close_details(cx);
                } else {
                    self.load_details_no_history(item, None, cx);
                }
            } else if self.pool_view().playback_target(&item, None).is_some() {
                self.load_details_no_history(item, self.selected_season_id.clone(), cx);
            } else {
                self.close_details(cx);
            }
        }
    }

    fn ensure_active_view_loaded(&mut self, cx: &mut Context<Self>) {
        let active_view = self.active_library_view().cloned();
        let cat = self.active_view_category();
        match cat {
            ViewCategory::Movies | ViewCategory::TvShows => {
                let catalog_empty = if cat == ViewCategory::Movies {
                    self.movies_catalog.is_empty()
                } else {
                    self.shows_catalog.is_empty()
                };
                let multi_libraries = self
                    .library_views
                    .iter()
                    .filter(|v| classify_library(v) == cat)
                    .count()
                    > 1;
                if let Some(view) = active_view
                    && (multi_libraries || catalog_empty)
                    && !self.library_items.contains_key(&view.id)
                {
                    self.load_library_view_items(view, cx);
                }
            }
            ViewCategory::Music => {
                if self.music_albums.is_empty()
                    && self.music_songs.is_empty()
                    && !self.music_loading
                {
                    self.load_music_catalog(cx);
                }
            }
            ViewCategory::Playlists => {
                if self.playlists_catalog.is_empty() && !self.playlists_loading {
                    self.load_playlists_catalog(cx);
                }
            }
            ViewCategory::LiveTv => {
                // What's on changes all the time, so refresh the guide when it's a minute old.
                let stale = self
                    .live_tv_loaded_at
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(60));
                if stale && !self.live_tv_loading {
                    self.load_live_tv(cx);
                }
            }
            ViewCategory::Other => {
                if let Some(view) = active_view
                    && !self.library_items.contains_key(&view.id)
                {
                    self.load_library_view_items(view, cx);
                }
            }
            _ => {}
        }
    }

    fn apply_nav_entry(&mut self, entry: NavHistoryEntry, cx: &mut Context<Self>) {
        self.clear_hero_hover();
        self.context_menu = None;
        self.details_more_menu_open = false;
        self.details_season_dropdown_open = false;
        self.open_sort_dropdown = None;
        if self.active_view_id != entry.active_view_id {
            self.clear_scoped_catalogs();
        }
        self.active_view_id = entry.active_view_id;
        self.music_sub_view = entry.music_sub_view;
        if let Some(drill) = entry.music_drill {
            self.music_drill_title = Some(drill.title);
            self.music_drill_subtitle = drill.subtitle;
            self.music_drill_item = drill.item;
            self.music_drill_items = drill.items;
        } else {
            self.clear_music_drill();
        }
        self.ensure_active_view_loaded(cx);
        if let Some(item) = entry.details_item {
            self.load_details_no_history(item, entry.selected_season_id, cx);
        } else {
            self.selected_media_for_details = None;
            self.details_loading = false;
            self.details_fetch_failed = false;
            cx.notify();
        }
    }

    pub fn navigate_back(&mut self, cx: &mut Context<Self>) -> bool {
        let cur = self.capture_nav_entry();
        if let Some(prev) = nav_pop_back(&mut self.nav_back_stack, &mut self.nav_forward_stack, cur)
        {
            self.apply_nav_entry(prev, cx);
            return true;
        }
        if self.selected_media_for_details.is_some() {
            let cur = self.capture_nav_entry();
            self.nav_forward_stack.push(cur);
            self.close_details(cx);
            return true;
        }
        if self.music_drill_title.is_some() {
            let cur = self.capture_nav_entry();
            self.nav_forward_stack.push(cur);
            self.clear_music_drill();
            cx.notify();
            return true;
        }
        false
    }

    pub fn navigate_forward(&mut self, cx: &mut Context<Self>) -> bool {
        let cur = self.capture_nav_entry();
        if let Some(next) =
            nav_pop_forward(&mut self.nav_back_stack, &mut self.nav_forward_stack, cur)
        {
            self.apply_nav_entry(next, cx);
            return true;
        }
        false
    }

    pub fn select_nav_view(&mut self, view_id: impl Into<String>, cx: &mut Context<Self>) {
        let id = view_id.into();
        let already_there = self.active_view_id == id
            && self.selected_media_for_details.is_none()
            && self.music_drill_title.is_none();
        if !already_there {
            self.push_nav_history();
        }
        if self.active_view_id != id {
            self.clear_scoped_catalogs();
        }
        self.active_view_id = id;
        self.clear_hero_hover();
        self.selected_media_for_details = None;
        self.details_more_menu_open = false;
        self.context_menu = None;
        self.open_sort_dropdown = None;
        // A fresh visit starts each catalog from the top with no genre filter.
        match self.active_view_category() {
            ViewCategory::Discover => {}
            ViewCategory::Movies => {
                self.movies_visible_limit = 80;
                self.movies_genre = None;
            }
            ViewCategory::TvShows => {
                self.shows_visible_limit = 80;
                self.shows_genre = None;
            }
            ViewCategory::Music => self.clear_music_drill(),
            ViewCategory::Other => {
                self.custom_visible_limit = 80;
                self.custom_genre = None;
                self.custom_filter = CatalogFilterMode::All;
            }
            _ => {}
        }
        self.ensure_active_view_loaded(cx);
        cx.notify();
    }

    pub fn save_home_prefs(&self) {
        if let Some(sess) = &self.active_session {
            let _ =
                self.cache
                    .set_user_home_prefs(&sess.server_url, &sess.user_id, &self.home_prefs);
        }
    }

    /// Remembers where the picture-in-picture window now is. A move or resize reports every step,
    /// so it is saved once it has stayed put for a moment.
    pub fn note_pip_placement(&mut self, placement: PipPlacement, cx: &mut Context<Self>) {
        if !placement.is_usable() || self.pip_placement.as_ref() == Some(&placement) {
            return;
        }
        self.pip_placement = Some(placement);
        self.pip_placement_gen = self.pip_placement_gen.wrapping_add(1);
        let generation = self.pip_placement_gen;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |state, _cx| {
                if state.pip_placement_gen != generation {
                    return;
                }
                if let Some(placement) = &state.pip_placement
                    && let Err(e) = state.cache.set_pip_placement(placement)
                {
                    log::warn!("could not save where the picture-in-picture window is: {e}");
                }
            });
        })
        .detach();
    }

    pub fn save_media_prefs(&self) {
        if let Some(sess) = &self.active_session {
            let _ =
                self.cache
                    .set_user_media_prefs(&sess.server_url, &sess.user_id, &self.media_prefs);
        } else {
            let _ = self.cache.set_media_prefs(&self.media_prefs);
        }
    }

    pub fn set_home_section_enabled(
        &mut self,
        kind: HomeSectionKind,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.home_prefs = self.home_prefs.normalized();
        if let Some(sec) = self.home_prefs.sections.iter_mut().find(|s| s.kind == kind) {
            sec.enabled = enabled;
        }
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_shows_next_up_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.home_prefs = self.home_prefs.normalized();
        self.home_prefs.shows_next_up = visible;
        self.save_home_prefs();
        cx.notify();
    }

    pub fn move_home_section(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        self.home_prefs = self.home_prefs.normalized();
        let len = self.home_prefs.sections.len();
        if index >= len {
            return;
        }
        let target = index as isize + delta;
        if target < 0 || target >= len as isize {
            return;
        }
        self.move_home_section_to(index, target as usize, cx);
    }

    pub fn move_home_section_to(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.home_prefs = self.home_prefs.normalized();
        if reorder_home_sections(&mut self.home_prefs.sections, from, to) {
            self.save_home_prefs();
            cx.notify();
        }
    }

    pub fn reset_home_prefs(&mut self, cx: &mut Context<Self>) {
        let keep_scale = self.home_prefs.ui_scale;
        let keep_font = self.home_prefs.font_scale;
        let keep_home_hero = self.home_prefs.home_hero_height_pct;
        let keep_details_hero = self.home_prefs.details_hero_height_pct;
        let keep_card_size = self.home_prefs.home_card_size_pct;
        let keep_hidden = self.home_prefs.hidden_nav_views.clone();
        let keep_order = self.home_prefs.nav_view_order.clone();
        self.home_prefs = UserHomePreferences::default();
        self.home_prefs.ui_scale = keep_scale;
        self.home_prefs.font_scale = keep_font;
        self.home_prefs.home_hero_height_pct = keep_home_hero;
        self.home_prefs.details_hero_height_pct = keep_details_hero;
        self.home_prefs.home_card_size_pct = keep_card_size;
        self.home_prefs.hidden_nav_views = keep_hidden;
        self.home_prefs.nav_view_order = keep_order;
        crate::ui::theme::set_active_font_scale(keep_font.factor());
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_ui_scale(&mut self, scale: UiScaleMode, cx: &mut Context<Self>) {
        self.home_prefs.ui_scale = scale;
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_font_scale(&mut self, font_scale: FontScaleMode, cx: &mut Context<Self>) {
        self.home_prefs.font_scale = font_scale;
        crate::ui::theme::set_active_font_scale(font_scale.factor());
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_home_hero_height_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        self.home_prefs.home_hero_height_pct = pct.clamp(HERO_HEIGHT_PCT_MIN, HERO_HEIGHT_PCT_MAX);
        self.save_home_prefs();
        cx.notify();
    }

    /// Show the interface in `lang`, now and from the next start.
    pub fn set_ui_language(&mut self, lang: crate::i18n::Language, cx: &mut Context<Self>) {
        crate::i18n::set_language(lang);
        if let Err(err) = self.cache.set_setting(UI_LANGUAGE_KEY, lang.code()) {
            log::warn!("could not save the interface language: {err:#}");
        }
        // Unified tabs named by their kind ("Movies") take the new language's name.
        if self.federation_settings.enabled
            && self.federation_settings.combine_libraries_by_type
            && !self.federation_snapshots.is_empty()
        {
            self.rebuild_merged_content();
        }
        cx.refresh_windows();
        cx.notify();
    }

    pub fn set_music_mode(
        &mut self,
        mode: MusicMode,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if self.music_mode == mode {
            return Ok(());
        }
        self.cache.set_music_mode(mode)?;
        self.music_mode = mode;
        cx.notify();
        Ok(())
    }

    pub fn set_music_volume_pct(
        &mut self,
        volume: u8,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let volume = volume.min(100);
        if self.music_volume_pct == volume {
            return Ok(());
        }
        self.cache.set_music_volume_pct(volume)?;
        self.music_volume_pct = volume;
        cx.notify();
        crate::audio::set_menu_music_volume(volume)
    }

    pub fn set_home_hover_info(&mut self, on: bool, cx: &mut Context<Self>) {
        self.home_prefs = self.home_prefs.normalized();
        self.home_prefs.home_hover_info = on;
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_home_card_size_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        self.home_prefs.home_card_size_pct = crate::backend::models::normalize_home_card_pct(pct);
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_details_hero_height_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        self.home_prefs.details_hero_height_pct =
            pct.clamp(HERO_HEIGHT_PCT_MIN, HERO_HEIGHT_PCT_MAX);
        self.save_home_prefs();
        cx.notify();
    }

    pub fn apply_active_theme(&self) {
        crate::ui::theme::apply_theme_preferences(&self.theme_prefs, self.system_is_light);
        crate::ui::theme::set_active_font_scale(self.home_prefs.font_scale.factor());
    }

    fn save_and_apply_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_prefs = self.theme_prefs.normalized();
        let _ = self.cache.set_theme_preferences(&self.theme_prefs);
        self.apply_active_theme();
        cx.notify();
    }

    pub fn set_system_is_light(&mut self, is_light: bool, cx: &mut Context<Self>) {
        if self.system_is_light != is_light {
            self.system_is_light = is_light;
            self.apply_active_theme();
            cx.notify();
        }
    }

    pub fn set_theme_color_scheme(&mut self, mode: ColorSchemeMode, cx: &mut Context<Self>) {
        self.theme_prefs.color_scheme = mode;
        self.save_and_apply_theme(cx);
    }

    pub fn set_theme_preset(&mut self, id: impl Into<String>, cx: &mut Context<Self>) {
        self.theme_prefs.theme_id = id.into();
        self.save_and_apply_theme(cx);
    }

    pub fn set_theme_contrast(&mut self, pct: u8, cx: &mut Context<Self>) {
        let clamped = pct.clamp(50, 125);
        if self.theme_prefs.contrast_pct != clamped {
            self.theme_prefs.contrast_pct = clamped;
            self.save_and_apply_theme(cx);
        }
    }

    pub fn set_theme_glass_opacity(&mut self, pct: u8, cx: &mut Context<Self>) {
        let clamped = pct.clamp(35, 100);
        if self.theme_prefs.glass_opacity_pct != clamped {
            self.theme_prefs.glass_opacity_pct = clamped;
            self.save_and_apply_theme(cx);
        }
    }

    pub fn set_inherit_details_backdrop(&mut self, inherit: bool, cx: &mut Context<Self>) {
        self.theme_prefs.inherit_details_backdrop = inherit;
        self.save_and_apply_theme(cx);
    }

    pub fn set_interface_font(&mut self, font: InterfaceFontMode, cx: &mut Context<Self>) {
        self.theme_prefs.interface_font = font;
        self.save_and_apply_theme(cx);
    }

    pub fn save_custom_theme(
        &mut self,
        spec: CustomThemeSpec,
        select_after: bool,
        cx: &mut Context<Self>,
    ) {
        self.theme_prefs.custom_themes.retain(|c| c.id != spec.id);
        let new_id = spec.id.clone();
        self.theme_prefs.custom_themes.push(spec);
        if select_after {
            self.theme_prefs.theme_id = new_id;
        }
        self.save_and_apply_theme(cx);
    }

    pub fn delete_custom_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        self.theme_prefs.custom_themes.retain(|c| c.id != id);
        if self.theme_prefs.theme_id == id {
            self.theme_prefs.theme_id = "crustyfin".to_string();
        }
        self.save_and_apply_theme(cx);
    }

    pub fn current_details_or_hero_item(&self) -> Option<MediaItem> {
        if let Some(item) = &self.selected_media_for_details {
            // A person's page has nothing to play, favourite or mark watched.
            return (!item.is_person()).then(|| item.clone());
        }
        if self.active_view_category() == ViewCategory::Home && !self.hero_items.is_empty() {
            let idx = self.hero_index % self.hero_items.len();
            return Some(self.hero_items[idx].clone());
        }
        None
    }

    pub fn set_hero_index(&mut self, next_idx: usize) {
        if self.hero_items.is_empty() {
            self.hero_index = 0;
            self.prev_hero_index = None;
            self.hero_elapsed_ms = 0;
            return;
        }
        let target = next_idx % self.hero_items.len();
        self.hero_elapsed_ms = 0;
        if target != self.hero_index {
            self.prev_hero_index = Some(self.hero_index % self.hero_items.len());
            self.hero_index = target;
            self.hero_transition_epoch = self.hero_transition_epoch.wrapping_add(1);
            self.hero_changed_at = Some(std::time::Instant::now());
        }
    }

    /// Sets or clears the hover of the hero controls in `control_bit` (one or more
    /// `hero_banner::HOVER_*` bits). Returns whether the hero as a whole changed hover.
    pub fn apply_hero_control_hover(&mut self, control_bit: u8, hovered: bool) -> bool {
        let was_hovered = self.hero_hovered;
        if hovered {
            crate::ui::components::hero_banner::note_hovered(control_bit);
            self.hero_hover_mask |= control_bit;
        } else {
            self.hero_hover_mask &= !control_bit;
        }
        let now_hovered = self.hero_hover_mask != 0;
        if was_hovered != now_hovered {
            self.hero_hovered = now_hovered;
            return true;
        }
        false
    }

    pub fn set_hero_control_hovered(
        &mut self,
        control_bit: u8,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if self.apply_hero_control_hover(control_bit, hovered) {
            cx.notify();
        }
    }

    pub fn clear_hero_hover(&mut self) {
        if self.hero_hover_mask != 0 || self.hero_hovered {
            self.hero_hover_mask = 0;
            self.hero_hovered = false;
        }
    }

    /// Advances the hero carousel clock. Returns true when Home must redraw: on a slide change,
    /// and every `HERO_PILL_STEP_MS` while the progress pill fills on screen.
    pub fn tick_hero_auto_advance(&mut self, delta_ms: u64) -> bool {
        use crate::ui::components::hero_banner::{
            HERO_PILL_STEP_MS, HERO_ROTATE_MS, pill_on_screen, take_unbuilt_controls,
        };
        // A control some frame did not build (scrolled away, turned off in Settings, under the
        // player, or gone when one slide is left) can no longer be hovered: GPUI reports a
        // hover ending only to controls it builds.
        let unbuilt = take_unbuilt_controls();
        if unbuilt != 0 {
            self.apply_hero_control_hover(unbuilt, false);
        }
        let home_visible = self.active_view_id == "home"
            && self.selected_media_for_details.is_none()
            && self.active_modal.is_none()
            && self.context_menu.is_none()
            && self.active_inbuilt_player.is_none();
        // Under a modal or context menu the hero stays built, so GPUI still reports its hover
        // ending: clearing it here would let the carousel run on under a cursor still resting
        // on it once the modal closes (by keyboard, without a mouse move).
        if !home_visible {
            return false;
        }
        if !self.hero_hovered && self.hero_items.len() > 1 {
            let before = self.hero_elapsed_ms;
            self.hero_elapsed_ms = self.hero_elapsed_ms.saturating_add(delta_ms);
            if self.hero_elapsed_ms >= HERO_ROTATE_MS {
                let next = self.hero_index + 1;
                self.set_hero_index(next);
                return true;
            }
            return pill_on_screen()
                && before / HERO_PILL_STEP_MS != self.hero_elapsed_ms / HERO_PILL_STEP_MS;
        }
        false
    }

    pub fn hero_prev(&mut self, cx: &mut Context<Self>) {
        if self.hero_items.is_empty() {
            return;
        }
        let next = if self.hero_index == 0 {
            self.hero_items.len() - 1
        } else {
            self.hero_index - 1
        };
        self.set_hero_index(next);
        cx.notify();
    }

    pub fn hero_next(&mut self, cx: &mut Context<Self>) {
        if self.hero_items.is_empty() {
            return;
        }
        self.set_hero_index(self.hero_index + 1);
        cx.notify();
    }

    pub fn dismiss_settings_modal(&mut self, cx: &mut Context<Self>) {
        if self.active_session.is_some() {
            self.active_modal = None;
            cx.notify();
        } else if !self.saved_servers.is_empty() {
            self.open_profile_switcher(None, cx);
        } else {
            self.active_modal = Some(ActiveModal::StartupWizard);
            cx.notify();
        }
    }

    pub fn refresh_current_view(&mut self, cx: &mut Context<Self>) {
        if self.selected_media_for_details.is_some() {
            self.reload_active_item_after_edit(cx);
            return;
        }
        match self.active_view_category() {
            ViewCategory::Music => {
                self.load_music_catalog(cx);
                self.show_toast(tr("Refreshing Music library..."), false, cx);
            }
            ViewCategory::Playlists => {
                self.load_playlists_catalog(cx);
                self.show_toast(tr("Refreshing Playlists..."), false, cx);
            }
            ViewCategory::LiveTv => {
                self.load_live_tv(cx);
                self.show_toast(tr("Refreshing Live TV..."), false, cx);
            }
            _ => {
                self.load_content(cx);
                self.show_toast(tr("Refreshing library feeds..."), false, cx);
            }
        }
    }

    pub fn default_episode_chunk(episodes: &[MediaItem]) -> Option<usize> {
        if episodes.len() <= 12 {
            return None;
        }
        let target_idx = episodes
            .iter()
            .position(|e| e.playback_position_seconds.unwrap_or(0) > 15)
            .or_else(|| episodes.iter().position(|e| !e.is_played.unwrap_or(false)))
            .unwrap_or(0);
        Some(target_idx / 12)
    }

    pub fn open_details(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        self.open_details_on_season(item, None, cx);
    }

    /// Opens the show an episode belongs to, on that episode's season.
    pub fn open_series_of(&mut self, episode: &MediaItem, cx: &mut Context<Self>) {
        self.open_show_for(episode, true, cx);
    }

    /// Opens the show an episode belongs to where the show itself opens, on its next-up season.
    pub fn open_show_of(&mut self, episode: &MediaItem, cx: &mut Context<Self>) {
        self.open_show_for(episode, false, cx);
    }

    fn open_show_for(&mut self, episode: &MediaItem, on_its_season: bool, cx: &mut Context<Self>) {
        let Some(series_id) = episode.series_id.clone().filter(|s| !s.is_empty()) else {
            return;
        };
        // The show as the catalogs know it (with every server's copy), when loaded.
        let known = self
            .shows_catalog
            .iter()
            .chain(self.library_items.values().flatten())
            .find(|m| m.has_origin(episode.origin_server_id.as_deref(), &series_id))
            .cloned();
        let series = match known {
            Some(series) => series,
            None => {
                let Some(sess) = self.session_for_item(episode) else {
                    return;
                };
                // A placeholder until the full details arrive (open_details fetches them by id).
                let mut series = crate::backend::normalizer::normalize_jellyfin_item(
                    &serde_json::json!({
                        "Id": series_id,
                        "Name": episode.series_title.clone().unwrap_or_default(),
                        "Type": "Series",
                    }),
                    &sess.server_url,
                );
                series.origin_user_id = episode.origin_user_id.clone();
                series.origin_server_id = episode.origin_server_id.clone();
                series.origin_server_name = episode.origin_server_name.clone();
                series
            }
        };
        let key = episode
            .season_id
            .as_deref()
            .filter(|_| on_its_season)
            .map(|id| SeasonItem::key_for(episode.origin_server_id.as_deref(), id));
        self.open_details_on_season(series, key, cx);
    }

    /// Leaves a music drill-down for one of the Music tab's lists. Back returns to the drill-down.
    pub fn open_music_list(&mut self, view: MusicSubView, cx: &mut Context<Self>) {
        self.push_nav_history();
        self.music_sub_view = view;
        self.clear_music_drill();
        cx.notify();
    }

    /// Like `open_details`; for a show, `season_id` picks the season shown first.
    fn open_details_on_season(
        &mut self,
        item: MediaItem,
        season_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let opening_same = self
            .selected_media_for_details
            .as_ref()
            .is_some_and(|cur| cur.same_card(&item));
        if !opening_same {
            self.push_nav_history();
        }
        self.load_details_no_history(item, season_id, cx);
    }

    /// Rows such as Continue Watching can contain a subset of a title's versions.
    fn full_card(&self, item: &MediaItem) -> Option<&MediaItem> {
        self.movies_catalog
            .iter()
            .chain(&self.shows_catalog)
            .find(|m| {
                m.merged_origins.len() > item.merged_origins.len()
                    && m.has_origin(item.origin_server_id.as_deref(), &item.id)
            })
    }

    fn load_details_no_history(
        &mut self,
        item: MediaItem,
        season_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.clear_hero_hover();
        self.context_menu = None;
        self.details_more_menu_open = false;
        self.details_show_season_posters = false;
        self.details_season_dropdown_open = false;
        self.open_sort_dropdown = None;
        self.details_episode_search.clear();
        self.details_episodes_unwatched_only = false;
        self.details_episode_chunk = None;
        // A card clicked inside a single library tab won't list copies from sibling libraries or
        // other servers; promote from the combined catalogs while keeping the clicked copy active.
        self.details_epoch = self.details_epoch.wrapping_add(1);
        let details_epoch = self.details_epoch;
        if item.is_person() {
            self.load_person_page(item, details_epoch, cx);
            return;
        }
        let clicked_server = item.origin_server_id.clone();
        let preferred_item_id = item.id.clone();
        let merged = self.full_card(&item).cloned();
        let prefer_clicked = merged.is_some();
        let item = merged.unwrap_or(item);
        let available = self.pool_view();
        let pick_source = move |media: &MediaItem| -> Option<SourceKey> {
            let sources = media.media_sources.as_ref()?;
            let mut online = sources
                .iter()
                .filter(|s| available.get(s.origin_server_id.as_deref()).is_some());
            if prefer_clicked
                && let Some(src) = online.clone().find(|s| {
                    s.origin_server_id == clicked_server
                        && s.origin_item_id.as_ref() == Some(&preferred_item_id)
                })
            {
                return Some(src.key());
            }
            online.next().map(|s| s.key())
        };
        self.selected_source = pick_source(&item);
        self.selected_audio_stream_index = None;
        self.selected_subtitle_stream_index = None;
        self.selected_media_for_details = Some(item.clone());
        self.details_seasons.clear();
        self.details_episodes.clear();
        self.selected_season_id = None;
        self.details_loading = true;
        self.details_fetch_failed = false;
        cx.notify();

        if self.active_session.is_none() {
            self.details_loading = false;
            cx.notify();
            return;
        }
        let target_id = item.id.clone();
        let target_server = item.origin_server_id.clone();
        let jf = self.jellyfin.clone();
        let pool = self.pool_view();

        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            // Every server holding the title is asked; a show's seasons are combined.
            let fetched = crate::tokio_rt::run_tokio(async move {
                pool.fetch_details_bundle(&jf, &item, season_id).await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation {
                    return;
                }
                if state.details_epoch != details_epoch
                    || !state
                        .selected_media_for_details
                        .as_ref()
                        .is_some_and(|m| m.has_origin(target_server.as_deref(), &target_id))
                {
                    return;
                }
                state.details_loading = false;
                state.details_fetch_failed = fetched.is_err();
                if let Ok((details, seasons, first_sid, episodes)) = fetched {
                    if !state.selected_source.as_ref().is_some_and(|key| {
                        details
                            .media_sources
                            .iter()
                            .flatten()
                            .any(|s| s.matches(key))
                    }) {
                        state.selected_source = pick_source(&details);
                    }
                    state.selected_media_for_details = Some(details.clone());
                    state.details_seasons = seasons;
                    state.selected_season_id = first_sid;
                    state.details_episode_chunk = Self::default_episode_chunk(&episodes);
                    state.details_episodes = episodes;
                    // Preselect ranked audio/subtitle for details UI
                    let tracks = details
                        .media_sources
                        .as_ref()
                        .and_then(|srcs| {
                            state
                                .selected_source
                                .as_ref()
                                .and_then(|sid| srcs.iter().find(|s| s.matches(sid)))
                                .or_else(|| srcs.first())
                        })
                        .map(|s| s.media_streams.as_slice())
                        .or(details.media_streams.as_deref())
                        .unwrap_or(&[]);

                    let ranked = audio_ranker::score_and_rank_audio_tracks(
                        &details,
                        tracks,
                        &state.media_prefs.preferred_audio_language,
                    );
                    state.selected_audio_stream_index = ranked.first().map(|r| r.track.index);
                    let sel_audio_lang = ranked.first().and_then(|r| r.track.language.as_deref());
                    let sub_idx = audio_ranker::select_preferred_subtitle_track(
                        tracks,
                        &state.media_prefs.default_subtitle_mode,
                        &state.media_prefs.preferred_subtitle_language,
                        sel_audio_lang,
                    );
                    state.selected_subtitle_stream_index = Some(sub_idx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The open details page (or person's page) could not be fetched.
    pub fn details_fetch_failed(&self) -> bool {
        self.details_fetch_failed
    }

    /// Opens the page of someone credited on `from`: their photo and bio, and every movie and
    /// show they worked on, on every server. Back returns to `from`.
    pub fn open_person(&mut self, person: &CastMember, from: &MediaItem, cx: &mut Context<Self>) {
        if person.name.trim().is_empty() {
            return;
        }
        let server_url = self
            .session_for_item(from)
            .map(|s| s.server_url)
            .unwrap_or_default();
        let mut page = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({ "Id": person.id.trim(), "Name": person.name.trim(), "Type": "Person" }),
            &server_url,
        );
        page.origin_user_id = from.origin_user_id.clone();
        page.origin_server_id = from.origin_server_id.clone();
        page.origin_server_name = from.origin_server_name.clone();
        page.poster_url = person.image_url.clone().unwrap_or_default();
        page.backdrop_url = String::new();
        self.open_details(page, cx);
    }

    fn load_person_page(&mut self, person: MediaItem, details_epoch: u64, cx: &mut Context<Self>) {
        self.selected_source = None;
        self.selected_audio_stream_index = None;
        self.selected_subtitle_stream_index = None;
        self.details_seasons.clear();
        self.details_episodes.clear();
        self.selected_season_id = None;
        self.person_filmography.clear();
        self.selected_media_for_details = Some(person.clone());
        self.details_loading = true;
        self.details_fetch_failed = false;
        cx.notify();

        if self.active_session.is_none() {
            self.details_loading = false;
            cx.notify();
            return;
        }
        let target_id = person.id.clone();
        let target_server = person.origin_server_id.clone();
        let photo = person.poster_url.clone();
        let jf = self.jellyfin.clone();
        let pool = self.pool_view();
        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let fetched =
                crate::tokio_rt::run_tokio(
                    async move { pool.fetch_person_page(&jf, &person).await },
                )
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation
                    || state.details_epoch != details_epoch
                    || !state.selected_media_for_details.as_ref().is_some_and(|m| {
                        m.is_person() && m.has_origin(target_server.as_deref(), &target_id)
                    })
                {
                    return;
                }
                state.details_loading = false;
                state.details_fetch_failed = fetched.is_err();
                if let Ok((bio, titles)) = fetched {
                    if let Some(mut bio) = bio.filter(|b| b.id == target_id) {
                        bio.media_type = Some("Person".into());
                        bio.poster_url = photo;
                        bio.backdrop_url = String::new();
                        state.selected_media_for_details = Some(bio);
                    }
                    state.person_filmography = titles;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_season_and_scroll(
        &mut self,
        series_id: String,
        season_id: String,
        cx: &mut Context<Self>,
    ) {
        self.season_scroll_epoch = self.season_scroll_epoch.wrapping_add(1);
        self.select_season(series_id, season_id, cx);
    }

    pub fn select_season(&mut self, series_id: String, season_id: String, cx: &mut Context<Self>) {
        self.selected_season_id = Some(season_id.clone());
        self.details_season_dropdown_open = false;
        self.open_sort_dropdown = None;
        self.details_episode_search.clear();
        self.details_episodes_unwatched_only = false;
        self.details_episode_chunk = None;
        self.details_episodes_loading = true;

        if self.active_session.is_none() {
            self.details_episodes_loading = false;
            cx.notify();
            return;
        }
        cx.notify();
        let jf = self.jellyfin.clone();
        let pool = self.pool_view();
        let expected_series_id = series_id.clone();
        let expected_season_id = season_id.clone();
        // Every server's copy of the season (merged shows list several).
        let series_origins = self
            .selected_media_for_details
            .as_ref()
            .map(crate::backend::federation::item_origins)
            .unwrap_or_default();
        let Some(season) = self.details_seasons.iter().find(|s| s.key() == season_id) else {
            self.details_episodes_loading = false;
            return;
        };
        let season_origins = crate::backend::federation::season_origins(season);

        let generation = self.content_generation;
        self.details_epoch = self.details_epoch.wrapping_add(1);
        let epoch = self.details_epoch;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let eps = crate::tokio_rt::run_tokio(async move {
                pool.fetch_merged_episodes(&jf, &season_origins, &series_origins)
                    .await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation || state.details_epoch != epoch {
                    return;
                }
                let matches_series = state
                    .selected_media_for_details
                    .as_ref()
                    .map(|d| d.id == expected_series_id)
                    .unwrap_or(false);
                let matches_season =
                    state.selected_season_id.as_deref() == Some(expected_season_id.as_str());
                if !matches_series || !matches_season {
                    return;
                }
                state.details_episodes_loading = false;
                match eps {
                    Ok(list) => {
                        state.details_episode_chunk = Self::default_episode_chunk(&list);
                        state.details_episodes = list;
                    }
                    Err(err) => {
                        state.details_episodes.clear();
                        state.show_toast(
                            trf("Failed loading season episodes: {}", &[&format!("{err:#}")]),
                            true,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_details(&mut self, cx: &mut Context<Self>) {
        self.selected_media_for_details = None;
        self.person_filmography.clear();
        self.details_more_menu_open = false;
        self.details_season_dropdown_open = false;
        self.open_sort_dropdown = None;
        self.clear_hero_hover();
        cx.notify();
    }

    pub fn set_catalog_sort(
        &mut self,
        scope: &'static str,
        sort: CatalogSortBy,
        cx: &mut Context<Self>,
    ) {
        match scope {
            "movies" => self.movies_sort = sort,
            "shows" => self.shows_sort = sort,
            "custom" => self.custom_sort = sort,
            _ => {}
        }
        self.open_sort_dropdown = None;
        cx.notify();
    }

    pub fn reload_active_item_after_edit(&mut self, cx: &mut Context<Self>) {
        self.load_content(cx);
        match self.active_view_category() {
            ViewCategory::Music => self.load_music_catalog(cx),
            ViewCategory::Playlists => self.load_playlists_catalog(cx),
            _ => {}
        }

        if self.active_session.is_none() {
            return;
        }
        let Some(current) = self.selected_media_for_details.clone() else {
            return;
        };
        if current.is_person() {
            self.load_details_no_history(current, None, cx);
            return;
        }
        let kept_season_id = self.selected_season_id.clone();
        let jf = self.jellyfin.clone();
        let pool = self.pool_view();

        let generation = self.content_generation;
        let epoch = self.details_epoch;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let fetched = crate::tokio_rt::run_tokio(async move {
                pool.fetch_details_bundle(&jf, &current, kept_season_id)
                    .await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation || state.details_epoch != epoch {
                    return;
                }
                if let Ok((details, seasons, sid, episodes)) = fetched
                    && state
                        .selected_media_for_details
                        .as_ref()
                        .is_some_and(|m| m.same_card(&details))
                {
                    state.selected_media_for_details = Some(details);
                    if !seasons.is_empty() {
                        state.details_seasons = seasons;
                        state.selected_season_id = sid;
                        state.details_episodes = episodes;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_watched(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        let (origin, id) = self.admin_target(&item);
        let server = origin.as_deref().unwrap_or_default();
        let played = !item
            .state_for(origin.as_deref(), &id)
            .played
            .unwrap_or(false);
        if played {
            self.remove_download_for_item_if_watched(&item, cx);
        }
        self.write_copies(&item, server, &id, UserChange::Watched(played), false, cx);
    }

    pub fn download_for_item(&self, item: &MediaItem) -> Option<&OfflineDownload> {
        let session = self.session_for_item(item)?;
        let id = DownloadManager::id_for(&session.server_url, &session.user_id, &item.id);
        self.downloads.iter().find(|download| download.id == id)
    }

    fn download_id_for_source(
        &self,
        item: &MediaItem,
        source: Option<&crate::backend::models::MediaSourceItem>,
    ) -> Option<String> {
        let origin = source
            .and_then(|source| source.origin_server_id.as_deref())
            .or(item.origin_server_id.as_deref());
        let session = self.session_for_origin(origin)?;
        let expected_user = source
            .and_then(|source| source.origin_user_id.as_ref())
            .or(item.origin_user_id.as_ref());
        if expected_user.is_some_and(|user_id| user_id != &session.user_id) {
            return None;
        }
        let item_id = source
            .and_then(|source| source.origin_item_id.as_deref())
            .filter(|id| !id.is_empty())
            .unwrap_or(&item.id);
        Some(DownloadManager::id_for(
            &session.server_url,
            &session.user_id,
            item_id,
        ))
    }

    pub(crate) fn completed_download_id_for_item(
        &self,
        item: &MediaItem,
        source_override: Option<&SourceKey>,
    ) -> Option<String> {
        let manager = self.downloads_manager.as_ref()?;
        let sources = item.media_sources.as_deref().unwrap_or_default();
        let mut candidate_ids = Vec::new();
        if let Some(source) =
            source_override.and_then(|key| sources.iter().find(|s| s.matches(key)))
            && let Some(id) = self.download_id_for_source(item, Some(source))
        {
            candidate_ids.push(id);
        }
        if let Some(id) = self.download_id_for_source(item, None) {
            candidate_ids.push(id);
        }
        for source in sources {
            if let Some(id) = self.download_id_for_source(item, Some(source))
                && !candidate_ids.contains(&id)
            {
                candidate_ids.push(id);
            }
        }
        candidate_ids.into_iter().find(|id| {
            manager
                .find(id)
                .is_some_and(|download| download.status == DownloadStatus::Complete)
        })
    }

    pub fn play_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.active_session.is_none() {
            self.show_toast(tr("Connect to a server first"), true, cx);
            return;
        }
        let Some(manager) = self.downloads_manager.clone() else {
            self.show_toast(tr("Encrypted downloads are unavailable"), true, cx);
            return;
        };
        let Some(download) = manager.find(id) else {
            self.show_toast(tr("Download no longer exists"), true, cx);
            return;
        };
        if download.status != DownloadStatus::Complete {
            self.show_toast(tr("This download is not ready to play"), true, cx);
            return;
        }
        let server = match manager.start_playback_server(id) {
            Ok(server) => server,
            Err(error) => {
                self.show_toast(
                    trf(
                        "Could not play encrypted download: {}",
                        &[&format!("{error:#}")],
                    ),
                    true,
                    cx,
                );
                return;
            }
        };
        let item = download.media_item();
        self.offline_playback = Some(ActiveOfflinePlayback {
            item_key: item.ui_key(),
            server,
        });
        self.play_item(item, None, None, None, false, cx);
    }

    pub fn start_download(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        let Some(session) = self.session_for_item(&item) else {
            self.show_toast(tr("The server this title is on isn't connected"), true, cx);
            return;
        };
        let Some(manager) = self.downloads_manager.clone() else {
            self.show_toast(
                trf(
                    "Encrypted downloads are unavailable: {}",
                    &[&self.downloads_error.as_deref().unwrap_or("unknown error")],
                ),
                true,
                cx,
            );
            return;
        };
        let (id, should_start) = match manager.queue_item(&item, &session) {
            Ok(result) => result,
            Err(error) => {
                self.show_toast(
                    trf("Could not queue download: {}", &[&format!("{error:#}")]),
                    true,
                    cx,
                );
                return;
            }
        };
        self.refresh_downloads();
        cx.notify();
        if should_start {
            self.run_download(id, session, manager, cx);
        }
    }

    pub fn toggle_season_downloads(&mut self, items: &[MediaItem], cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }

        let active_ids: Vec<String> = items
            .iter()
            .filter_map(|item| self.download_for_item(item))
            .filter(|download| download.status.is_active())
            .map(|download| download.id.clone())
            .collect();
        if !active_ids.is_empty() {
            for id in active_ids {
                self.cancel_download(&id, cx);
            }
            return;
        }

        let pending_items: Vec<MediaItem> = items
            .iter()
            .filter(|item| {
                !self
                    .download_for_item(item)
                    .is_some_and(|download| download.status == DownloadStatus::Complete)
            })
            .cloned()
            .collect();
        if pending_items.is_empty() {
            self.select_nav_view("downloads", cx);
            return;
        }
        for item in pending_items {
            self.start_download(item, cx);
        }
    }

    pub fn cancel_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(manager) = self.downloads_manager.clone() else {
            return;
        };
        match manager.cancel(id) {
            Ok(true) => {
                self.refresh_downloads();
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => self.show_toast(
                trf("Could not cancel download: {}", &[&format!("{error:#}")]),
                true,
                cx,
            ),
        }
    }

    pub fn remove_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(manager) = self.downloads_manager.clone() else {
            return;
        };
        match manager.remove(id) {
            Ok(_) => {
                self.refresh_downloads();
                cx.notify();
            }
            Err(error) => self.show_toast(
                trf("Could not remove download: {}", &[&format!("{error:#}")]),
                true,
                cx,
            ),
        }
    }

    pub fn retry_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(manager) = self.downloads_manager.clone() else {
            return;
        };
        let Some(record) = manager.find(id) else {
            return;
        };
        let Some(session) = self
            .session_for_origin(record.origin_server_id.as_deref())
            .filter(|session| {
                session.user_id == record.user_id
                    && server_urls_equal(&session.server_url, &record.server_url)
            })
        else {
            self.show_toast(tr("Connect to this server to retry the download"), true, cx);
            return;
        };
        match manager.retry(id) {
            Ok(true) => {
                self.refresh_downloads();
                cx.notify();
                self.run_download(id.to_owned(), session, manager, cx);
            }
            Ok(false) => {}
            Err(error) => self.show_toast(
                trf("Could not retry download: {}", &[&format!("{error:#}")]),
                true,
                cx,
            ),
        }
    }

    pub fn set_auto_remove_downloads_when_watched(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.auto_remove_downloads_when_watched == enabled {
            return;
        }
        self.auto_remove_downloads_when_watched = enabled;
        if let Err(error) = self.cache.set_setting(
            "auto_remove_downloads_when_watched",
            if enabled { "true" } else { "false" },
        ) {
            self.show_toast(
                trf(
                    "Could not save download settings: {}",
                    &[&format!("{error:#}")],
                ),
                true,
                cx,
            );
        }
        cx.notify();
    }

    fn refresh_downloads(&mut self) {
        if let Some(manager) = &self.downloads_manager {
            self.downloads = manager.snapshot();
        }
    }

    fn reconcile_downloads(&mut self, cx: &mut Context<Self>) {
        if self.download_reconcile_running || self.offline_playback.is_some() {
            return;
        }
        let Some(manager) = self.downloads_manager.clone() else {
            return;
        };

        let mut sessions = self.active_session.iter().cloned().collect::<Vec<_>>();
        sessions.extend(self.saved_profiles.iter().cloned());
        let candidates = manager
            .snapshot()
            .into_iter()
            .filter(|download| download.status == DownloadStatus::Complete)
            .filter_map(|download| {
                let session = sessions
                    .iter()
                    .find(|session| {
                        session.user_id == download.user_id
                            && server_urls_equal(&session.server_url, &download.server_url)
                    })?
                    .clone();
                Some((download, session))
            })
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return;
        }

        self.download_reconcile_running = true;
        self.download_reconcile_last_at = Some(Instant::now());
        let jellyfin = self.jellyfin.clone();
        let manager_for_checks = manager.clone();
        cx.spawn(async move |this, cx| {
            let results = crate::tokio_rt::run_tokio(async move {
                use futures::StreamExt;
                futures::stream::iter(candidates)
                    .map(|(download, session)| {
                        let jellyfin = jellyfin.clone();
                        let manager = manager_for_checks.clone();
                        async move {
                            let id = download.id.clone();
                            let result = manager
                                .reconcile_download(
                                    &jellyfin,
                                    &id,
                                    &session.server_url,
                                    &session.user_id,
                                    &session.token,
                                )
                                .await;
                            (id, session, result)
                        }
                    })
                    .buffer_unordered(4)
                    .collect::<Vec<_>>()
                    .await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                state.download_reconcile_running = false;
                let mut requeued = Vec::new();
                for (id, session, result) in results {
                    match result {
                        Ok(true) => requeued.push((id, session)),
                        Ok(false) => {}
                        Err(error) => {
                            log::warn!("Could not reconcile offline download {id}: {error:#}");
                        }
                    }
                }
                state.refresh_downloads();
                for (id, session) in requeued {
                    state.run_download(id, session, manager.clone(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_download(
        &mut self,
        id: String,
        session: JellyfinSession,
        manager: Arc<DownloadManager>,
        cx: &mut Context<Self>,
    ) {
        let jellyfin = self.jellyfin.clone();
        let manager_for_progress = manager.clone();
        let progress_id = id.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let status = manager_for_progress.find(&progress_id).map(|r| r.status);
                let _ = this.update(cx, |state, cx| {
                    state.refresh_downloads();
                    cx.notify();
                });
                if !status.is_some_and(DownloadStatus::is_active) {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let download_id = id.clone();
            let manager_for_download = manager.clone();
            let result = crate::tokio_rt::run_tokio(async move {
                manager_for_download
                    .download(
                        &jellyfin,
                        &download_id,
                        &session.server_url,
                        &session.user_id,
                        &session.token,
                    )
                    .await
            })
            .await;
            let error_message = result
                .as_ref()
                .err()
                .map(|error| crate::backend::jellyfin::user_facing_error(error));
            if let Some(message) = &error_message
                && let Err(error) = manager.fail(&id, message.clone())
            {
                log::error!("Could not persist failed download state: {error:#}");
            }
            let _ = this.update(cx, |state, cx| {
                state.refresh_downloads();
                if let Some(message) = error_message {
                    state.show_toast(trf("Download failed: {}", &[&message]), true, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_download_for_item_if_watched(&mut self, item: &MediaItem, cx: &mut Context<Self>) {
        if !self.auto_remove_downloads_when_watched {
            return;
        }
        let Some(session) = self.session_for_item(item) else {
            return;
        };
        let id = DownloadManager::id_for(&session.server_url, &session.user_id, &item.id);
        let Some(manager) = self.downloads_manager.clone() else {
            return;
        };
        match manager.remove_if_complete(&id) {
            Ok(true) => {
                self.refresh_downloads();
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => self.show_toast(
                trf(
                    "Could not remove watched download: {}",
                    &[&format!("{error:#}")],
                ),
                true,
                cx,
            ),
        }
    }

    pub fn toggle_favorite(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        let (origin, id) = self.admin_target(&item);
        let current = if self.federation_settings.sync_favorites {
            item.is_favorite
        } else {
            item.state_for(origin.as_deref(), &id).favorite
        };
        let favorite = !current.unwrap_or(false);
        self.write_copies(
            &item,
            origin.as_deref().unwrap_or_default(),
            &id,
            UserChange::Favorite(favorite),
            false,
            cx,
        );
    }

    fn mirror_completed(&mut self, item: &MediaItem, cx: &mut Context<Self>) {
        let server = item.origin_server_id.as_deref().unwrap_or_default();
        self.remove_download_for_item_if_watched(item, cx);
        self.apply_user_change(server, &item.id, UserChange::Watched(true));
        self.write_copies(item, server, &item.id, UserChange::Watched(true), true, cx);
    }

    /// Keep same-server siblings together and respect this profile’s cross-server choices.
    fn write_copies(
        &mut self,
        item: &MediaItem,
        server: &str,
        id: &str,
        change: UserChange,
        skip_current: bool,
        cx: &mut Context<Self>,
    ) {
        let pool = self.pool_view();
        let Some((tag, _)) = pool.get(Some(server)) else {
            self.show_toast(tr("This version's server is offline"), true, cx);
            return;
        };
        let cross = self.federation_active()
            && match change {
                UserChange::Favorite(_) => self.federation_settings.sync_favorites,
                UserChange::Watched(_) => self.federation_settings.sync_watched,
                UserChange::Progress(_) => false,
            };
        let card = self.full_card(item).unwrap_or(item);
        let targets = pool.write_targets(card, &tag.server_id, id, cross, skip_current);
        if targets.is_empty() {
            return;
        }
        let generation = self.content_generation;
        let jf = self.jellyfin.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let results =
                crate::tokio_rt::run_tokio(federation::send_changes(jf, targets, change)).await;
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation {
                    return;
                }
                let total = results.len();
                let mut saved = 0;
                for (server, id, ok) in results {
                    if ok {
                        state.apply_user_change(&server, &id, change);
                        saved += 1;
                    }
                }
                if saved < total {
                    state.show_toast(
                        trf(
                            "Updated {} of {} copies. Check server connections and sign-ins.",
                            &[&saved, &total],
                        ),
                        true,
                        cx,
                    );
                } else if !skip_current {
                    let status = match change {
                        UserChange::Watched(true) => tr("Marked as watched"),
                        UserChange::Watched(false) => tr("Marked as unwatched"),
                        UserChange::Favorite(true) => tr("Added to favorites"),
                        UserChange::Favorite(false) => tr("Removed from favorites"),
                        UserChange::Progress(_) => unreachable!(),
                    };
                    state.show_toast(status, false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn update_local_playback_position(&mut self, server: &str, id: &str, secs: i64) {
        self.apply_user_change(server, id, UserChange::Progress(secs.max(0)));
    }

    fn apply_user_change(&mut self, server: &str, id: &str, change: UserChange) {
        let update = |m: &mut MediaItem| {
            m.update_copy(server, id, |state| match change {
                UserChange::Watched(played) => {
                    state.played = Some(played);
                    if played {
                        state.progress = Some(0);
                    }
                }
                UserChange::Favorite(favorite) => state.favorite = Some(favorite),
                UserChange::Progress(pos) => state.progress = Some(pos),
            });
        };
        for items in [
            &mut self.continue_watching,
            &mut self.next_up_shows,
            &mut self.recently_added,
            &mut self.recently_added_movies,
            &mut self.recently_added_shows,
            &mut self.movies_catalog,
            &mut self.shows_catalog,
            &mut self.youtube_catalog,
            &mut self.hero_items,
            &mut self.details_episodes,
            &mut self.music_albums,
            &mut self.music_suggestions,
            &mut self.music_playlists,
            &mut self.music_songs,
            &mut self.music_collections,
            &mut self.music_drill_items,
            &mut self.playlists_catalog,
        ]
        .into_iter()
        .chain(self.library_items.values_mut())
        {
            items.iter_mut().for_each(update);
        }
        if let Some(s) = self.federation_snapshots.get_mut(server) {
            for items in [
                &mut s.continue_watching,
                &mut s.next_up,
                &mut s.recent,
                &mut s.recent_movies,
                &mut s.recent_shows,
                &mut s.movies,
                &mut s.shows,
                &mut s.youtube,
            ] {
                items.iter_mut().for_each(update);
            }
            if matches!(change, UserChange::Watched(true)) {
                s.continue_watching
                    .retain(|m| !m.has_origin(Some(server), id));
            }
        }
        self.selected_media_for_details
            .iter_mut()
            .chain(self.music_drill_item.iter_mut())
            .for_each(update);
        if let Some(mp) = self.music_player.as_mut() {
            update(&mut mp.current_item);
            mp.queue.iter_mut().for_each(update);
        }
        if let UserChange::Watched(played) = change {
            if played {
                self.continue_watching.retain(|m| {
                    !m.has_origin(Some(server), id) || m.playback_position_seconds.unwrap_or(0) > 0
                });
            }
            for s in &mut self.details_seasons {
                if s.id == id && s.origin_server_id.as_deref() == Some(server) {
                    s.is_played = Some(played);
                }
            }
        }
    }

    pub fn play_item(
        &mut self,
        item: MediaItem,
        source_override: Option<SourceKey>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
        cx: &mut Context<Self>,
    ) {
        let item_key = item.ui_key();
        if self
            .offline_playback
            .as_ref()
            .is_some_and(|offline| offline.item_key != item_key)
        {
            self.offline_playback = None;
        }
        if self.offline_playback.is_none()
            && self.syncplay_group.is_none()
            && let Some(download_id) =
                self.completed_download_id_for_item(&item, source_override.as_ref())
        {
            self.play_download(&download_id, cx);
            return;
        }
        if self.active_session.is_none() {
            self.show_toast(tr("Connect to a server first"), true, cx);
            return;
        }
        let is_series = item
            .media_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Series"))
            .unwrap_or(false);

        if is_series {
            let item = self.full_card(&item).unwrap_or(&item);
            let pool = self.pool_view();
            let targets: Vec<(
                crate::backend::federation::OriginTag,
                JellyfinSession,
                String,
            )> = crate::backend::federation::item_origins(item)
                .into_iter()
                .filter_map(|o| {
                    let (t, s) = pool.get(Some(&o.server_id))?;
                    if o.user_id.as_ref().is_some_and(|uid| uid != &s.user_id) {
                        return None;
                    }
                    Some((t.clone(), s.clone(), o.item_id))
                })
                .collect();
            if targets.is_empty() {
                self.show_toast(tr("The server this show is on isn't connected"), true, cx);
                return;
            }
            let jf = self.jellyfin.clone();
            let prefs = self.media_prefs.clone();
            let mpv_cfg = self.mpv_settings.clone();

            self.show_toast(
                trf("Finding next episode for {}...", &[&item.title]),
                false,
                cx,
            );

            let generation = self.content_generation;
            cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let target_ep: anyhow::Result<MediaItem> = crate::tokio_rt::run_tokio(async move {
                    use crate::backend::federation as fed;
                    let copies = futures::future::join_all(targets.into_iter().map(
                        |(tag, sess, series_id)| {
                            let jf = jf.clone();
                            async move {
                                let (url, uid, tok) =
                                    (&sess.server_url, &sess.user_id, &sess.token);
                                if let Ok(next) =
                                    jf.fetch_next_up(url, uid, tok, 1, Some(&series_id)).await
                                    && let Some(mut ep) = next
                                        .into_iter()
                                        .find(|ep| ep.series_id.as_ref() == Some(&series_id))
                                {
                                    fed::tag_item(&mut ep, &tag);
                                    return (true, vec![ep]);
                                }
                                let mut episodes: Vec<_> = jf
                                    .get_series_episodes(url, &series_id, uid, tok)
                                    .await
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter_map(|e| serde_json::to_value(e).ok())
                                    .map(|v| normalize_jellyfin_item(&v, url))
                                    .collect();
                                fed::tag_items(&mut episodes, &tag);
                                (false, episodes)
                            }
                        },
                    ))
                    .await;
                    fed::choose_series_episode(copies)
                        .ok_or_else(|| anyhow::anyhow!(tr("No playable episodes found for series")))
                })
                .await;

                let _ = this.update(cx, |state, cx| {
                    if state.content_generation != generation {
                        return;
                    }
                    match target_ep {
                        Ok(ep) => {
                            state.spawn_mpv_for_item(
                                ep,
                                None,
                                audio_override,
                                subtitle_override,
                                resume,
                                prefs,
                                mpv_cfg,
                                None,
                                false,
                                cx,
                            );
                        }
                        Err(e) => {
                            state.show_toast(trf("Playback error: {}", &[&e]), true, cx);
                        }
                    }
                });
            })
            .detach();
            return;
        }

        let is_audio = item
            .media_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Audio"))
            .unwrap_or(false);

        if is_audio {
            self.start_music_track_at(
                vec![item],
                0,
                false,
                Vec::new(),
                MusicRepeatMode::Off,
                false,
                false,
                source_override,
                audio_override,
                resume,
                cx,
            );
            return;
        }

        let prefs = self.media_prefs.clone();
        let mpv_cfg = self.mpv_settings.clone();
        self.spawn_mpv_for_item(
            item,
            source_override,
            audio_override,
            subtitle_override,
            resume,
            prefs,
            mpv_cfg,
            None,
            false,
            cx,
        );
    }

    pub fn update_subtitle_settings(
        &mut self,
        settings: SubtitleStyleSettings,
        cx: &mut Context<Self>,
    ) {
        self.subtitle_settings = settings;
        let _ = self.cache.set_subtitle_settings(&settings);
        cx.notify();
    }

    pub fn close_active_pip_window(&mut self, report_stop: bool, cx: &mut Context<Self>) {
        self.pip_release_sub = None;
        if let Some(sess) = self.active_pip_session.take() {
            let snap = sess.player.snapshot();
            sess.player.shutdown();
            if report_stop {
                self.stop_inbuilt_session(&sess, &snap, true, cx);
            }
        }
        if let Some(handle) = self.active_pip_window.take() {
            cx.defer(move |app| {
                let _ = handle.update(app, |_, win, _| {
                    win.remove_window();
                });
            });
        }
        cx.notify();
    }

    /// Progress reporting for playing `item`, to the server it is streamed from.
    pub fn create_playback_reporter(
        &self,
        item: &MediaItem,
        media_source_id: Option<String>,
        initial_pos_secs: f64,
    ) -> PlaybackSessionReporter {
        self.reporter_for(
            self.session_for_item(item).as_ref(),
            PlaybackReportMeta::new(&item.id, media_source_id),
            initial_pos_secs,
        )
    }

    fn reporter_for(
        &self,
        sess: Option<&JellyfinSession>,
        meta: PlaybackReportMeta,
        initial_pos_secs: f64,
    ) -> PlaybackSessionReporter {
        let (url, tok) = sess
            .map(|s| (s.server_url.clone(), s.token.clone()))
            .unwrap_or_default();
        PlaybackSessionReporter::spawn(self.jellyfin.clone(), url, tok, meta, initial_pos_secs)
    }

    pub fn stop_inbuilt_session(
        &mut self,
        sess_info: &InbuiltPlaybackSession,
        snap: &PlayerSnapshot,
        refresh_after_stop: bool,
        cx: &mut Context<Self>,
    ) {
        let pos_secs = effective_playback_stop_secs(
            snap.position_secs,
            snap.duration_secs,
            snap.file_loaded,
            snap.eof_reached,
            sess_info.reporter.initial_position_secs(),
        );
        self.update_local_playback_position(
            sess_info
                .item
                .origin_server_id
                .as_deref()
                .unwrap_or_default(),
            &sess_info.item.id,
            pos_secs.round() as i64,
        );
        let completed = snap.eof_reached
            || (snap.duration_secs > 60.0 && pos_secs >= snap.duration_secs * 0.90);
        if completed && self.session_for_item(&sess_info.item).is_some() {
            self.mirror_completed(&sess_info.item, cx);
        }
        let was_offline_playback = self
            .offline_playback
            .as_ref()
            .is_some_and(|offline| offline.server.url == sess_info.stream_url);
        if was_offline_playback {
            self.offline_playback = None;
            self.reconcile_downloads(cx);
        }

        let Some(stop_fut) = sess_info.reporter.stop_future(pos_secs) else {
            if refresh_after_stop {
                self.reload_active_item_after_edit(cx);
            }
            return;
        };

        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            crate::tokio_rt::run_tokio(stop_fut).await;
            if refresh_after_stop {
                let _ = this.update(cx, |state, cx| {
                    if state.content_generation != generation {
                        return;
                    }
                    state.reload_active_item_after_edit(cx);
                });
            }
        })
        .detach();
    }

    pub fn flush_active_playback_on_app_close(
        &mut self,
        stopped_inbuilt: Option<(InbuiltPlaybackSession, PlayerSnapshot)>,
    ) {
        self.active_inbuilt_player = None;
        if let Some((sess, snap)) = stopped_inbuilt {
            let pos_secs = effective_playback_stop_secs(
                snap.position_secs,
                snap.duration_secs,
                snap.file_loaded,
                snap.eof_reached,
                sess.reporter.initial_position_secs(),
            );
            sess.reporter
                .stop_blocking(pos_secs, Duration::from_millis(1600));
        }
        if let Some(pip_sess) = self.active_pip_session.take() {
            let snap = pip_sess.player.snapshot();
            pip_sess.player.shutdown();
            let pos_secs = effective_playback_stop_secs(
                snap.position_secs,
                snap.duration_secs,
                snap.file_loaded,
                snap.eof_reached,
                pip_sess.reporter.initial_position_secs(),
            );
            pip_sess
                .reporter
                .stop_blocking(pos_secs, Duration::from_millis(1600));
        }
        self.pip_release_sub = None;
        self.active_pip_window = None;

        if let Some(mp) = self.music_player.take() {
            let snap = mp.player.snapshot();
            mp.player.shutdown();
            let pos = effective_playback_stop_secs(
                snap.position_secs,
                snap.duration_secs,
                snap.file_loaded,
                snap.eof_reached,
                mp.reporter.initial_position_secs(),
            );
            mp.reporter.stop_blocking(pos, Duration::from_millis(1200));
        }

        for rec in &self.active_external_sessions {
            let snapshot = rec.lock().ok().map(|g| {
                (
                    g.reporter.clone(),
                    g.last_pos_secs,
                    g.last_paused,
                    g.observed_valid_pos,
                    g.finished,
                )
            });
            if let Some((reporter, pos, paused, observed, finished)) = snapshot
                && !finished
                && observed
            {
                reporter.report_progress_blocking(pos, paused, Duration::from_millis(1200));
            }
        }
    }

    pub fn activate_inbuilt_session(
        &mut self,
        mut session: InbuiltPlaybackSession,
        cx: &mut Context<Self>,
    ) {
        if session.syncplay_group.is_none() {
            session.syncplay_group = self.syncplay_group.clone();
        }
        if session.syncplay_playlist_item_id.is_none() {
            session.syncplay_playlist_item_id = self.syncplay_playlist_item_id.clone();
        }
        if self.syncplay_pending_local_item_id.as_deref() == Some(session.item.id.as_str()) {
            self.syncplay_pending_local_item_id = None;
        }
        let playlist_item_id = session.syncplay_playlist_item_id.clone();
        self.pip_release_sub = None;
        if let Some(prev_pip) = self.active_pip_session.take()
            && !Arc::ptr_eq(&prev_pip.player, &session.player)
        {
            let snap = prev_pip.player.snapshot();
            prev_pip.player.shutdown();
            self.stop_inbuilt_session(&prev_pip, &snap, false, cx);
        }
        if let Some(prev_win) = self.active_pip_window.take() {
            cx.defer(move |app| {
                let _ = prev_win.update(app, |_, win, _| {
                    win.remove_window();
                });
            });
        }
        if let Some(prev_player) = self.active_inbuilt_player.take()
            && let Some((prev_sess, live_snap)) =
                prev_player.update(cx, |v, cx| v.close_from_state(cx))
        {
            self.stop_inbuilt_session(&prev_sess, &live_snap, false, cx);
        }
        let state_entity = cx.entity();
        let view = cx.new(|p_cx| InbuiltPlayerView::open(state_entity, session, p_cx));
        self.active_inbuilt_player = Some(view);
        if let Some(command) = self.pending_syncplay_command.take() {
            if command.playlist_item_id.as_deref() == playlist_item_id.as_deref() {
                self.apply_syncplay_command(command, cx);
            } else {
                self.pending_syncplay_command = Some(command);
            }
        }
        if let Err(error) = crate::audio::fade_out_menu_music() {
            log::warn!("Could not fade menu music for video playback: {error:#}");
        }
        self.context_menu = None;
        self.text_input_menu = None;
        self.details_more_menu_open = false;
        if let Some(main_win) = self.main_window_handle {
            cx.defer(move |app| {
                let _ = main_win.update(app, |_, win, _| {
                    win.activate_window();
                });
            });
        }
        cx.notify();
    }

    /// Everything mpv needs to play `item`, plus the version picked, whether the server is on the
    /// LAN, how it is streamed, and the copy of `item` actually played (on the server its
    /// version is on, with that server's ids).
    pub fn build_inbuilt_playback_request(
        &self,
        item: &MediaItem,
        source_override: Option<&SourceKey>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
    ) -> Option<(
        InbuiltPlaybackRequest,
        Option<String>,
        bool,
        String,
        MediaItem,
        bool,
    )> {
        self.build_inbuilt_playback_request_with_mode(
            item,
            source_override,
            audio_override,
            subtitle_override,
            resume,
            false,
        )
    }

    fn build_inbuilt_playback_request_with_mode(
        &self,
        item: &MediaItem,
        source_override: Option<&SourceKey>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
        audio_only: bool,
    ) -> Option<(
        InbuiltPlaybackRequest,
        Option<String>,
        bool,
        String,
        MediaItem,
        bool,
    )> {
        let (target, sess) = self.playback_target(item, source_override)?;
        let item = &target;
        let is_audio = item
            .media_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Audio"))
            .unwrap_or(false);

        let selected_src = item.media_sources.as_ref().and_then(|srcs| {
            source_override
                .and_then(|sid| srcs.iter().find(|s| s.matches(sid)))
                .or_else(|| srcs.first())
        });
        let resolved_source_id = selected_src.map(|s| s.id.clone());

        let tracks: &[crate::backend::models::MediaStreamTrack] = selected_src
            .map(|s| s.media_streams.as_slice())
            .or(item.media_streams.as_deref())
            .unwrap_or(&[]);

        let prefs = &self.media_prefs;
        let mpv_cfg = &self.mpv_settings;

        let chosen_audio_idx = audio_override.or_else(|| {
            audio_ranker::score_and_rank_audio_tracks(item, tracks, &prefs.preferred_audio_language)
                .first()
                .map(|r| r.track.index)
        });
        let chosen_audio_lang = chosen_audio_idx.and_then(|idx| {
            tracks
                .iter()
                .find(|t| t.index == idx)
                .and_then(|t| t.language.as_deref())
        });

        let chosen_sub_idx = match subtitle_override {
            Some(explicit) => explicit,
            None => audio_ranker::select_preferred_subtitle_track(
                tracks,
                &prefs.default_subtitle_mode,
                &prefs.preferred_subtitle_language,
                chosen_audio_lang,
            ),
        };

        // mpv numbers only the tracks inside the stream. Files stored next to the video (which
        // Jellyfin lists first) are not part of it, so they are left out of the numbering.
        let aid_arg = chosen_audio_idx.map(|jf_idx| {
            let pos = tracks
                .iter()
                .filter(|t| t.stream_type.eq_ignore_ascii_case("Audio") && !t.is_external)
                .position(|t| t.index == jf_idx)
                .map(|p| p + 1)
                .unwrap_or(1);
            pos.to_string()
        });

        let is_sub = |t: &&crate::backend::models::MediaStreamTrack| {
            t.stream_type.eq_ignore_ascii_case("Subtitle")
        };
        let embedded_subs: Vec<_> = tracks
            .iter()
            .filter(is_sub)
            .filter(|t| !t.is_external)
            .collect();
        let mut external_subtitles: Vec<ExternalSubtitle> = Vec::new();
        if !is_audio && !audio_only {
            for t in tracks.iter().filter(is_sub).filter(|t| t.is_external) {
                let Some(url) = crate::backend::normalizer::build_subtitle_stream_url(
                    &sess.server_url,
                    &item.id,
                    resolved_source_id.as_deref(),
                    t.index,
                    &t.codec,
                ) else {
                    continue;
                };
                let title = t
                    .display_title
                    .clone()
                    .or_else(|| t.title.clone())
                    .or_else(|| t.language.clone())
                    .unwrap_or_else(|| "External".to_string());
                external_subtitles.push(ExternalSubtitle {
                    url,
                    title,
                    lang: t.language.clone(),
                    mpv_track_id: embedded_subs.len() + external_subtitles.len() + 1,
                    select: chosen_sub_idx == Some(t.index),
                });
            }
        }

        let sid_arg = match chosen_sub_idx {
            // An external file is selected when it is added, after the stream has loaded.
            Some(_) if external_subtitles.iter().any(|s| s.select) => Some("no".to_string()),
            Some(jf_idx) => Some(
                embedded_subs
                    .iter()
                    .position(|t| t.index == jf_idx)
                    .map(|p| (p + 1).to_string())
                    .unwrap_or_else(|| "1".to_string()),
            ),
            None => Some("no".to_string()),
        };
        // With subtitles off, load a track inside the stream anyway, hidden, so `V` or the
        // subtitle menu can show it later without mpv reading the stream again (a rebuffer).
        let hidden_sub_idx = if chosen_sub_idx.is_none() && !is_audio && !audio_only {
            audio_ranker::select_hidden_subtitle_track(tracks, &prefs.preferred_subtitle_language)
        } else {
            None
        };
        let subtitle_hidden = hidden_sub_idx.is_some();
        let sid_arg = match hidden_sub_idx {
            Some(jf_idx) => embedded_subs
                .iter()
                .position(|t| t.index == jf_idx)
                .map(|p| (p + 1).to_string())
                .or(sid_arg),
            None => sid_arg,
        };

        let alang_arg = if aid_arg.is_none() {
            let arg = audio_ranker::get_mpv_audio_lang_arg(&prefs.preferred_audio_language);
            if arg.is_empty() {
                None
            } else {
                Some(arg.to_string())
            }
        } else {
            None
        };

        let is_downloaded = self
            .offline_playback
            .as_ref()
            .is_some_and(|offline| offline.item_key == item.ui_key());
        let stream_url = if is_downloaded {
            self.offline_playback
                .as_ref()
                .map(|offline| offline.server.url.clone())?
        } else {
            {
                crate::backend::normalizer::build_stream_url_with_options(
                    &sess.server_url,
                    &item.id,
                    resolved_source_id.as_deref(),
                    is_audio,
                )
            }
        };

        let start_secs = if resume {
            item.playback_position_seconds
                .filter(|&s| s > 0)
                .map(|s| s as u64)
        } else {
            None
        };

        let title = if let (Some(series), Some(sn), Some(en)) =
            (&item.series_title, item.season_number, item.episode_number)
        {
            format!("{} — S{:02}E{:02}: {}", series, sn, en, item.title)
        } else {
            item.title.clone()
        };

        let method_label = if is_downloaded {
            tr("Downloaded Copy").to_string()
        } else if is_audio {
            "DirectPlay (Audio Stream)".to_string()
        } else {
            "DirectPlay".to_string()
        };

        let req = InbuiltPlaybackRequest {
            item_id: item.id.clone(),
            stream_url,
            title,
            start_seconds: start_secs,
            hwdec: mpv_cfg.hwdec.clone(),
            cache_size: mpv_cfg.cache_size.clone(),
            audio_passthrough: mpv_cfg.audio_passthrough,
            token: Some(sess.token),
            audio_id: aid_arg,
            subtitle_id: sid_arg,
            subtitle_hidden,
            audio_lang: alang_arg,
            subtitle_lang: Some(prefs.preferred_subtitle_language.clone()),
            subtitle_style: self.subtitle_settings,
            external_subtitles,
            audio_only,
            initial_volume: audio_only.then_some(self.music_volume),
            initial_muted: audio_only && self.music_muted,
        };
        let is_local = is_probable_local_url(&sess.server_url);
        Some((
            req,
            resolved_source_id,
            is_local,
            method_label,
            target,
            is_downloaded,
        ))
    }

    pub fn play_music_queue(
        &mut self,
        queue: Vec<MediaItem>,
        start_index: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if queue.is_empty() {
            self.show_toast(tr("No playable tracks found"), true, cx);
            return;
        }
        let idx = start_index.min(queue.len() - 1);
        let shuffle_order = if shuffle {
            build_shuffle_order(queue.len(), idx)
        } else {
            Vec::new()
        };
        let (repeat, art_expanded) = self
            .music_player
            .as_ref()
            .map(|mp| (mp.repeat, mp.art_expanded))
            .unwrap_or((MusicRepeatMode::Off, false));
        self.start_music_track_at(
            queue,
            idx,
            shuffle,
            shuffle_order,
            repeat,
            art_expanded,
            false,
            None,
            None,
            false,
            cx,
        );
    }

    pub fn music_play_queue_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(mp) = self.music_player.as_ref() else {
            return;
        };
        if index >= mp.queue.len() {
            return;
        }
        let queue = mp.queue.clone();
        let shuffle = mp.shuffle;
        let shuffle_order = if shuffle {
            build_shuffle_order(queue.len(), index)
        } else {
            Vec::new()
        };
        let repeat = mp.repeat;
        let art_expanded = mp.art_expanded;
        let queue_open = mp.queue_open;
        self.start_music_track_at(
            queue,
            index,
            shuffle,
            shuffle_order,
            repeat,
            art_expanded,
            queue_open,
            None,
            None,
            false,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn start_music_track_at(
        &mut self,
        queue: Vec<MediaItem>,
        idx: usize,
        shuffle: bool,
        shuffle_order: Vec<usize>,
        repeat: MusicRepeatMode,
        art_expanded: bool,
        queue_open: bool,
        source_override: Option<SourceKey>,
        audio_override: Option<i32>,
        resume: bool,
        cx: &mut Context<Self>,
    ) {
        if self.active_session.is_none() {
            self.show_toast(tr("Connect to a server first"), true, cx);
            return;
        }
        if mpv_runner::find_libmpv_library().is_none() {
            self.active_modal = Some(ActiveModal::Settings(SettingsTab::Engine));
            self.show_toast(
                tr("Inbuilt player engine (libmpv) not installed — install it in Engine settings to play music"),
                true,
                cx,
            );
            return;
        }

        // Stop any fullscreen/PiP video session cleanly before starting inbuilt audio playback.
        if let Some(prev_player) = self.active_inbuilt_player.take()
            && let Some((prev_sess, live_snap)) =
                prev_player.update(cx, |v, cx| v.close_from_state(cx))
        {
            self.stop_inbuilt_session(&prev_sess, &live_snap, false, cx);
        }
        if self.active_pip_session.is_some() || self.active_pip_window.is_some() {
            self.close_active_pip_window(true, cx);
        }

        self.shutdown_active_music_session(cx);

        let Some(track) = queue.get(idx).cloned() else {
            return;
        };
        let Some((req, resolved_source_id, _, _, played, _)) = self
            .build_inbuilt_playback_request_with_mode(
                &track,
                source_override.as_ref(),
                audio_override,
                None,
                resume,
                true,
            )
        else {
            self.show_toast(tr("The server this track is on isn't connected"), true, cx);
            return;
        };
        let initial_position = req.start_seconds.unwrap_or_default() as f64;
        let reporter = self.create_playback_reporter(&played, resolved_source_id, initial_position);

        match InbuiltMpvPlayer::start(req) {
            Ok(player) => {
                self.music_player = Some(MusicPlayerState {
                    player: Arc::new(player),
                    reporter,
                    current_item: track,
                    queue,
                    current_index: idx,
                    shuffle,
                    shuffle_order,
                    repeat,
                    art_expanded,
                    queue_open,
                    report_started: false,
                    last_report_at: Instant::now(),
                    last_report_paused: None,
                    last_report_secs: initial_position,
                });
                cx.notify();
            }
            Err(e) => {
                self.show_toast(
                    trf(
                        "Failed playing music track: {}",
                        &[&crate::backend::jellyfin::user_facing_error(&e)],
                    ),
                    true,
                    cx,
                );
            }
        }
    }

    fn shutdown_active_music_session(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.music_player.take() {
            let snap = prev.player.snapshot();
            prev.player.shutdown();
            let pos = effective_playback_stop_secs(
                snap.position_secs,
                snap.duration_secs,
                snap.file_loaded,
                snap.eof_reached,
                prev.reporter.initial_position_secs(),
            );
            if let Some(fut) = prev.reporter.stop_future(pos) {
                cx.spawn(async move |_: WeakEntity<Self>, _| {
                    crate::tokio_rt::run_tokio(fut).await;
                })
                .detach();
            }
        }
    }

    pub fn stop_music_player(&mut self, cx: &mut Context<Self>) {
        self.shutdown_active_music_session(cx);
        cx.notify();
    }

    pub fn music_toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(mp) = self.music_player.as_ref() {
            mp.player.toggle_pause();
            cx.notify();
        }
    }

    pub fn music_seek_absolute(&mut self, secs: f64, cx: &mut Context<Self>) {
        if let Some(mp) = self.music_player.as_ref() {
            mp.player.seek_absolute(secs.max(0.0));
            cx.notify();
        }
    }

    pub fn music_set_volume(&mut self, vol: f64, cx: &mut Context<Self>) {
        let clamped = vol.clamp(0.0, 100.0);
        self.music_volume = clamped;
        if clamped > 0.5 && self.music_muted {
            self.music_muted = false;
            if let Some(mp) = self.music_player.as_ref() {
                mp.player.set_muted(false);
            }
        }
        if let Some(mp) = self.music_player.as_ref() {
            mp.player.set_volume(clamped);
        }
        cx.notify();
    }

    pub fn music_adjust_volume(&mut self, delta: f64, cx: &mut Context<Self>) {
        if delta.abs() < f64::EPSILON || (self.music_muted && delta < 0.0) {
            return;
        }
        let base = if self.music_muted {
            0.0
        } else {
            self.music_volume
        };
        self.music_set_volume(base + delta, cx);
    }

    pub fn music_toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.music_muted = !self.music_muted;
        if let Some(mp) = self.music_player.as_ref() {
            mp.player.set_muted(self.music_muted);
            cx.notify();
        }
    }

    pub fn music_toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        if let Some(mp) = self.music_player.as_mut() {
            mp.shuffle = !mp.shuffle;
            mp.shuffle_order = if mp.shuffle {
                build_shuffle_order(mp.queue.len(), mp.current_index)
            } else {
                Vec::new()
            };
            cx.notify();
        }
    }

    pub fn music_cycle_repeat(&mut self, cx: &mut Context<Self>) {
        if let Some(mp) = self.music_player.as_mut() {
            mp.repeat = mp.repeat.cycle();
            cx.notify();
        }
    }

    pub fn music_toggle_art_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(mp) = self.music_player.as_mut() {
            mp.art_expanded = !mp.art_expanded;
            cx.notify();
        }
    }

    pub fn music_toggle_queue_open(&mut self, cx: &mut Context<Self>) {
        if let Some(mp) = self.music_player.as_mut() {
            mp.queue_open = !mp.queue_open;
            cx.notify();
        }
    }

    pub fn music_next_track(&mut self, auto_advanced: bool, cx: &mut Context<Self>) {
        let Some(mp) = self.music_player.as_ref() else {
            return;
        };
        let next = compute_next_music_index(
            mp.queue.len(),
            mp.current_index,
            mp.shuffle,
            &mp.shuffle_order,
            mp.repeat,
            auto_advanced,
        );
        let Some(next_idx) = next else {
            if auto_advanced {
                self.stop_music_player(cx);
            }
            return;
        };
        let queue = mp.queue.clone();
        let shuffle = mp.shuffle;
        let shuffle_order = mp.shuffle_order.clone();
        let repeat = mp.repeat;
        let art_expanded = mp.art_expanded;
        let queue_open = mp.queue_open;
        self.start_music_track_at(
            queue,
            next_idx,
            shuffle,
            shuffle_order,
            repeat,
            art_expanded,
            queue_open,
            None,
            None,
            false,
            cx,
        );
    }

    pub fn music_prev_track(&mut self, cx: &mut Context<Self>) {
        let Some(mp) = self.music_player.as_ref() else {
            return;
        };
        let snap = mp.player.snapshot();
        if snap.position_secs > 4.0 {
            mp.player.seek_absolute(0.0);
            cx.notify();
            return;
        }
        let prev = compute_prev_music_index(
            mp.queue.len(),
            mp.current_index,
            mp.shuffle,
            &mp.shuffle_order,
            mp.repeat,
        );
        let Some(prev_idx) = prev else {
            mp.player.seek_absolute(0.0);
            cx.notify();
            return;
        };
        let queue = mp.queue.clone();
        let shuffle = mp.shuffle;
        let shuffle_order = mp.shuffle_order.clone();
        let repeat = mp.repeat;
        let art_expanded = mp.art_expanded;
        let queue_open = mp.queue_open;
        self.start_music_track_at(
            queue,
            prev_idx,
            shuffle,
            shuffle_order,
            repeat,
            art_expanded,
            queue_open,
            None,
            None,
            false,
            cx,
        );
    }

    pub fn poll_music_player_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(mp) = self.music_player.as_mut() else {
            return false;
        };
        let snap = mp.player.snapshot();

        if let Some(err) = snap.error.as_ref() {
            let msg = err.clone();
            self.stop_music_player(cx);
            self.show_toast(msg, true, cx);
            return false;
        }

        if snap.file_loaded && !mp.report_started {
            mp.report_started = true;
            mp.last_report_at = Instant::now();
            mp.last_report_paused = Some(snap.paused);
            mp.last_report_secs = snap.position_secs;
            mp.reporter.set_volume_state(snap.volume, snap.muted);
            mp.reporter.report_start(snap.position_secs, snap.paused);
        } else if snap.file_loaded && !snap.eof_reached {
            let elapsed = mp.last_report_at.elapsed();
            let pause_changed = mp
                .last_report_paused
                .map(|p| p != snap.paused)
                .unwrap_or(false);
            let jumped = (snap.position_secs - mp.last_report_secs).abs() >= 6.0
                && elapsed >= Duration::from_secs(1);
            if pause_changed || jumped || elapsed >= Duration::from_secs(5) {
                let ev = if pause_changed {
                    if snap.paused { "pause" } else { "unpause" }
                } else {
                    "timeupdate"
                };
                mp.last_report_at = Instant::now();
                mp.last_report_paused = Some(snap.paused);
                mp.last_report_secs = snap.position_secs;
                mp.reporter.set_volume_state(snap.volume, snap.muted);
                mp.reporter
                    .report_progress(snap.position_secs, snap.paused, ev);
            }
        }

        self.music_volume = snap.volume;
        self.music_muted = snap.muted;

        if snap.eof_reached {
            self.music_next_track(true, cx);
            return self.music_player.is_some();
        }

        cx.notify();
        true
    }

    fn spawn_mpv_for_item(
        &mut self,
        item: MediaItem,
        source_override: Option<SourceKey>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
        prefs: UserMediaPreferences,
        mut mpv_cfg: MpvEngineSettings,
        live: Option<LiveStreamInfo>,
        syncplay_queue_item: bool,
        cx: &mut Context<Self>,
    ) {
        // The copy to play: on the server holding the picked version, with that server's ids.
        let Some((item, sess)) = self.playback_target(&item, source_override.as_ref()) else {
            self.show_toast(tr("The server this title is on isn't connected"), true, cx);
            return;
        };
        let starts_syncplay_queue =
            !syncplay_queue_item && live.is_none() && self.syncplay_group.is_some();
        if starts_syncplay_queue {
            mpv_cfg.playback_mode = PlaybackEngineMode::Inbuilt;
            if mpv_runner::find_libmpv_library().is_none() {
                self.active_modal = Some(ActiveModal::Settings(SettingsTab::Engine));
                self.show_toast(
                    tr("Inbuilt player engine (libmpv) not installed — install it or switch to System Player in Engine settings"),
                    true,
                    cx,
                );
                return;
            }
            let queued_item = item.clone();
            self.queue_local_item_for_syncplay(
                &queued_item,
                resume,
                move |state, cx| {
                    state.spawn_mpv_for_item(
                        item,
                        source_override,
                        audio_override,
                        subtitle_override,
                        resume,
                        prefs,
                        mpv_cfg,
                        live,
                        true,
                        cx,
                    );
                },
                cx,
            );
            return;
        }
        // A Live TV stream plays from where the server opened it, from "now", and its reports
        // name the stream so the server can close the tuner afterwards.
        let use_live = |req: &mut InbuiltPlaybackRequest| {
            if let Some(live) = &live {
                req.stream_url = live.url.clone();
                req.start_seconds = None;
                req.external_subtitles.clear();
            }
        };
        let make_reporter =
            |state: &Self, item: &MediaItem, source: Option<String>, start: f64| match &live {
                Some(live) => state.reporter_for(
                    Some(&sess),
                    PlaybackReportMeta::for_live_stream(&item.id, live),
                    0.0,
                ),
                None => state.create_playback_reporter(item, source, start),
            };

        if mpv_cfg.playback_mode == PlaybackEngineMode::Inbuilt {
            if mpv_runner::find_libmpv_library().is_none() {
                self.active_modal = Some(ActiveModal::Settings(SettingsTab::Engine));
                self.show_toast(
                    tr("Inbuilt player engine (libmpv) not installed — install it or switch to System Player in Engine settings"),
                    true,
                    cx,
                );
                return;
            }
            self.shutdown_active_music_session(cx);
            if let Some(prev_player) = self.active_inbuilt_player.take()
                && let Some((prev_sess, live_snap)) =
                    prev_player.update(cx, |v, cx| v.close_from_state(cx))
            {
                self.stop_inbuilt_session(&prev_sess, &live_snap, false, cx);
            }
            if self.active_pip_session.is_some() || self.active_pip_window.is_some() {
                self.close_active_pip_window(true, cx);
            }
            let Some((mut req, resolved_source_id, is_local, method_label, _, is_downloaded)) =
                self.build_inbuilt_playback_request(
                    &item,
                    source_override.as_ref(),
                    audio_override,
                    subtitle_override,
                    resume,
                )
            else {
                self.show_toast(
                    tr("Could not build a playback request for this item"),
                    true,
                    cx,
                );
                return;
            };
            use_live(&mut req);
            let stream_url = req.stream_url.clone();
            let title = req.title.clone();
            let reporter = make_reporter(
                self,
                &item,
                resolved_source_id.clone(),
                req.start_seconds.unwrap_or(0) as f64,
            );
            match InbuiltMpvPlayer::start(req) {
                Ok(player) => {
                    let playback_sess = InbuiltPlaybackSession {
                        player: Arc::new(player),
                        item,
                        syncplay_group: self.syncplay_group.clone(),
                        syncplay_playlist_item_id: self.syncplay_playlist_item_id.clone(),
                        source_id: resolved_source_id,
                        stream_url,
                        stream_method_label: method_label,
                        is_downloaded,
                        server_is_local: is_local,
                        title,
                        reporter,
                    };
                    self.activate_inbuilt_session(playback_sess, cx);
                }
                Err(e) => {
                    self.show_toast(
                        trf(
                            "Failed starting inbuilt player: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&e)],
                        ),
                        true,
                        cx,
                    );
                }
            }
            return;
        }

        let mpv_cfg = self.mpv_settings.clone();
        self.shutdown_active_music_session(cx);
        let Some((mut req, resolved_source_id, _, _, _, _)) = self.build_inbuilt_playback_request(
            &item,
            source_override.as_ref(),
            audio_override,
            subtitle_override,
            resume,
        ) else {
            return;
        };
        use_live(&mut req);
        let stream_url = req.stream_url;
        let title = req.title;
        let start_secs = req.start_seconds;
        let aid_arg = req.audio_id;
        let sid_arg = req.subtitle_id;
        let alang_arg = req.audio_lang;
        let external_subtitles = req.external_subtitles;

        let tok = sess.token.clone();
        let item_id = item.id.clone();
        let reporter = make_reporter(
            self,
            &item,
            resolved_source_id,
            start_secs.unwrap_or(0) as f64,
        );
        let played_item = item.clone();
        let server = item.origin_server_id.clone().unwrap_or_default();
        let offline_stream_url = stream_url.clone();

        self.show_toast(
            trf("Launching external player for “{}”", &[&title]),
            false,
            cx,
        );

        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let spawn_res = cx
                .background_executor()
                .spawn({
                    let title = title.clone();
                    async move {
                        mpv_runner::spawn_external_player(
                            &mpv_cfg,
                            &stream_url,
                            &title,
                            start_secs,
                            Some(&tok),
                            aid_arg.as_deref(),
                            sid_arg.as_deref(),
                            alang_arg.as_deref(),
                            Some(&prefs.preferred_subtitle_language),
                            &external_subtitles,
                        )
                    }
                })
                .await;

            match spawn_res {
                Ok(launch) => {
                    if let Err(error) = crate::audio::fade_out_menu_music() {
                        log::warn!("Could not fade menu music for external playback: {error:#}");
                    }
                    eprintln!(
                        "[crustyfin] external player launched: id={} monitor={} ({})",
                        launch.player_id,
                        launch.monitor.is_some(),
                        launch.message
                    );
                    let initial_pos = launch.start_seconds as f64;
                    reporter.report_start(initial_pos, false);

                    if let Some(notice) = launch.notice.clone() {
                        let _ = this.update(cx, |state, cx| {
                            if state.content_generation != generation {
                                return;
                            }
                            state.show_toast(notice, false, cx);
                        });
                    }

                    let Some(child) = launch.child else {
                        return;
                    };

                    let ext_record = Arc::new(Mutex::new(ExternalPlaybackRecord {
                        item_id: item_id.clone(),
                        reporter: reporter.clone(),
                        last_pos_secs: initial_pos,
                        last_paused: false,
                        observed_valid_pos: false,
                        finished: false,
                    }));
                    let rec_for_thread = ext_record.clone();
                    let _ = this.update(cx, |state, cx| {
                        if state.content_generation != generation {
                            return;
                        }
                        state
                            .active_external_sessions
                            .retain(|r| !r.lock().map(|g| g.finished).unwrap_or(true));
                        state.active_external_sessions.push(ext_record);
                        cx.notify();
                    });

                    let (tx, mut rx) = futures::channel::mpsc::unbounded::<ExtMonitorMsg>();
                    let monitor = launch.monitor;
                    let _ = std::thread::Builder::new()
                        .name("crustyfin-ext-monitor".into())
                        .spawn(move || {
                            run_external_player_monitor(
                                child,
                                monitor,
                                initial_pos,
                                reporter,
                                rec_for_thread,
                                tx,
                            );
                        });

                    use futures::StreamExt as _;
                    while let Some(msg) = rx.next().await {
                        match msg {
                            ExtMonitorMsg::Progress(secs) => {
                                let _ = this.update(cx, |state, cx| {
                                    if state.content_generation != generation {
                                        return;
                                    }
                                    state.update_local_playback_position(&server, &item_id, secs);
                                    cx.notify();
                                });
                            }
                            ExtMonitorMsg::Stopped {
                                pos_secs,
                                completed,
                            } => {
                                let _ = this.update(cx, |state, cx| {
                                    if state.content_generation != generation {
                                        return;
                                    }
                                    state
                                        .active_external_sessions
                                        .retain(|r| !r.lock().map(|g| g.finished).unwrap_or(true));
                                    state.update_local_playback_position(
                                        &server,
                                        &item_id,
                                        pos_secs.round() as i64,
                                    );
                                    if state.offline_playback.as_ref().is_some_and(|offline| {
                                        offline.server.url == offline_stream_url
                                    }) {
                                        state.offline_playback = None;
                                    }
                                    if completed {
                                        state.mirror_completed(&played_item, cx);
                                    }
                                    state.reload_active_item_after_edit(cx);
                                    cx.notify();
                                });
                                break;
                            }
                        }
                    }
                }
                Err(err) => {
                    let needs_engine = err.contains("No system media player found")
                        || err.contains("Custom external player path");
                    let _ = this.update(cx, |state, cx| {
                        if state.content_generation != generation {
                            return;
                        }
                        if needs_engine {
                            state.active_modal = Some(ActiveModal::Settings(SettingsTab::Engine));
                        }
                        state.show_toast(err, true, cx);
                    });
                }
            }
        })
        .detach();
    }

    pub fn refresh_metadata_for(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        let (origin, item_id) = self.admin_target(&item);
        let Some(sess) = self.admin_session(origin.as_deref()) else {
            return;
        };
        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let tok = sess.token;
        let title = item.title.clone();
        self.show_toast(trf("Refreshing metadata for “{}”...", &[&title]), false, cx);

        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.refresh_metadata(&url, &item_id, &tok).await
            })
            .await;
            let is_ok = res.is_ok();
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation {
                    return;
                }
                match res {
                    Ok(_) => state.show_toast(
                        trf("Metadata refresh queued for “{}”", &[&title]),
                        false,
                        cx,
                    ),
                    Err(e) => state.show_toast(trf("Refresh failed: {}", &[&e]), true, cx),
                }
            });
            if is_ok {
                crate::tokio_rt::run_tokio(async {
                    tokio::time::sleep(std::time::Duration::from_millis(1400)).await;
                })
                .await;
                let _ = this.update(cx, |state, cx| {
                    if state.content_generation != generation {
                        return;
                    }
                    state.reload_active_item_after_edit(cx);
                });
            }
        })
        .detach();
    }

    pub fn trigger_library_scan(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.admin_session(None) else {
            return;
        };
        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let tok = sess.token;

        let generation = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res =
                crate::tokio_rt::run_tokio(async move { jf.refresh_library(&url, &tok).await })
                    .await;
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != generation {
                    return;
                }
                match res {
                    Ok(_) => state.show_toast(tr("Library scan started on server"), false, cx),
                    Err(e) => state.show_toast(trf("Scan failed: {}", &[&e]), true, cx),
                }
            });
        })
        .detach();
    }
}

/// One server's part of the Music tab.
struct MusicPart {
    albums: Vec<MediaItem>,
    suggestions: Vec<MediaItem>,
    artists: Vec<MusicArtist>,
    album_artists: Vec<MusicArtist>,
    playlists: Vec<MediaItem>,
    songs: Vec<MediaItem>,
    genres: Vec<MusicGenreItem>,
    collections: Vec<MediaItem>,
}

#[derive(Debug)]
pub struct ExternalPlaybackRecord {
    pub item_id: String,
    pub reporter: PlaybackSessionReporter,
    pub last_pos_secs: f64,
    pub last_paused: bool,
    pub observed_valid_pos: bool,
    pub finished: bool,
}

enum ExtMonitorMsg {
    Progress(i64),
    Stopped { pos_secs: f64, completed: bool },
}

fn apply_remote_general_to_player(player: &Arc<InbuiltMpvPlayer>, command: RemoteGeneralCommand) {
    match command {
        RemoteGeneralCommand::SetVolume(volume) => player.set_volume(volume),
        RemoteGeneralCommand::Mute(muted) => player.set_muted(muted),
        RemoteGeneralCommand::ToggleMute => player.toggle_mute(),
        RemoteGeneralCommand::SetSubtitleStreamIndex(_) => {}
    }
}

#[derive(Debug, Clone)]
struct ExternalMonitorState {
    observed_valid_pos: bool,
    last_pos: f64,
    last_dur: f64,
    last_paused: bool,
    saw_eof: bool,
}

impl ExternalMonitorState {
    fn new(initial_pos: f64) -> Self {
        Self {
            observed_valid_pos: false,
            last_pos: initial_pos,
            last_dur: 0.0,
            last_paused: false,
            saw_eof: false,
        }
    }

    fn apply_sample(&mut self, sample: mpv_runner::ExternalMpvIpcState) {
        if sample.stopped {
            // Players like VLC/MPC-HC/PotPlayer remain open on Stop/EOF and reset position to 0.
            // Preserve the last observed playback position and detect EOF near duration.
            if self.observed_valid_pos {
                self.last_paused = true;
                if self.last_dur > 10.0
                    && self.last_pos >= (self.last_dur - 15.0).max(self.last_dur * 0.95)
                {
                    self.saw_eof = true;
                }
            }
            return;
        }
        if let Some(dur) = sample.duration_secs {
            self.last_dur = dur;
        }
        if let Some(pos) = sample.position_secs {
            self.last_pos = pos;
            if pos > 0.5 || self.last_dur > 0.0 {
                self.observed_valid_pos = true;
            }
        }
        if let Some(paused) = sample.paused {
            self.last_paused = paused;
        }
        if sample.eof_reached {
            self.saw_eof = true;
        }
    }
}

fn run_external_player_monitor(
    mut child: std::process::Child,
    monitor: Option<mpv_runner::ExternalPlayerMonitor>,
    initial_pos: f64,
    reporter: PlaybackSessionReporter,
    ext_record: Arc<Mutex<ExternalPlaybackRecord>>,
    tx: futures::channel::mpsc::UnboundedSender<ExtMonitorMsg>,
) {
    let started_at = std::time::Instant::now();
    let child_pid = child.id();
    let mut st = ExternalMonitorState::new(initial_pos);
    let mut last_sent_at = std::time::Instant::now();
    let mut last_sent_paused: Option<bool> = None;
    let mut last_sent_pos = initial_pos;
    let mut last_ui_secs = initial_pos.round() as i64;

    loop {
        std::thread::sleep(Duration::from_millis(450));
        let exited = match child.try_wait() {
            Ok(Some(_)) | Err(_) => true,
            Ok(None) => false,
        };
        if let Some(ref mon) = monitor
            && let Ok(sample) = mpv_runner::poll_external_player_state(
                mon,
                child_pid,
                started_at.elapsed().as_secs(),
            )
        {
            st.apply_sample(sample);
            if let Ok(mut g) = ext_record.lock() {
                g.last_pos_secs = st.last_pos;
                g.last_paused = st.last_paused;
                g.observed_valid_pos = st.observed_valid_pos;
            }
            if st.observed_valid_pos && !exited {
                let elapsed = last_sent_at.elapsed();
                let pause_changed = last_sent_paused
                    .map(|p| p != st.last_paused)
                    .unwrap_or(false);
                let seek_jumped =
                    (st.last_pos - last_sent_pos).abs() >= 8.0 && elapsed >= Duration::from_secs(1);
                if pause_changed || seek_jumped || elapsed >= Duration::from_secs(5) {
                    let ev = if pause_changed {
                        if st.last_paused { "pause" } else { "unpause" }
                    } else {
                        "timeupdate"
                    };
                    last_sent_at = std::time::Instant::now();
                    last_sent_paused = Some(st.last_paused);
                    last_sent_pos = st.last_pos;
                    reporter.report_progress(st.last_pos, st.last_paused, ev);
                }
                let pos_round = st.last_pos.round() as i64;
                if (pos_round - last_ui_secs).abs() >= 2 {
                    last_ui_secs = pos_round;
                    let _ = tx.unbounded_send(ExtMonitorMsg::Progress(pos_round));
                }
            }
        }
        if exited {
            break;
        }
    }

    #[cfg(not(target_os = "windows"))]
    if let Some(mpv_runner::ExternalPlayerMonitor::MpvIpc { ref ipc_path, .. }) = monitor {
        let _ = std::fs::remove_file(ipc_path);
    }

    let final_pos = effective_playback_stop_secs(
        st.last_pos,
        st.last_dur,
        st.observed_valid_pos,
        st.saw_eof,
        initial_pos,
    );
    let completed = st.saw_eof || (st.last_dur > 60.0 && final_pos >= st.last_dur * 0.90);
    reporter.stop_blocking(final_pos, Duration::from_secs(4));

    if let Ok(mut g) = ext_record.lock() {
        g.last_pos_secs = final_pos;
        g.finished = true;
    }
    let _ = tx.unbounded_send(ExtMonitorMsg::Stopped {
        pos_secs: final_pos,
        completed,
    });
}

fn nav_push_entry(
    back: &mut Vec<NavHistoryEntry>,
    forward: &mut Vec<NavHistoryEntry>,
    snap: NavHistoryEntry,
) {
    if back
        .last()
        .is_some_and(|last| CrustyFinState::same_nav_location(last, &snap))
    {
        forward.clear();
        return;
    }
    back.push(snap);
    if back.len() > 64 {
        let excess = back.len() - 64;
        back.drain(0..excess);
    }
    forward.clear();
}

fn nav_pop_back(
    back: &mut Vec<NavHistoryEntry>,
    forward: &mut Vec<NavHistoryEntry>,
    cur: NavHistoryEntry,
) -> Option<NavHistoryEntry> {
    let prev = back.pop()?;
    if forward
        .last()
        .is_none_or(|top| !CrustyFinState::same_nav_location(top, &cur))
    {
        forward.push(cur);
    }
    Some(prev)
}

fn nav_pop_forward(
    back: &mut Vec<NavHistoryEntry>,
    forward: &mut Vec<NavHistoryEntry>,
    cur: NavHistoryEntry,
) -> Option<NavHistoryEntry> {
    let next = forward.pop()?;
    if back
        .last()
        .is_none_or(|top| !CrustyFinState::same_nav_location(top, &cur))
    {
        back.push(cur);
    }
    Some(next)
}

pub fn build_hero_spotlight(
    recent: &[MediaItem],
    movies: &[MediaItem],
    shows: &[MediaItem],
    seed: u64,
) -> Vec<MediaItem> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut pool = Vec::new();
    for item in recent.iter().chain(movies.iter()).chain(shows.iter()) {
        if item.is_played.unwrap_or(false) {
            continue;
        }
        if item.backdrop_url.is_empty() {
            continue;
        }
        let origins: Vec<(String, String)> = crate::backend::federation::item_origins(item)
            .into_iter()
            .map(|o| (o.server_id, o.item_id))
            .collect();
        if origins.iter().any(|k| seen.contains(k)) {
            continue;
        }
        seen.extend(origins);
        pool.push(item.clone());
    }

    // Prefer items whose backdrop differs from poster (genuine wide art)
    pool.sort_by_key(|m| if m.backdrop_url != m.poster_url { 0 } else { 1 });

    // Deterministic XorShift64 shuffle within tiers so each launch looks fresh but doesn't thrash
    let split_idx = pool.partition_point(|m| m.backdrop_url != m.poster_url);
    shuffle_slice_deterministic(&mut pool[..split_idx], seed);
    shuffle_slice_deterministic(&mut pool[split_idx..], seed ^ 0x9E3779B97F4A7C15);

    pool.into_iter().take(10).collect()
}

fn shuffle_slice_deterministic<T>(slice: &mut [T], seed: u64) {
    let n = slice.len();
    if n <= 1 {
        return;
    }
    let mut state = seed | 1;
    for i in (1..n).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        slice.swap(i, j);
    }
}

// Rendering the grid only needs references. Cloning a whole library on every
// trackpad tick also copies each title's source, stream and cast metadata.
/// A cheap fingerprint of everything the catalog filters and sorts read, so their results can be
/// reused across frames: the library pages render on every scroll frame, and sorting a large
/// library (lowercasing every title) each time showed up in profiles.
fn catalog_fingerprint(items: &[MediaItem]) -> u64 {
    let mut h = (items.as_ptr() as u64) ^ ((items.len() as u64) << 40);
    let mut mix = |x: u64| h = (h.rotate_left(5) ^ x).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for m in items {
        mix(m.title.as_ptr() as u64 ^ ((m.title.len() as u64) << 48));
        mix(m.genres.as_ptr() as u64 ^ ((m.genres.len() as u64) << 48));
        mix(m.series_title.as_ref().map_or(0, |t| t.as_ptr() as u64));
        mix(m.year as u64 ^ ((m.duration_minutes as u64) << 20));
        mix(m.community_rating.map_or(u64::MAX, |r| r.to_bits() as u64)
            ^ ((m.is_played == Some(true)) as u64) << 33
            ^ ((m.is_favorite == Some(true)) as u64) << 34);
    }
    h
}

type CatalogKey = (
    u64,
    CatalogFilterMode,
    CatalogSortBy,
    Option<String>,
    String,
);

thread_local! {
    /// The last few catalog orders and genre lists, by input.
    static CATALOG_ORDERS: MemoSlots<CatalogKey, [usize]> = const { std::cell::RefCell::new(Vec::new()) };
    static CATALOG_GENRES: MemoSlots<u64, [String]> = const { std::cell::RefCell::new(Vec::new()) };
}

const CATALOG_MEMO_SLOTS: usize = 6;

/// Drops the memoized catalog orders and genre lists. Their fingerprint keys on where titles and
/// genres sit in memory, which a newly loaded list may reuse, so call this wherever a catalog list
/// is replaced. (Played and favourite changes in place are fingerprinted by value.)
fn forget_catalog_memos() {
    CATALOG_ORDERS.with_borrow_mut(Vec::clear);
    CATALOG_GENRES.with_borrow_mut(Vec::clear);
}

type MemoSlots<K, V> = std::cell::RefCell<Vec<(K, std::rc::Rc<V>)>>;

fn memoized<K: PartialEq, V: ?Sized>(
    slots: &'static std::thread::LocalKey<MemoSlots<K, V>>,
    key: K,
    compute: impl FnOnce() -> std::rc::Rc<V>,
) -> std::rc::Rc<V> {
    if let Some(hit) =
        slots.with_borrow(|v| v.iter().find(|(k, _)| *k == key).map(|(_, r)| r.clone()))
    {
        return hit;
    }
    let value = compute();
    slots.with_borrow_mut(|v| {
        if v.len() >= CATALOG_MEMO_SLOTS {
            v.remove(0);
        }
        v.push((key, value.clone()));
    });
    value
}

pub fn filter_and_sort_catalog<'a>(
    items: &'a [MediaItem],
    filter: CatalogFilterMode,
    sort: CatalogSortBy,
    genre: Option<&str>,
    query: &str,
) -> Vec<&'a MediaItem> {
    let key = (
        catalog_fingerprint(items),
        filter,
        sort,
        genre.map(str::to_owned),
        query.to_owned(),
    );
    let order = memoized(&CATALOG_ORDERS, key, || {
        let base = items.as_ptr();
        filter_and_sort_catalog_uncached(items, filter, sort, genre, query)
            .into_iter()
            .map(|m| {
                (m as *const MediaItem as usize - base as usize) / std::mem::size_of::<MediaItem>()
            })
            .collect()
    });
    order.iter().filter_map(|&i| items.get(i)).collect()
}

fn filter_and_sort_catalog_uncached<'a>(
    items: &'a [MediaItem],
    filter: CatalogFilterMode,
    sort: CatalogSortBy,
    genre: Option<&str>,
    query: &str,
) -> Vec<&'a MediaItem> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<_> = items
        .iter()
        .filter(|m| match filter {
            CatalogFilterMode::All => true,
            CatalogFilterMode::Unwatched => !m.is_played.unwrap_or(false),
            CatalogFilterMode::Favorites => m.is_favorite.unwrap_or(false),
        })
        .filter(|m| {
            if let Some(g) = genre {
                m.genres.iter().any(|mg| mg.eq_ignore_ascii_case(g))
            } else {
                true
            }
        })
        .filter(|m| {
            if q.is_empty() {
                true
            } else {
                m.title.to_lowercase().contains(&q)
                    || m.genres.iter().any(|g| g.to_lowercase().contains(&q))
                    || m.series_title
                        .as_deref()
                        .map(|s| s.to_lowercase().contains(&q))
                        .unwrap_or(false)
            }
        })
        .collect();

    match sort {
        CatalogSortBy::TitleAsc => {
            out.sort_by_cached_key(|a| a.title.to_lowercase());
        }
        CatalogSortBy::TitleDesc => {
            out.sort_by_cached_key(|a| std::cmp::Reverse(a.title.to_lowercase()));
        }
        CatalogSortBy::RatingDesc => {
            out.sort_by(|a, b| {
                b.community_rating
                    .unwrap_or(0.0)
                    .partial_cmp(&a.community_rating.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        CatalogSortBy::YearDesc => {
            out.sort_by_key(|a| std::cmp::Reverse(a.year));
        }
        CatalogSortBy::YearAsc => {
            out.sort_by_key(|a| a.year);
        }
        CatalogSortBy::DurationDesc => {
            out.sort_by_key(|a| std::cmp::Reverse(a.duration_minutes));
        }
    }

    out
}

pub fn collect_sorted_genres(items: &[MediaItem]) -> Vec<String> {
    memoized(&CATALOG_GENRES, catalog_fingerprint(items), || {
        collect_sorted_genres_uncached(items).into()
    })
    .to_vec()
}

fn collect_sorted_genres_uncached(items: &[MediaItem]) -> Vec<String> {
    let has_capitalized = items.iter().any(|m| {
        m.genres
            .iter()
            .any(|g| g.trim().chars().any(|c| c.is_uppercase()))
    });
    let mut by_lower: HashMap<String, String> = HashMap::new();
    for m in items {
        for raw in &m.genres {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let has_upper = trimmed.chars().any(|c| c.is_uppercase());
            // Some metadata plugins (e.g. AniDB) inject all-lowercase plot/setting micro-tags
            // like "detective", "dystopia", "gunfights", or lowercase duplicates into Genres.
            // When proper capitalized genres are present, omit raw all-lowercase tag entries.
            if has_capitalized && !has_upper {
                continue;
            }
            let key = trimmed.to_lowercase();
            by_lower
                .entry(key)
                .and_modify(|existing| {
                    if !existing.chars().any(|c| c.is_uppercase()) && has_upper {
                        *existing = trimmed.to_string();
                    }
                })
                .or_insert_with(|| trimmed.to_string());
        }
    }
    let mut list: Vec<String> = by_lower.into_values().collect();
    list.sort_by_key(|a| a.to_lowercase());
    list
}

/// Moves a home section from `from` index to `to` index, shifting intermediate items.
pub fn reorder_home_sections<T>(sections: &mut Vec<T>, from: usize, to: usize) -> bool {
    let len = sections.len();
    if from >= len || to >= len || from == to {
        return false;
    }
    let item = sections.remove(from);
    sections.insert(to, item);
    true
}

pub fn build_shuffle_order(len: usize, anchor_idx: usize) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    let anchor = anchor_idx.min(len - 1);
    let mut rest: Vec<usize> = (0..len).filter(|&i| i != anchor).collect();
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 ^ (d.as_secs().wrapping_mul(0x9E37_79B9_7F4A_7C15)))
        .unwrap_or(0xA5A5_5A5A_1234_5678);
    if seed == 0 {
        seed = 0x517C_C1B7_2722_0A95;
    }
    for i in (1..rest.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let j = (seed as usize) % (i + 1);
        rest.swap(i, j);
    }
    let mut out = Vec::with_capacity(len);
    out.push(anchor);
    out.extend(rest);
    out
}

pub fn compute_next_music_index(
    queue_len: usize,
    cur_idx: usize,
    shuffle: bool,
    shuffle_order: &[usize],
    repeat: MusicRepeatMode,
    auto_advanced: bool,
) -> Option<usize> {
    if queue_len == 0 {
        return None;
    }
    let cur = cur_idx.min(queue_len - 1);
    if auto_advanced && repeat == MusicRepeatMode::One {
        return Some(cur);
    }
    if shuffle && shuffle_order.len() == queue_len {
        let pos = shuffle_order.iter().position(|&x| x == cur).unwrap_or(0);
        if pos + 1 < shuffle_order.len() {
            return Some(shuffle_order[pos + 1]);
        }
        if repeat != MusicRepeatMode::Off {
            return Some(shuffle_order[0]);
        }
        return None;
    }
    if cur + 1 < queue_len {
        Some(cur + 1)
    } else if repeat != MusicRepeatMode::Off {
        Some(0)
    } else {
        None
    }
}

pub fn compute_prev_music_index(
    queue_len: usize,
    cur_idx: usize,
    shuffle: bool,
    shuffle_order: &[usize],
    repeat: MusicRepeatMode,
) -> Option<usize> {
    if queue_len == 0 {
        return None;
    }
    let cur = cur_idx.min(queue_len - 1);
    if shuffle && shuffle_order.len() == queue_len {
        let pos = shuffle_order.iter().position(|&x| x == cur).unwrap_or(0);
        if pos > 0 {
            return Some(shuffle_order[pos - 1]);
        }
        if repeat != MusicRepeatMode::Off {
            return Some(shuffle_order[shuffle_order.len() - 1]);
        }
        return None;
    }
    if cur > 0 {
        Some(cur - 1)
    } else if repeat != MusicRepeatMode::Off {
        Some(queue_len - 1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::models::HomeSectionConfig;

    #[test]
    fn syncplay_clock_measurement_accounts_for_server_offset_and_network_delay() {
        assert_eq!(
            syncplay_clock_measurement(
                1_000,
                1_105,
                "1970-01-01T00:00:01.450Z",
                "1970-01-01T00:00:01.455Z",
            ),
            Some((100, 400))
        );
        assert_eq!(
            syncplay_clock_measurement(1_000, 1_100, "invalid", "invalid"),
            None
        );
    }

    #[test]
    fn syncplay_commands_use_server_time_and_advance_late_playback_positions() {
        assert_eq!(syncplay_command_delay_ms(Some(10_700), 10_000, 500), 200);
        assert_eq!(syncplay_command_delay_ms(Some(10_200), 10_000, 500), 0);
        assert_eq!(
            syncplay_command_position_secs("Unpause", Some(200_000_000), Some(10_200), 10_500),
            Some(20.3)
        );
        assert_eq!(
            syncplay_command_position_secs("Pause", Some(200_000_000), Some(10_200), 10_500),
            Some(20.0)
        );
    }

    #[test]
    fn syncplay_queue_changes_only_restart_playback_for_item_transitions() {
        assert!(syncplay_queue_update_requires_playback(
            Some("NextItem"),
            true,
            true
        ));
        assert!(!syncplay_queue_update_requires_playback(
            Some("Queue"),
            false,
            false
        ));
        assert!(syncplay_queue_update_requires_playback(
            Some("Queue"),
            true,
            false
        ));
        assert!(!syncplay_queue_update_requires_playback(
            Some("MoveItem"),
            false,
            false
        ));
        assert!(!syncplay_queue_update_requires_playback(
            Some("RemoveItems"),
            false,
            false
        ));
        assert!(syncplay_queue_update_requires_playback(
            Some("RemoveItems"),
            true,
            false
        ));
        assert!(syncplay_queue_update_requires_playback(None, false, true));
    }

    #[test]
    fn syncplay_queue_updates_allow_same_timestamp_item_transitions() {
        let same = "2026-12-24T12:00:00.000Z";
        assert!(syncplay_queue_update_is_stale(
            Some(same),
            Some(same),
            false
        ));
        assert!(!syncplay_queue_update_is_stale(
            Some(same),
            Some(same),
            true
        ));
        assert!(syncplay_queue_update_is_stale(
            Some("2026-12-24T11:59:59.999Z"),
            Some(same),
            true
        ));
        assert!(!syncplay_queue_update_is_stale(
            Some("2026-12-24T12:00:00.001Z"),
            Some(same),
            false
        ));
    }

    fn sample_item(
        id: &str,
        title: &str,
        year: i32,
        played: bool,
        fav: bool,
        rating: Option<f32>,
    ) -> MediaItem {
        MediaItem {
            origin_user_id: None,
            id: id.into(),
            title: title.into(),
            series_title: None,
            series_id: None,
            season_id: None,
            season_number: None,
            episode_number: None,
            album_artist: None,
            year,
            rating: "NR".into(),
            resolution: "1080p".into(),
            audio_codec: "AAC".into(),
            duration_minutes: 90 + year as i64 - 2000,
            playback_position_seconds: None,
            total_duration_seconds: Some(5400),
            overview: String::new(),
            tagline: None,
            original_title: None,
            genres: vec!["Action".into()],
            backdrop_url: format!("http://example/{}_bd", id),
            poster_url: format!("http://example/{}_p", id),
            thumb_url: None,
            logo_url: None,
            parent_thumb_item_id: None,
            parent_thumb_image_tag: None,
            is_played: Some(played),
            is_favorite: Some(fav),
            direct_play_supported: true,
            media_type: Some("Movie".into()),
            stream_url: None,
            media_sources: None,
            media_streams: None,
            people: None,
            community_rating: rating,
            official_rating: None,
            production_locations: None,
            date_created: None,
            premiere_date: None,
            album: None,
            album_id: None,
            artists: None,
            child_count: None,
            origin_server_id: None,
            origin_server_name: None,
            provider_ids: None,
            merged_origins: Vec::new(),
            last_played_date: None,
        }
    }

    #[test]
    fn catalog_filter_and_sort_works() {
        let items = vec![
            sample_item("1", "Zebra", 2020, true, false, Some(7.0)),
            sample_item("2", "Alpha", 2024, false, true, Some(9.2)),
            sample_item("3", "Middle", 2022, false, false, Some(8.1)),
        ];
        let unwatched = filter_and_sort_catalog(
            &items,
            CatalogFilterMode::Unwatched,
            CatalogSortBy::RatingDesc,
            None,
            "",
        );
        assert_eq!(unwatched.len(), 2);
        assert_eq!(unwatched[0].id, "2");
        assert_eq!(unwatched[1].id, "3");

        let favs = filter_and_sort_catalog(
            &items,
            CatalogFilterMode::Favorites,
            CatalogSortBy::TitleAsc,
            Some("Action"),
            "alp",
        );
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].id, "2");
    }

    #[test]
    fn hero_spotlight_excludes_watched_and_caps_at_ten() {
        let mut list = Vec::new();
        for i in 0..15 {
            list.push(sample_item(
                &i.to_string(),
                &format!("M{}", i),
                2024,
                i % 5 == 0,
                false,
                None,
            ));
        }
        let hero = build_hero_spotlight(&list, &[], &[], 42);
        assert_eq!(hero.len(), 10);
        assert!(hero.iter().all(|m| !m.is_played.unwrap_or(false)));
    }

    #[test]
    fn reorder_home_sections_moves_target_cleanly() {
        let mut sections = vec![
            HomeSectionConfig {
                kind: HomeSectionKind::HeroSpotlight,
                enabled: true,
            },
            HomeSectionConfig {
                kind: HomeSectionKind::ContinueWatching,
                enabled: true,
            },
            HomeSectionConfig {
                kind: HomeSectionKind::RecentlyAddedMovies,
                enabled: true,
            },
            HomeSectionConfig {
                kind: HomeSectionKind::RecentlyAddedShows,
                enabled: true,
            },
        ];
        assert!(!reorder_home_sections(&mut sections, 1, 1));
        assert!(!reorder_home_sections(&mut sections, 0, 10));

        assert!(reorder_home_sections(&mut sections, 3, 1));
        assert_eq!(
            sections.iter().map(|s| s.kind).collect::<Vec<_>>(),
            vec![
                HomeSectionKind::HeroSpotlight,
                HomeSectionKind::RecentlyAddedShows,
                HomeSectionKind::ContinueWatching,
                HomeSectionKind::RecentlyAddedMovies,
            ]
        );
    }

    fn test_media_item(id: &str, genres: &[&str]) -> MediaItem {
        MediaItem {
            origin_user_id: None,
            id: id.to_string(),
            title: format!("Title {id}"),
            series_title: None,
            series_id: None,
            season_id: None,
            season_number: None,
            episode_number: None,
            album_artist: None,
            year: 2024,
            rating: "PG-13".to_string(),
            resolution: "1080p".to_string(),
            audio_codec: "AAC".to_string(),
            duration_minutes: 45,
            playback_position_seconds: None,
            total_duration_seconds: None,
            overview: String::new(),
            tagline: None,
            original_title: None,
            genres: genres.iter().map(|g| (*g).to_string()).collect(),
            backdrop_url: String::new(),
            poster_url: String::new(),
            thumb_url: None,
            logo_url: None,
            parent_thumb_item_id: None,
            parent_thumb_image_tag: None,
            is_played: None,
            is_favorite: None,
            direct_play_supported: true,
            media_type: None,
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
            origin_server_id: None,
            origin_server_name: None,
            provider_ids: None,
            merged_origins: Vec::new(),
            last_played_date: None,
        }
    }

    #[test]
    fn collect_sorted_genres_filters_lowercase_tag_noise_and_dedups_case_insensitively() {
        let items = vec![
            test_media_item(
                "1",
                &[
                    "Action",
                    "action",
                    "detective",
                    "dystopia",
                    "gunfights",
                    "other planet",
                    "Sci-Fi",
                    "sci-fi",
                    "  ",
                ],
            ),
            test_media_item("2", &["crime", "Drama", "drama"]),
        ];
        assert_eq!(
            collect_sorted_genres(&items),
            vec!["Action", "Drama", "Sci-Fi"]
        );

        let all_lower = vec![test_media_item("3", &["action", "drama", "action"])];
        assert_eq!(collect_sorted_genres(&all_lower), vec!["action", "drama"]);
    }

    #[test]
    fn classify_library_handles_custom_and_missing_collections() {
        let view = |name: &str, collection_type: Option<&str>| LibraryView {
            id: name.to_lowercase(),
            name: name.to_string(),
            collection_type: collection_type.map(|s| s.to_string()),
            origin_server_id: None,
            origin_server_name: None,
            federated_sources: Vec::new(),
        };

        assert_eq!(
            classify_library(&view("Movies", Some("movies"))),
            ViewCategory::Movies
        );
        assert_eq!(
            classify_library(&view("4K Movies", Some("movies"))),
            ViewCategory::Movies
        );
        assert_eq!(
            classify_library(&view("Anime", Some("tvshows"))),
            ViewCategory::TvShows
        );
        assert_eq!(
            classify_library(&view("YouTube", None)),
            ViewCategory::YouTube
        );
        assert_eq!(
            classify_library(&view("Music Videos", Some("musicvideos"))),
            ViewCategory::Other
        );
        assert_eq!(
            classify_library(&view("Home Videos", Some("homevideos"))),
            ViewCategory::Other
        );
        assert_eq!(
            classify_library(&view("Collections", Some("boxsets"))),
            ViewCategory::Other
        );
        assert_eq!(
            classify_library(&view("Live TV", Some("livetv"))),
            ViewCategory::LiveTv
        );
        assert_eq!(
            classify_library(&view("Documentaries", None)),
            ViewCategory::Other
        );
    }

    #[test]
    fn music_subviews_place_suggestions_last() {
        let all = MusicSubView::all();
        assert_eq!(all.last().copied(), Some(MusicSubView::Suggestions));
    }

    #[test]
    fn music_queue_shuffle_and_repeat_transitions_work() {
        let order = build_shuffle_order(5, 2);
        assert_eq!(order.len(), 5);
        assert_eq!(order[0], 2);
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4]);

        // Sequential transitions
        assert_eq!(
            compute_next_music_index(4, 1, false, &[], MusicRepeatMode::Off, false),
            Some(2)
        );
        assert_eq!(
            compute_next_music_index(4, 3, false, &[], MusicRepeatMode::Off, true),
            None
        );
        assert_eq!(
            compute_next_music_index(4, 3, false, &[], MusicRepeatMode::All, true),
            Some(0)
        );
        assert_eq!(
            compute_next_music_index(4, 2, false, &[], MusicRepeatMode::One, true),
            Some(2)
        );
        assert_eq!(
            compute_prev_music_index(4, 0, false, &[], MusicRepeatMode::Off),
            None
        );
        assert_eq!(
            compute_prev_music_index(4, 0, false, &[], MusicRepeatMode::All),
            Some(3)
        );

        // Shuffle order transitions
        let shuf = vec![2, 0, 3, 1];
        assert_eq!(
            compute_next_music_index(4, 2, true, &shuf, MusicRepeatMode::Off, false),
            Some(0)
        );
        assert_eq!(
            compute_prev_music_index(4, 0, true, &shuf, MusicRepeatMode::Off),
            Some(2)
        );
    }

    #[test]
    fn external_monitor_stopped_state_preserves_progress_and_detects_eof() {
        // Initial Stopped before load preserves resume bookmark (initial_pos = 1800)
        let mut st = ExternalMonitorState::new(1800.0);
        st.apply_sample(mpv_runner::ExternalMpvIpcState {
            stopped: true,
            ..Default::default()
        });
        assert!(!st.observed_valid_pos);
        assert_eq!(
            effective_playback_stop_secs(
                st.last_pos,
                st.last_dur,
                st.observed_valid_pos,
                st.saw_eof,
                1800.0
            ),
            1800.0
        );

        // Mid-playback Stopped (manual stop) does NOT zero out last_pos
        let mut mid = ExternalMonitorState::new(0.0);
        mid.apply_sample(mpv_runner::ExternalMpvIpcState {
            position_secs: Some(2400.0),
            duration_secs: Some(5400.0),
            paused: Some(false),
            eof_reached: false,
            stopped: false,
        });
        mid.apply_sample(mpv_runner::ExternalMpvIpcState {
            stopped: true,
            ..Default::default()
        });
        assert!(mid.observed_valid_pos);
        assert_eq!(mid.last_pos, 2400.0);
        assert!(!mid.saw_eof);

        // Near-end Stopped triggers EOF completion cleanly
        let mut eof = ExternalMonitorState::new(0.0);
        eof.apply_sample(mpv_runner::ExternalMpvIpcState {
            position_secs: Some(5392.0),
            duration_secs: Some(5400.0),
            paused: Some(false),
            eof_reached: false,
            stopped: false,
        });
        eof.apply_sample(mpv_runner::ExternalMpvIpcState {
            stopped: true,
            ..Default::default()
        });
        assert!(eof.saw_eof);
        assert_eq!(
            effective_playback_stop_secs(
                eof.last_pos,
                eof.last_dur,
                eof.observed_valid_pos,
                eof.saw_eof,
                0.0
            ),
            5400.0
        );
    }

    #[test]
    fn navigation_history_handles_view_details_series_back_and_forward() {
        let ep = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "ep-1",
                "SeriesId": "ser-1",
                "SeasonId": "sea-1",
                "Type": "Episode",
                "Name": "Pilot",
                "SeriesName": "Show"
            }),
            "http://localhost",
        );
        let ser = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "ser-1",
                "Type": "Series",
                "Name": "Show"
            }),
            "http://localhost",
        );
        let entry = |view: &str, details: Option<&MediaItem>| NavHistoryEntry {
            active_view_id: view.to_string(),
            details_item: details.cloned(),
            selected_season_id: None,
            music_sub_view: MusicSubView::Albums,
            music_drill: None,
        };

        let mut back = Vec::new();
        let mut forward = Vec::new();
        let mut current = entry("home", None);

        // Home -> Movies -> Episode -> Series
        nav_push_entry(&mut back, &mut forward, current.clone());
        current = entry("movies-lib", None);
        nav_push_entry(&mut back, &mut forward, current.clone());
        current = entry("movies-lib", Some(&ep));
        nav_push_entry(&mut back, &mut forward, current.clone());
        current = entry("movies-lib", Some(&ser));
        assert_eq!(back.len(), 3);

        // Back 3 times to Home
        current = nav_pop_back(&mut back, &mut forward, current).unwrap();
        assert_eq!(
            current.details_item.as_ref().map(|m| m.id.as_str()),
            Some("ep-1")
        );
        current = nav_pop_back(&mut back, &mut forward, current).unwrap();
        assert!(current.details_item.is_none());
        assert_eq!(current.active_view_id, "movies-lib");
        current = nav_pop_back(&mut back, &mut forward, current).unwrap();
        assert_eq!(current.active_view_id, "home");
        assert!(nav_pop_back(&mut back, &mut forward, current.clone()).is_none());

        // Forward 3 times to Series
        current = nav_pop_forward(&mut back, &mut forward, current).unwrap();
        assert_eq!(current.active_view_id, "movies-lib");
        current = nav_pop_forward(&mut back, &mut forward, current).unwrap();
        assert_eq!(
            current.details_item.as_ref().map(|m| m.id.as_str()),
            Some("ep-1")
        );
        current = nav_pop_forward(&mut back, &mut forward, current).unwrap();
        assert_eq!(
            current.details_item.as_ref().map(|m| m.id.as_str()),
            Some("ser-1")
        );
        assert!(nav_pop_forward(&mut back, &mut forward, current.clone()).is_none());

        // Stepping back once then pushing a new navigation clears forward stack
        current = nav_pop_back(&mut back, &mut forward, current).unwrap();
        assert_eq!(forward.len(), 1);
        nav_push_entry(&mut back, &mut forward, current);
        assert!(forward.is_empty());
    }
}
