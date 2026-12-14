#![allow(dead_code)]

use gpui::{AppContext, Context, Entity, Pixels, Point, Subscription, WeakEntity};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::backend::{
    audio_ranker,
    cache::{CacheManager, default_cache_dir},
    inbuilt_player::{ExternalSubtitle, InbuiltMpvPlayer, InbuiltPlaybackRequest, PlayerSnapshot},
    jellyfin::{
        JellyfinService, PlaybackReportMeta, PlaybackSessionReporter, effective_playback_stop_secs,
    },
    models::{
        ColorSchemeMode, CustomThemeSpec, FontScaleMode, HomeSectionKind, InterfaceFontMode,
        JellyfinPublicUser, JellyfinServer, JellyfinSession, LibraryView, LiveStreamInfo,
        LiveTvChannel, MediaItem, MpvEngineSettings, MusicArtist, MusicGenreItem,
        PlaybackEngineMode, SeasonItem, SubtitleStyleSettings, ThemePreferences, UiScaleMode,
        UserHomePreferences, UserMediaPreferences,
    },
    mpv_runner,
    normalizer::{
        is_probable_local_url, normalize_jellyfin_item, normalize_server_url,
        server_host_label, server_urls_equal, set_client_device_id,
    },
};
use crate::ui::components::inbuilt_player_view::{InbuiltPlaybackSession, InbuiltPlayerView};
use crate::ui::widgets::text_input::TextInputMenuRequest;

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
            Self::TitleAsc => "Title (A–Z)",
            Self::TitleDesc => "Title (Z–A)",
            Self::RatingDesc => "Highest Rated",
            Self::YearDesc => "Release Year (New)",
            Self::YearAsc => "Release Year (Old)",
            Self::DurationDesc => "Longest Duration",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::TitleAsc => Self::TitleDesc,
            Self::TitleDesc => Self::RatingDesc,
            Self::RatingDesc => Self::YearDesc,
            Self::YearDesc => Self::YearAsc,
            Self::YearAsc => Self::DurationDesc,
            Self::DurationDesc => Self::TitleAsc,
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
            Self::Albums => "Albums",
            Self::Suggestions => "Suggestions",
            Self::AlbumArtists => "Album artists",
            Self::Artists => "Artists",
            Self::Playlists => "Playlists",
            Self::Songs => "Songs",
            Self::Genres => "Genres",
            Self::Collections => "Collections",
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
    ProfileSwitcher {
        initial_tab_servers: bool,
        initial_server_url: Option<String>,
    },
    Settings(SettingsTab),
    QuickSearch,
    ServerDashboard,
    EditImages {
        item_id: String,
        item_name: String,
        item_type: Option<String>,
    },
    EditMetadata {
        item_id: String,
        item_name: String,
        item_type: Option<String>,
        initial_identify: bool,
    },
    MediaInfo(String), // item_id
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Servers,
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
}

pub fn classify_library(view: &LibraryView) -> ViewCategory {
    let ct = view
        .collection_type
        .as_deref()
        .unwrap_or("")
        .to_lowercase();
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

pub struct CrustyFinState {
    pub cache: Arc<CacheManager>,
    pub jellyfin: Arc<JellyfinService>,

    // Auth / Servers / Profiles
    pub saved_servers: Vec<JellyfinServer>,
    pub saved_profiles: Vec<JellyfinSession>,
    pub active_session: Option<JellyfinSession>,
    pub public_users_cache: Vec<JellyfinPublicUser>,
    pub is_initializing: bool,
    pub session_auth_failed: bool,
    /// From the signed-in user's policy; `None` until known (admin-only actions stay visible).
    pub user_is_admin: Option<bool>,
    pub server_online: bool,
    connectivity_probe_in_flight: bool,
    /// The last `load_content` could not reach the server; reload once it is back.
    content_load_failed: bool,
    /// The open details page could not be fetched; re-fetch once the server is back.
    details_fetch_failed: bool,
    last_connectivity_probe: Option<std::time::Instant>,
    pub server_ping_ms: Option<u64>,
    pub server_version: Option<String>,

    // Settings
    pub media_prefs: UserMediaPreferences,
    pub mpv_settings: MpvEngineSettings,
    pub subtitle_settings: SubtitleStyleSettings,
    pub home_prefs: UserHomePreferences,
    pub theme_prefs: ThemePreferences,
    pub system_is_light: bool,

    // Navigation
    pub library_views: Vec<LibraryView>,
    pub active_view_id: String, // "home" or LibraryView.id
    pub selected_media_for_details: Option<MediaItem>,
    pub details_loading: bool,
    pub details_seasons: Vec<SeasonItem>,
    pub selected_season_id: Option<String>,
    pub details_episodes: Vec<MediaItem>,
    pub details_episodes_loading: bool,
    pub selected_media_source_id: Option<String>,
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
    pub hero_elapsed_ms: u64,
    pub hero_anim_start_ms: u64,
    pub hero_resume_epoch: u64,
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
    pub main_window_handle: Option<gpui::AnyWindowHandle>,
    pub season_scroll_epoch: u64,
    pub toast: Option<ToastMessage>,
    pub next_toast_id: u64,
    pub recent_scroll_offset: f32,
}

impl CrustyFinState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let cache_dir = default_cache_dir();
        let mut cache_open_error: Option<String> = None;
        let cache = Arc::new(match CacheManager::new(&cache_dir) {
            Ok(c) => c,
            Err(err) => {
                // Don't brick startup on a locked/corrupt/unwritable database: run with a
                // temporary in-memory cache and tell the user their settings won't persist.
                log::error!("Failed to open CrustyFin cache database: {err:#}");
                cache_open_error = Some(format!("{err}"));
                CacheManager::new_in_memory(&cache_dir)
                    .expect("in-memory SQLite cache must always be constructible")
            }
        });
        let client_dev_id = cache.get_or_create_device_id();
        set_client_device_id(&client_dev_id);
        let jellyfin = Arc::new(JellyfinService::new());

        let saved_servers = cache.get_saved_servers().unwrap_or_default();
        let saved_profiles = cache.get_saved_profiles().unwrap_or_default();
        let active_session = cache.get_active_session();
        let (media_prefs, home_prefs) = if let Some(sess) = active_session.as_ref() {
            (
                cache.get_user_media_prefs(&sess.server_url, &sess.user_id),
                cache.get_user_home_prefs(&sess.server_url, &sess.user_id),
            )
        } else {
            (cache.get_media_prefs(), UserHomePreferences::default())
        };
        let mpv_settings = cache.get_mpv_settings();
        let subtitle_settings = cache.get_subtitle_settings();
        let theme_prefs = cache.get_theme_preferences();
        crate::ui::theme::apply_theme_preferences(&theme_prefs, false);
        crate::ui::theme::set_active_font_scale(home_prefs.font_scale.factor());

        let launch_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xCAFEBABE);

        let initial_modal = if saved_servers.is_empty() {
            Some(ActiveModal::StartupWizard)
        } else if active_session.is_none() {
            Some(ActiveModal::ProfileSwitcher {
                initial_tab_servers: true,
                initial_server_url: None,
            })
        } else {
            None
        };

        let mut state = Self {
            cache,
            jellyfin,
            saved_servers,
            saved_profiles,
            active_session,
            public_users_cache: Vec::new(),
            is_initializing: true,
            session_auth_failed: false,
            user_is_admin: None,
            server_online: false,
            connectivity_probe_in_flight: false,
            content_load_failed: false,
            details_fetch_failed: false,
            last_connectivity_probe: None,
            server_ping_ms: None,
            server_version: None,
            media_prefs,
            mpv_settings,
            subtitle_settings,
            home_prefs,
            theme_prefs,
            system_is_light: false,
            library_views: Vec::new(),
            active_view_id: "home".to_string(),
            selected_media_for_details: None,
            details_loading: false,
            details_seasons: Vec::new(),
            selected_season_id: None,
            details_episodes: Vec::new(),
            details_episodes_loading: false,
            selected_media_source_id: None,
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
            hero_elapsed_ms: 0,
            hero_anim_start_ms: 0,
            hero_resume_epoch: 0,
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
            main_window_handle: None,
            season_scroll_epoch: 0,
            toast: None,
            next_toast_id: 1,
            recent_scroll_offset: 0.0,
        };

        state.start_background_tasks(cx);
        if let Some(err) = cache_open_error {
            state.show_toast(
                format!(
                    "Couldn't open the CrustyFin database ({err}). Running with a temporary cache, so sign-ins and settings won't be saved this session."
                ),
                true,
                cx,
            );
        }
        state
    }

    fn start_background_tasks(&mut self, cx: &mut Context<Self>) {
        // Validate saved session & load content if present
        if let Some(session) = self.active_session.clone() {
            self.validate_and_boot_session(session, cx);
        } else {
            self.is_initializing = false;
        }

        // Connectivity monitor. Free while everything works: it only probes the server after a
        // transport failure was reported, or every 10 s while the server is marked offline.
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this.update(cx, |state, cx| state.tick_connectivity_monitor(cx)).is_err() {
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

    pub fn active_view_category(&self) -> ViewCategory {
        if self.active_view_id == "home" {
            return ViewCategory::Home;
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

    pub fn show_toast(&mut self, message: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.next_toast_id += 1;
        let toast_id = self.next_toast_id;
        self.toast = Some(ToastMessage {
            id: toast_id,
            message: message.into(),
            is_error,
        });
        cx.notify();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3500))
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
        if self.connectivity_probe_in_flight || self.is_initializing {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let min_gap = Duration::from_secs(if self.server_online { 5 } else { 10 });
        if self.last_connectivity_probe.is_some_and(|t| t.elapsed() < min_gap) {
            return;
        }
        // Image or API transport failures may come from a third-party host, so they only trigger a
        // probe of the actual server; `server_online` reflects that probe alone.
        if self.server_online && !crate::http::take_network_trouble() {
            return;
        }
        self.connectivity_probe_in_flight = true;
        self.last_connectivity_probe = Some(std::time::Instant::now());
        let jf = self.jellyfin.clone();
        let current = sess.server_url.clone();
        let (local_ep, remote_ep) = self.endpoints_for_session(&sess);
        let req_gen = self.content_generation;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let probe = crate::tokio_rt::run_tokio(async move {
                match jf.ping_server_with_timeout(&current, Duration::from_secs(4)).await {
                    Ok((_, ms)) => Some((current, ms)),
                    Err(_) => jf
                        .resolve_best_endpoint(local_ep.as_deref(), remote_ep.as_deref())
                        .await
                        .ok()
                        .map(|ep| (ep.url, ep.ping_ms)),
                }
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.connectivity_probe_in_flight = false;
                if state.content_generation != req_gen {
                    return;
                }
                let was_online = state.server_online;
                match probe {
                    Some((url, ms)) => {
                        state.server_online = true;
                        state.server_ping_ms = Some(ms);
                        let same_endpoint = state
                            .active_session
                            .as_ref()
                            .is_some_and(|s| server_urls_equal(&s.server_url, &url));
                        if !was_online {
                            log::info!("Server reachable again");
                            crate::http::note_server_reachable();
                            // Network changed (e.g. left home), or the last load came back empty
                            // because the server was down: reload with endpoint failover.
                            if !same_endpoint || state.content_load_failed {
                                state.load_content(cx);
                            }
                            if state.details_fetch_failed
                                && let Some(item) = state.selected_media_for_details.clone()
                            {
                                state.open_details(item, cx);
                            }
                        }
                    }
                    None => {
                        if was_online {
                            log::warn!("Server unreachable; showing cached library");
                        }
                        state.server_online = false;
                        state.server_ping_ms = None;
                    }
                }
                if was_online != state.server_online {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn persist_from_cache(&mut self) {
        self.saved_servers = self.cache.get_saved_servers().unwrap_or_default();
        self.saved_profiles = self.cache.get_saved_profiles().unwrap_or_default();
    }

    pub fn validate_and_boot_session(
        &mut self,
        session: JellyfinSession,
        cx: &mut Context<Self>,
    ) {
        self.is_initializing = true;
        self.session_auth_failed = false;
        let req_gen = self.content_generation;
        let jf = self.jellyfin.clone();
        let cache = self.cache.clone();
        let (local_ep, remote_ep) = self.endpoints_for_session(&session);

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let resolved_ep = {
                let jf = jf.clone();
                let l = local_ep.clone();
                let r = remote_ep.clone();
                crate::tokio_rt::run_tokio(async move {
                    jf.resolve_best_endpoint(l.as_deref(), r.as_deref()).await
                })
            }
            .await;

            match resolved_ep {
                Ok(ep) => {
                    let tok = session.token.clone();
                    let active_url = ep.url.clone();
                    let auth_res = {
                        let jf = jf.clone();
                        let u = active_url.clone();
                        crate::tokio_rt::run_tokio(async move {
                            jf.validate_session(&u, &tok).await
                        })
                    }
                    .await;

                    let _ = this.update(cx, |state, cx| {
                        if state.content_generation != req_gen {
                            return;
                        }
                        state.is_initializing = false;
                        state.server_online = true;
                        state.server_ping_ms = Some(ep.ping_ms);
                        state.server_version = Some(ep.info.version.clone());
                        let _ = cache.update_server_ping(&active_url, ep.ping_ms, &ep.info.version);

                        match auth_res {
                            Ok(Some(user)) => {
                                state.session_auth_failed = false;
                                state.user_is_admin = user.is_administrator();
                                let mut updated = session.clone();
                                updated.server_url = active_url.clone();
                                updated.local_url = local_ep.clone().or(updated.local_url);
                                updated.remote_url = remote_ep.clone().or(updated.remote_url);
                                if updated.server_id.is_none() && !ep.info.id.is_empty() {
                                    updated.server_id = Some(ep.info.id.clone());
                                }
                                if updated.server_name.is_none() && !ep.info.server_name.is_empty() {
                                    updated.server_name = Some(ep.info.server_name.clone());
                                }
                                if user.primary_image_tag.is_some() {
                                    updated.primary_image_tag = user.primary_image_tag.clone();
                                }
                                let upsert_srv = JellyfinServer {
                                    id: updated
                                        .server_id
                                        .clone()
                                        .unwrap_or_else(|| active_url.clone()),
                                    name: updated
                                        .server_name
                                        .clone()
                                        .unwrap_or_else(|| ep.info.server_name.clone()),
                                    url: active_url.clone(),
                                    local_url: updated.local_url.clone(),
                                    remote_url: updated.remote_url.clone(),
                                    last_connected: Some(chrono::Utc::now().to_rfc3339()),
                                    last_user_id: Some(updated.user_id.clone()),
                                    last_username: Some(updated.username.clone()),
                                    ping_ms: Some(ep.ping_ms),
                                    version: Some(ep.info.version.clone()),
                                };
                                if let Ok(saved) = cache.upsert_server_endpoints(
                                    &upsert_srv,
                                    updated.server_id.as_deref(),
                                    true,
                                ) {
                                    updated.server_name = Some(saved.name);
                                    updated.local_url = saved.local_url;
                                    updated.remote_url = saved.remote_url;
                                }
                                let _ = cache.set_active_session(Some(&updated));
                                let _ = cache.save_profile(
                                    &updated.server_url,
                                    &updated.user_id,
                                    &updated.username,
                                    &updated.token,
                                    updated.server_name.as_deref(),
                                    updated.server_id.as_deref(),
                                    updated.primary_image_tag.as_deref(),
                                );
                                state.active_session = Some(updated.clone());
                                state.media_prefs =
                                    cache.get_user_media_prefs(&updated.server_url, &updated.user_id);
                                state.home_prefs =
                                    cache.get_user_home_prefs(&updated.server_url, &updated.user_id);
                                state.persist_from_cache();
                                state.load_content(cx);
                            }
                            Ok(None) => {
                                state.session_auth_failed = true;
                            }
                            Err(e) => {
                                state.server_online = false;
                                state.content_load_failed = true;
                                state.show_toast(
                                    format!(
                                        "Server unreachable: {}",
                                        crate::backend::jellyfin::user_facing_error(&e)
                                    ),
                                    true,
                                    cx,
                                );
                            }
                        }
                        cx.notify();
                    });
                }
                Err(e) => {
                    let _ = this.update(cx, |state, cx| {
                        if state.content_generation != req_gen {
                            return;
                        }
                        state.is_initializing = false;
                        state.server_online = false;
                        // Booted offline: the connectivity monitor loads content once it is back.
                        state.content_load_failed = true;
                        state.show_toast(crate::backend::jellyfin::user_facing_error(&e), true, cx);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    pub fn endpoints_for_session(&self, session: &JellyfinSession) -> (Option<String>, Option<String>) {
        if let Some(srv) = self.saved_servers.iter().find(|s| s.matches_url(&session.server_url)) {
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

    pub fn open_profile_switcher(
        &mut self,
        initial_tab_servers: bool,
        initial_server_url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.active_modal = Some(ActiveModal::ProfileSwitcher {
            initial_tab_servers,
            initial_server_url,
        });
        cx.notify();
    }

    pub fn preferred_profile_for_server(&self, server: &JellyfinServer) -> Option<JellyfinSession> {
        let candidates: Vec<&JellyfinSession> = self
            .saved_profiles
            .iter()
            .filter(|p| server.matches_url(&p.server_url))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        if let Some(active) = self.active_session.as_ref()
            && let Some(m) = candidates
                .iter()
                .find(|p| p.username.eq_ignore_ascii_case(&active.username))
            {
                return Some((*m).clone());
            }
        if let Some(uid) = server.last_user_id.as_deref()
            && let Some(m) = candidates.iter().find(|p| p.user_id == uid) {
                return Some((*m).clone());
            }
        if let Some(uname) = server.last_username.as_deref()
            && let Some(m) = candidates
                .iter()
                .find(|p| p.username.eq_ignore_ascii_case(uname))
            {
                return Some((*m).clone());
            }
        Some(candidates[0].clone())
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
                        "Local"
                    } else {
                        "Remote"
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

    pub fn clear_server_session_content(&mut self) {
        self.public_users_cache.clear();
        self.library_views.clear();
        self.hero_items.clear();
        self.hero_index = 0;
        self.prev_hero_index = None;
        self.hero_transition_epoch = 0;
        self.hero_elapsed_ms = 0;
        self.hero_anim_start_ms = 0;
        self.hero_resume_epoch = 0;
        self.hero_hover_mask = 0;
        self.hero_hovered = false;
        self.continue_watching.clear();
        self.next_up_shows.clear();
        self.recently_added.clear();
        self.recently_added_movies.clear();
        self.recently_added_shows.clear();
        self.movies_catalog.clear();
        self.shows_catalog.clear();
        self.youtube_catalog.clear();
        self.playlists_catalog.clear();
        self.playlists_loading = false;
        self.library_items.clear();
        self.library_loading.clear();
        self.movies_filter = CatalogFilterMode::All;
        self.movies_genre = None;
        self.shows_filter = CatalogFilterMode::All;
        self.shows_genre = None;
        self.custom_filter = CatalogFilterMode::All;
        self.custom_genre = None;
        self.youtube_search.clear();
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
        self.selected_media_source_id = None;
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
        self.content_generation = self.content_generation.wrapping_add(1);
        self.user_is_admin = None;
        let clean_url = normalize_server_url(&session.server_url);
        let switching_endpoint = self
            .active_session
            .as_ref()
            .map(|prev| !server_urls_equal(&prev.server_url, &clean_url))
            .unwrap_or(true);

        let mut norm_session = session;
        norm_session.server_url = clean_url.clone();
        if let Some(existing_srv) = self.saved_servers.iter().find(|s| s.matches_url(&clean_url)) {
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
        }

        let _ = self.cache.save_profile(
            &norm_session.server_url,
            &norm_session.user_id,
            &norm_session.username,
            &norm_session.token,
            norm_session.server_name.as_deref(),
            norm_session.server_id.as_deref(),
            norm_session.primary_image_tag.as_deref(),
        );
        let _ = self.cache.set_active_session(Some(&norm_session));

        self.clear_server_session_content();
        self.active_session = Some(norm_session.clone());
        self.session_auth_failed = false;
        self.server_online = true;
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
        if let Some(sess) = &self.active_session {
            let jf = self.jellyfin.clone();
            let u = sess.server_url.clone();
            let t = sess.token.clone();
            cx.spawn(async move |_: WeakEntity<Self>, _cx| {
                let _ = crate::tokio_rt::run_tokio(async move { jf.logout_session(&u, &t).await })
                    .await;
            })
            .detach();
            let _ = self
                .cache
                .delete_profile(Some(&sess.server_url), &sess.user_id);
        }
        let _ = self.cache.set_active_session(None);
        self.active_session = None;
        self.session_auth_failed = false;
        self.user_is_admin = None;
        self.server_ping_ms = None;
        self.server_version = None;
        self.is_loading_content = false;
        self.clear_server_session_content();
        self.home_prefs = crate::backend::models::UserHomePreferences::default();
        self.persist_from_cache();
        if self.saved_servers.is_empty() {
            self.active_modal = Some(ActiveModal::StartupWizard);
            cx.notify();
        } else {
            self.open_profile_switcher(false, None, cx);
        }
    }

    pub fn load_content(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let req_gen = self.content_generation;
        self.is_loading_content = true;
        let jf = self.jellyfin.clone();
        let initial_url = sess.server_url.clone();
        let (local_ep, remote_ep) = self.endpoints_for_session(&sess);
        let uid = sess.user_id.clone();
        let tok = sess.token.clone();
        let seed = self.launch_seed;

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                // Automatic mid-session Local <-> Remote failover: if current active URL is unreachable,
                // seamlessly resolve Local-first -> Remote HTTPS before loading content.
                let mut url = initial_url.clone();
                let initial_timeout = if is_probable_local_url(&url) {
                    Duration::from_millis(1400)
                } else {
                    Duration::from_secs(6)
                };
                if jf.ping_server_with_timeout(&url, initial_timeout).await.is_err()
                    && let Ok(resolved) = jf
                        .resolve_best_endpoint(local_ep.as_deref(), remote_ep.as_deref())
                        .await
                    {
                        url = resolved.url;
                    }

                let auth_fut = jf.validate_session(&url, &tok);
                let views_fut = jf.get_user_views(&url, &uid, &tok);
                let cw_fut = jf.fetch_continue_watching(&url, &uid, &tok);
                let next_fut = jf.fetch_next_up(&url, &uid, &tok);
                let rec_fut = jf.fetch_library_media(&url, &uid, &tok, None, Some("recently_added"), Some(32));
                let rec_m_fut = jf.fetch_library_media(&url, &uid, &tok, None, Some("recently_added_movies"), Some(24));
                let rec_s_fut = jf.fetch_library_media(&url, &uid, &tok, None, Some("recently_added_shows"), Some(24));
                let mov_fut = jf.fetch_library_media(&url, &uid, &tok, None, Some("movies"), None);
                let shw_fut = jf.fetch_library_media(&url, &uid, &tok, None, Some("tvshows"), None);
                let ping_fut = jf.ping_server(&url);

                let (auth_r, views_r, cw_r, next_r, rec_r, rec_m_r, rec_s_r, mov_r, shw_r, ping_r) = tokio::join!(
                    auth_fut, views_fut, cw_fut, next_fut, rec_fut, rec_m_fut, rec_s_fut, mov_fut, shw_fut, ping_fut
                );

                let views_err = views_r.as_ref().err().map(crate::backend::jellyfin::user_facing_error);
                let views: Vec<LibraryView> = views_r
                    .unwrap_or_default()
                    .into_iter()
                    .map(|v| LibraryView {
                        id: v.id,
                        name: v.name,
                        collection_type: v.collection_type,
                    })
                    .collect();

                let yt_view_id = views
                    .iter()
                    .find(|v| classify_library(v) == ViewCategory::YouTube)
                    .map(|v| v.id.clone());

                let youtube_items = if let Some(pid) = yt_view_id.as_deref() {
                    jf.fetch_library_media(&url, &uid, &tok, Some(pid), Some("youtube"), None)
                        .await
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };

                let is_admin = auth_r.as_ref().ok().and_then(|u| u.as_ref()).and_then(|u| u.is_administrator());
                (
                    url,
                    matches!(auth_r, Ok(None)),
                    is_admin,
                    views_err,
                    views,
                    cw_r.unwrap_or_default(),
                    next_r.unwrap_or_default(),
                    rec_r.unwrap_or_default(),
                    rec_m_r.unwrap_or_default(),
                    rec_s_r.unwrap_or_default(),
                    mov_r.unwrap_or_default(),
                    shw_r.unwrap_or_default(),
                    youtube_items,
                    ping_r.map_err(|e| crate::backend::jellyfin::user_facing_error(&e)),
                )
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen {
                    return;
                }
                let (
                    loaded_url,
                    auth_unauthorized,
                    is_admin,
                    views_err,
                    views,
                    cw,
                    next_up,
                    recent,
                    recent_m,
                    recent_s,
                    raw_movies,
                    shows,
                    youtube,
                    ping_res,
                ) = result;

                state.content_load_failed = views_err.is_some();
                if auth_unauthorized {
                    state.session_auth_failed = true;
                }
                if views_err.is_some() && !state.library_views.is_empty() {
                    // Every fetch failed together, so the results are empty, not real. Keep what is
                    // already on screen; the connectivity monitor reloads once the server is back.
                    if ping_res.is_err() {
                        state.server_online = false;
                        state.server_ping_ms = None;
                    }
                    state.is_loading_content = false;
                    cx.notify();
                    return;
                }

                let yt_ids: HashSet<String> = youtube.iter().map(|y| y.id.clone()).collect();
                let movies: Vec<MediaItem> = raw_movies
                    .into_iter()
                    .filter(|m| !yt_ids.contains(&m.id))
                    .collect();

                if is_admin.is_some() {
                    state.user_is_admin = is_admin;
                }
                state.library_views = views;
                state.continue_watching = cw;
                state.next_up_shows = next_up;
                state.recently_added = recent
                    .into_iter()
                    .filter(|r| !yt_ids.contains(&r.id))
                    .collect();
                state.recently_added_movies = recent_m
                    .into_iter()
                    .filter(|r| !yt_ids.contains(&r.id))
                    .collect();
                state.recently_added_shows = recent_s;
                state.movies_catalog = movies;
                state.shows_catalog = shows;
                state.youtube_catalog = youtube;
                let had_hero = !state.hero_items.is_empty();
                state.hero_items = build_hero_spotlight(
                    &state.recently_added,
                    &state.movies_catalog,
                    &state.shows_catalog,
                    seed,
                );
                if !had_hero && !state.hero_items.is_empty() {
                    state.hero_index = 0;
                    state.prev_hero_index = None;
                    state.hero_elapsed_ms = 0;
                    state.hero_anim_start_ms = 0;
                    state.hero_hover_mask = 0;
                    state.hero_hovered = false;
                    state.hero_resume_epoch = state.hero_resume_epoch.wrapping_add(1);
                } else if state.hero_index >= state.hero_items.len() {
                    state.hero_index = 0;
                }
                if state
                    .prev_hero_index
                    .map(|p| p >= state.hero_items.len())
                    .unwrap_or(false)
                {
                    state.prev_hero_index = None;
                }
                if !loaded_url.is_empty()
                    && let Some(ref mut sess) = state.active_session
                        && !server_urls_equal(&sess.server_url, &loaded_url) {
                            sess.server_url = loaded_url.clone();
                            let _ = state.cache.set_active_session(Some(sess));
                        }
                match ping_res {
                    Ok((info, ms)) => {
                        state.server_online = true;
                        state.server_ping_ms = Some(ms);
                        state.server_version = Some(info.version.clone());
                        let _ = state.cache.update_server_ping(&loaded_url, ms, &info.version);
                        state.persist_from_cache();
                    }
                    Err(ping_err) => {
                        if state.library_views.is_empty() && state.movies_catalog.is_empty() && state.shows_catalog.is_empty() {
                            state.server_online = false;
                            state.server_ping_ms = None;
                            let detail = views_err.unwrap_or(ping_err);
                            state.show_toast(format!("Could not reach server: {}", detail), true, cx);
                        }
                    }
                }
                state.is_loading_content = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_music_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let req_gen = self.content_generation;
        let music_view_id = self
            .library_views
            .iter()
            .find(|v| v.id == self.active_view_id && classify_library(v) == ViewCategory::Music)
            .or_else(|| {
                self.library_views
                    .iter()
                    .find(|v| classify_library(v) == ViewCategory::Music)
            })
            .map(|v| v.id.clone());

        self.music_loading = true;
        cx.notify();

        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let pid = music_view_id.as_deref().map(|s| s.to_string());
            let out = crate::tokio_rt::run_tokio(async move {
                let p = pid.as_deref();
                let albums_f = jf.fetch_library_media(&url, &uid, &tok, p, Some("music_albums"), None);
                let sug_f = jf.fetch_latest_media(&url, &uid, &tok, p, 32);
                let art_f = jf.fetch_music_artists_typed(&url, &uid, p, false, &tok);
                let aart_f = jf.fetch_music_artists_typed(&url, &uid, p, true, &tok);
                let pl_f = jf.fetch_library_media(&url, &uid, &tok, None, Some("playlists"), None);
                let song_f = jf.fetch_library_media(&url, &uid, &tok, p, Some("music_songs"), None);
                let gen_f = jf.fetch_music_genres(&url, &uid, p, &tok);
                let col_f = jf.fetch_library_media(&url, &uid, &tok, None, Some("collections"), None);

                let (albums, sug, art, aart, pl, songs, genres, cols) =
                    tokio::join!(albums_f, sug_f, art_f, aart_f, pl_f, song_f, gen_f, col_f);

                (
                    albums.unwrap_or_default(),
                    sug.unwrap_or_default(),
                    art.unwrap_or_default(),
                    aart.unwrap_or_default(),
                    pl.unwrap_or_default(),
                    songs.unwrap_or_default(),
                    genres.unwrap_or_default(),
                    cols.unwrap_or_default(),
                )
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen {
                    return;
                }
                let (albums, sug, art, aart, pl, songs, genres, cols) = out;
                state.music_albums = albums;
                state.music_suggestions = sug;
                state.music_artists = art;
                state.music_album_artists = aart;
                state.music_playlists = pl;
                state.music_songs = songs;
                state.music_genres = genres;
                state.music_collections = cols;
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

    pub fn load_live_tv(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let req_gen = self.content_generation;
        self.live_tv_loading = true;
        cx.notify();
        let jf = self.jellyfin.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.get_live_tv_channels(&sess.server_url, &sess.user_id, &sess.token).await
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen {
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
                        state.live_tv_error =
                            Some(crate::backend::jellyfin::user_facing_error(&e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the server to tune `channel`, then plays it like any other video.
    pub fn play_live_channel(&mut self, channel: LiveTvChannel, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a server first", true, cx);
            return;
        };
        if self.live_tv_tuning.is_some() {
            return;
        }
        self.live_tv_tuning = Some(channel.id.clone());
        self.show_toast(format!("Tuning {}…", channel.name), false, cx);
        let jf = self.jellyfin.clone();
        let channel_id = channel.id.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.open_live_stream(&sess.server_url, &sess.user_id, &channel_id, &sess.token)
                    .await
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.live_tv_tuning = None;
                match res {
                    Ok(live) => {
                        let Some(server_url) =
                            state.active_session.as_ref().map(|s| s.server_url.clone())
                        else {
                            return;
                        };
                        let item = normalize_jellyfin_item(
                            &serde_json::json!({
                                "Id": channel.id,
                                "Name": channel.name,
                                "Type": "TvChannel",
                                "Overview": channel.program.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
                            }),
                            &server_url,
                        );
                        let prefs = state.media_prefs.clone();
                        let mpv_cfg = state.mpv_settings.clone();
                        state.spawn_mpv_for_item(
                            item, None, None, None, false, prefs, mpv_cfg, Some(live), cx,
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
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let req_gen = self.content_generation;
        let pl_view_id = self
            .library_views
            .iter()
            .find(|v| classify_library(v) == ViewCategory::Playlists)
            .map(|v| v.id.clone());

        self.playlists_loading = true;
        cx.notify();

        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.fetch_library_media(
                    &url,
                    &uid,
                    &tok,
                    pl_view_id.as_deref(),
                    Some("playlists"),
                    None,
                )
                .await
                .unwrap_or_default()
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen {
                    return;
                }
                state.playlists_catalog = res;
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
            self.home_prefs
                .hidden_nav_views
                .retain(|id| id != view_id);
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

    pub fn load_library_view_items(&mut self, view: LibraryView, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        if self.library_loading.contains(&view.id) {
            return;
        }
        let req_gen = self.content_generation;
        let vid = view.id.clone();
        self.library_loading.insert(vid.clone());
        cx.notify();

        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;
        let ct = view.collection_type.clone();
        let yt_fallback = if ct.is_none() && view.name.to_lowercase().contains("youtube") {
            Some("youtube".to_string())
        } else {
            ct
        };

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let items = crate::tokio_rt::run_tokio(async move {
                jf.fetch_library_media(
                    &url,
                    &uid,
                    &tok,
                    Some(&vid),
                    yt_fallback.as_deref(),
                    None,
                )
                .await
                .unwrap_or_default()
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if state.content_generation != req_gen {
                    return;
                }
                state.library_loading.remove(&view.id);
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
            music_drill: self.music_drill_title.as_ref().map(|title| MusicDrillSnapshot {
                title: title.clone(),
                subtitle: self.music_drill_subtitle.clone(),
                item: self.music_drill_item.clone(),
                items: self.music_drill_items.clone(),
            }),
        }
    }

    fn same_nav_location(a: &NavHistoryEntry, b: &NavHistoryEntry) -> bool {
        a.active_view_id == b.active_view_id
            && a.details_item.as_ref().map(|m| m.id.as_str())
                == b.details_item.as_ref().map(|m| m.id.as_str())
            && a.music_sub_view == b.music_sub_view
            && a.music_drill.as_ref().map(|d| d.title.as_str())
                == b.music_drill.as_ref().map(|d| d.title.as_str())
    }

    /// Record the current location onto the Back stack (and clear Forward) before navigating.
    pub fn push_nav_history(&mut self) {
        let snap = self.capture_nav_entry();
        nav_push_entry(&mut self.nav_back_stack, &mut self.nav_forward_stack, snap);
    }

    fn ensure_active_view_loaded(&mut self, cx: &mut Context<Self>) {
        let active_view = self.active_library_view().cloned();
        let cat = self.active_view_category();
        match cat {
            ViewCategory::Movies => {
                let multi_movies = self
                    .library_views
                    .iter()
                    .filter(|v| classify_library(v) == ViewCategory::Movies)
                    .count()
                    > 1;
                if let Some(view) = active_view
                    && (multi_movies || self.movies_catalog.is_empty())
                    && !self.library_items.contains_key(&view.id)
                {
                    self.load_library_view_items(view, cx);
                }
            }
            ViewCategory::TvShows => {
                let multi_shows = self
                    .library_views
                    .iter()
                    .filter(|v| classify_library(v) == ViewCategory::TvShows)
                    .count()
                    > 1;
                if let Some(view) = active_view
                    && (multi_shows || self.shows_catalog.is_empty())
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
        if let Some(prev) = nav_pop_back(&mut self.nav_back_stack, &mut self.nav_forward_stack, cur) {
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
        if let Some(next) = nav_pop_forward(&mut self.nav_back_stack, &mut self.nav_forward_stack, cur) {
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
        let is_music = self.active_view_category() == ViewCategory::Music;
        self.active_view_id = id;
        if !is_music {
            self.clear_music_drill();
        }
        self.clear_hero_hover();
        self.selected_media_for_details = None;
        self.details_more_menu_open = false;
        self.context_menu = None;
        self.open_sort_dropdown = None;
        let active_view = self.active_library_view().cloned();
        let cat = self.active_view_category();
        match cat {
            ViewCategory::Movies => {
                self.movies_visible_limit = 80;
                self.movies_genre = None;
                let multi_movies = self
                    .library_views
                    .iter()
                    .filter(|v| classify_library(v) == ViewCategory::Movies)
                    .count()
                    > 1;
                if let Some(view) = active_view
                    && (multi_movies || self.movies_catalog.is_empty())
                    && !self.library_items.contains_key(&view.id)
                {
                    self.load_library_view_items(view, cx);
                }
            }
            ViewCategory::TvShows => {
                self.shows_visible_limit = 80;
                self.shows_genre = None;
                let multi_shows = self
                    .library_views
                    .iter()
                    .filter(|v| classify_library(v) == ViewCategory::TvShows)
                    .count()
                    > 1;
                if let Some(view) = active_view
                    && (multi_shows || self.shows_catalog.is_empty())
                    && !self.library_items.contains_key(&view.id)
                {
                    self.load_library_view_items(view, cx);
                }
            }
            ViewCategory::Music => {
                self.clear_music_drill();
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
                self.custom_visible_limit = 80;
                self.custom_genre = None;
                self.custom_filter = CatalogFilterMode::All;
                if let Some(view) = active_view
                    && !self.library_items.contains_key(&view.id)
                {
                    self.load_library_view_items(view, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn save_home_prefs(&self) {
        if let Some(sess) = &self.active_session {
            let _ = self
                .cache
                .set_user_home_prefs(&sess.server_url, &sess.user_id, &self.home_prefs);
        }
    }

    pub fn save_media_prefs(&self) {
        if let Some(sess) = &self.active_session {
            let _ = self
                .cache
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
        let keep_hidden = self.home_prefs.hidden_nav_views.clone();
        let keep_order = self.home_prefs.nav_view_order.clone();
        self.home_prefs = UserHomePreferences::default();
        self.home_prefs.ui_scale = keep_scale;
        self.home_prefs.font_scale = keep_font;
        self.home_prefs.home_hero_height_pct = keep_home_hero;
        self.home_prefs.details_hero_height_pct = keep_details_hero;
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
        self.home_prefs.home_hero_height_pct = pct.clamp(45, 100);
        self.save_home_prefs();
        cx.notify();
    }

    pub fn set_details_hero_height_pct(&mut self, pct: u8, cx: &mut Context<Self>) {
        self.home_prefs.details_hero_height_pct = pct.clamp(45, 100);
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
        self.theme_prefs
            .custom_themes
            .retain(|c| c.id != spec.id);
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
            return Some(item.clone());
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
            self.hero_anim_start_ms = 0;
            return;
        }
        let target = next_idx % self.hero_items.len();
        self.hero_elapsed_ms = 0;
        self.hero_anim_start_ms = 0;
        self.hero_resume_epoch = self.hero_resume_epoch.wrapping_add(1);
        if target != self.hero_index {
            self.prev_hero_index = Some(self.hero_index % self.hero_items.len());
            self.hero_index = target;
            self.hero_transition_epoch = self.hero_transition_epoch.wrapping_add(1);
        }
    }

    pub fn apply_hero_control_hover(&mut self, control_bit: u8, hovered: bool) -> bool {
        let was_hovered = self.hero_hovered;
        if hovered {
            self.hero_hover_mask |= control_bit;
        } else {
            self.hero_hover_mask &= !control_bit;
        }
        let now_hovered = self.hero_hover_mask != 0;
        if was_hovered != now_hovered {
            self.hero_hovered = now_hovered;
            self.hero_anim_start_ms = self.hero_elapsed_ms.min(6500);
            if !now_hovered {
                self.hero_resume_epoch = self.hero_resume_epoch.wrapping_add(1);
            }
            return true;
        }
        false
    }

    pub fn set_hero_control_hovered(&mut self, control_bit: u8, hovered: bool, cx: &mut Context<Self>) {
        if self.apply_hero_control_hover(control_bit, hovered) {
            cx.notify();
        }
    }

    pub fn clear_hero_hover(&mut self) {
        if self.hero_hover_mask != 0 || self.hero_hovered {
            self.hero_hover_mask = 0;
            self.hero_hovered = false;
            self.hero_anim_start_ms = self.hero_elapsed_ms.min(6500);
            self.hero_resume_epoch = self.hero_resume_epoch.wrapping_add(1);
        }
    }

    pub fn tick_hero_auto_advance(&mut self, delta_ms: u64) -> bool {
        let home_visible = self.active_view_id == "home"
            && self.selected_media_for_details.is_none()
            && self.active_modal.is_none()
            && self.context_menu.is_none();
        if !home_visible {
            self.clear_hero_hover();
            return false;
        }
        if !self.hero_hovered && self.hero_items.len() > 1 {
            self.hero_elapsed_ms = self.hero_elapsed_ms.saturating_add(delta_ms);
            if self.hero_elapsed_ms >= 6500 {
                let next = self.hero_index + 1;
                self.set_hero_index(next);
                return true;
            }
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
            self.open_profile_switcher(false, None, cx);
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
                self.show_toast("Refreshing Music library...", false, cx);
            }
            ViewCategory::Playlists => {
                self.load_playlists_catalog(cx);
                self.show_toast("Refreshing Playlists...", false, cx);
            }
            ViewCategory::LiveTv => {
                self.load_live_tv(cx);
                self.show_toast("Refreshing Live TV...", false, cx);
            }
            _ => {
                self.load_content(cx);
                self.show_toast("Refreshing library feeds...", false, cx);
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
        let Some(series_id) = episode.series_id.clone().filter(|s| !s.is_empty()) else {
            return;
        };
        let Some(server_url) = self.active_session.as_ref().map(|s| s.server_url.clone()) else {
            return;
        };
        // A placeholder until the full details arrive (open_details fetches them by id).
        let series = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({
                "Id": series_id,
                "Name": episode.series_title.clone().unwrap_or_default(),
                "Type": "Series",
            }),
            &server_url,
        );
        self.open_details_on_season(series, episode.season_id.clone(), cx);
    }

    /// Like `open_details`; for a show, `season_id` picks the season shown first.
    fn open_details_on_season(&mut self, item: MediaItem, season_id: Option<String>, cx: &mut Context<Self>) {
        let opening_same = self
            .selected_media_for_details
            .as_ref()
            .is_some_and(|cur| cur.id == item.id);
        if !opening_same {
            self.push_nav_history();
        }
        self.load_details_no_history(item, season_id, cx);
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
        self.selected_media_source_id = item
            .media_sources
            .as_ref()
            .and_then(|s| s.first())
            .map(|s| s.id.clone());
        self.selected_audio_stream_index = None;
        self.selected_subtitle_stream_index = None;
        self.selected_media_for_details = Some(item.clone());
        self.details_seasons.clear();
        self.details_episodes.clear();
        self.selected_season_id = None;
        self.details_loading = true;
        self.details_fetch_failed = false;
        cx.notify();

        let Some(sess) = self.active_session.clone() else {
            self.details_loading = false;
            cx.notify();
            return;
        };
        let target_id = item.id.clone();

        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let id_clone = target_id.clone();
            let fetched = crate::tokio_rt::run_tokio(async move {
                let details = jf
                    .fetch_typed_item_details(&url, &uid, &id_clone, &tok)
                    .await?;
                let is_series = details
                    .media_type
                    .as_deref()
                    .map(|t| t.eq_ignore_ascii_case("Series"))
                    .unwrap_or(false);
                if is_series {
                    let seasons = jf
                        .fetch_typed_show_seasons(&url, &uid, &details.id, &tok)
                        .await
                        .unwrap_or_default();
                    let first_season_id = season_id
                        .filter(|id| seasons.iter().any(|s| &s.id == id))
                        .or_else(|| seasons.first().map(|s| s.id.clone()));
                    let episodes = if let Some(sid) = first_season_id.as_deref() {
                        jf.fetch_typed_season_episodes(&url, &uid, &details.id, sid, &tok)
                            .await
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    anyhow::Ok((details, seasons, first_season_id, episodes))
                } else {
                    anyhow::Ok((details, Vec::new(), None, Vec::new()))
                }
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                state.details_loading = false;
                let still_open = state
                    .selected_media_for_details
                    .as_ref()
                    .is_some_and(|m| m.id == target_id);
                if fetched.is_err() && still_open {
                    state.details_fetch_failed = true;
                }
                if let Ok((details, seasons, first_sid, episodes)) = fetched
                    && state
                        .selected_media_for_details
                        .as_ref()
                        .map(|m| m.id == target_id)
                        .unwrap_or(false)
                    {
                        if let Some(first_src) = details.media_sources.as_ref().and_then(|s| s.first())
                        {
                            state.selected_media_source_id = Some(first_src.id.clone());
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
                                    .selected_media_source_id
                                    .as_deref()
                                    .and_then(|sid| srcs.iter().find(|s| s.id == sid))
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
                        let sel_audio_lang = ranked
                            .first()
                            .and_then(|r| r.track.language.as_deref());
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

    pub fn select_season_and_scroll(&mut self, series_id: String, season_id: String, cx: &mut Context<Self>) {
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

        let Some(sess) = self.active_session.clone() else {
            self.details_episodes_loading = false;
            cx.notify();
            return;
        };
        cx.notify();
        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;
        let expected_series_id = series_id.clone();
        let expected_season_id = season_id.clone();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let eps = crate::tokio_rt::run_tokio(async move {
                jf.fetch_typed_season_episodes(&url, &uid, &series_id, &season_id, &tok)
                    .await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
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
                        state.show_toast(format!("Failed loading season episodes: {err:#}"), true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_details(&mut self, cx: &mut Context<Self>) {
        self.selected_media_for_details = None;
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

        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let Some(current) = self.selected_media_for_details.clone() else {
            return;
        };
        let target_id = current.id.clone();
        let kept_season_id = self.selected_season_id.clone();
        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let fetched = crate::tokio_rt::run_tokio(async move {
                let details = jf
                    .fetch_typed_item_details(&url, &uid, &target_id, &tok)
                    .await?;
                let is_series = details
                    .media_type
                    .as_deref()
                    .map(|t| t.eq_ignore_ascii_case("Series"))
                    .unwrap_or(false);
                if is_series {
                    let seasons = jf
                        .fetch_typed_show_seasons(&url, &uid, &details.id, &tok)
                        .await
                        .unwrap_or_default();
                    let active_sid = kept_season_id
                        .filter(|k| seasons.iter().any(|s| &s.id == k))
                        .or_else(|| seasons.first().map(|s| s.id.clone()));
                    let episodes = if let Some(sid) = active_sid.as_deref() {
                        jf.fetch_typed_season_episodes(&url, &uid, &details.id, sid, &tok)
                            .await
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    anyhow::Ok((details, seasons, active_sid, episodes))
                } else {
                    anyhow::Ok((details, Vec::new(), None, Vec::new()))
                }
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if let Ok((details, seasons, sid, episodes)) = fetched
                    && state
                        .selected_media_for_details
                        .as_ref()
                        .map(|m| m.id == details.id)
                        .unwrap_or(false)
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
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let next_played = !item.is_played.unwrap_or(false);
        self.apply_watched_locally(&item.id, next_played);
        cx.notify();

        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;
        let item_id = item.id.clone();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                if next_played {
                    jf.mark_played(&url, &uid, &item_id, &tok).await
                } else {
                    jf.mark_unplayed(&url, &uid, &item_id, &tok).await
                }
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if let Err(e) = res {
                    state.apply_watched_locally(&item.id, !next_played);
                    state.show_toast(format!("Failed to update watched state: {}", e), true, cx);
                } else {
                    state.show_toast(
                        if next_played {
                            format!("Marked \"{}\" as watched", item.title)
                        } else {
                            format!("Marked \"{}\" as unwatched", item.title)
                        },
                        false,
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_favorite(&mut self, item: MediaItem, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let next_fav = !item.is_favorite.unwrap_or(false);
        self.apply_favorite_locally(&item.id, next_fav);
        cx.notify();

        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let uid = sess.user_id;
        let tok = sess.token;
        let item_id = item.id.clone();

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.set_favorite(&url, &uid, &item_id, next_fav, &tok).await
            })
            .await;

            let _ = this.update(cx, |state, cx| {
                if let Err(e) = res {
                    state.apply_favorite_locally(&item.id, !next_fav);
                    state.show_toast(format!("Failed to toggle favorite: {}", e), true, cx);
                } else {
                    state.show_toast(
                        if next_fav {
                            format!("Added \"{}\" to favorites", item.title)
                        } else {
                            format!("Removed \"{}\" from favorites", item.title)
                        },
                        false,
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_watched_locally(&mut self, item_id: &str, is_played: bool) {
        let update_vec = |items: &mut Vec<MediaItem>| {
            for m in items.iter_mut() {
                if m.id == item_id {
                    m.is_played = Some(is_played);
                    if is_played {
                        m.playback_position_seconds = Some(0);
                    }
                }
            }
        };
        update_vec(&mut self.continue_watching);
        if is_played {
            self.continue_watching.retain(|m| m.id != item_id);
        }
        update_vec(&mut self.next_up_shows);
        update_vec(&mut self.recently_added);
        update_vec(&mut self.recently_added_movies);
        update_vec(&mut self.recently_added_shows);
        update_vec(&mut self.movies_catalog);
        update_vec(&mut self.shows_catalog);
        update_vec(&mut self.youtube_catalog);
        update_vec(&mut self.hero_items);
        update_vec(&mut self.details_episodes);
        update_vec(&mut self.music_albums);
        update_vec(&mut self.music_suggestions);
        update_vec(&mut self.music_playlists);
        update_vec(&mut self.music_songs);
        update_vec(&mut self.music_collections);
        update_vec(&mut self.music_drill_items);
        if let Some(m) = self.music_drill_item.as_mut()
            && m.id == item_id {
                m.is_played = Some(is_played);
                if is_played {
                    m.playback_position_seconds = Some(0);
                }
            }
        if let Some(mp) = self.music_player.as_mut() {
            if mp.current_item.id == item_id {
                mp.current_item.is_played = Some(is_played);
            }
            update_vec(&mut mp.queue);
        }
        for list in self.library_items.values_mut() {
            update_vec(list);
        }
        for s in self.details_seasons.iter_mut() {
            if s.id == item_id {
                s.is_played = Some(is_played);
            }
        }
        if let Some(d) = self.selected_media_for_details.as_mut()
            && d.id == item_id {
                d.is_played = Some(is_played);
                if is_played {
                    d.playback_position_seconds = Some(0);
                }
            }
    }

    pub fn update_local_playback_position(&mut self, item_id: &str, secs: i64) {
        let update_vec = |items: &mut Vec<MediaItem>| {
            for m in items.iter_mut() {
                if m.id == item_id {
                    m.playback_position_seconds = Some(secs.max(0));
                }
            }
        };
        update_vec(&mut self.continue_watching);
        update_vec(&mut self.next_up_shows);
        update_vec(&mut self.recently_added);
        update_vec(&mut self.recently_added_movies);
        update_vec(&mut self.recently_added_shows);
        update_vec(&mut self.movies_catalog);
        update_vec(&mut self.shows_catalog);
        update_vec(&mut self.youtube_catalog);
        update_vec(&mut self.hero_items);
        update_vec(&mut self.details_episodes);
        update_vec(&mut self.music_albums);
        update_vec(&mut self.music_suggestions);
        update_vec(&mut self.music_playlists);
        update_vec(&mut self.music_songs);
        update_vec(&mut self.music_collections);
        update_vec(&mut self.music_drill_items);
        if let Some(m) = self.music_drill_item.as_mut()
            && m.id == item_id {
                m.playback_position_seconds = Some(secs.max(0));
            }
        if let Some(mp) = self.music_player.as_mut() {
            if mp.current_item.id == item_id {
                mp.current_item.playback_position_seconds = Some(secs.max(0));
            }
            update_vec(&mut mp.queue);
        }
        for list in self.library_items.values_mut() {
            update_vec(list);
        }
        if let Some(d) = self.selected_media_for_details.as_mut()
            && d.id == item_id {
                d.playback_position_seconds = Some(secs.max(0));
            }
    }

    fn apply_favorite_locally(&mut self, item_id: &str, is_favorite: bool) {
        let update_vec = |items: &mut Vec<MediaItem>| {
            for m in items.iter_mut() {
                if m.id == item_id {
                    m.is_favorite = Some(is_favorite);
                }
            }
        };
        update_vec(&mut self.continue_watching);
        update_vec(&mut self.next_up_shows);
        update_vec(&mut self.recently_added);
        update_vec(&mut self.recently_added_movies);
        update_vec(&mut self.recently_added_shows);
        update_vec(&mut self.movies_catalog);
        update_vec(&mut self.shows_catalog);
        update_vec(&mut self.youtube_catalog);
        update_vec(&mut self.hero_items);
        update_vec(&mut self.details_episodes);
        update_vec(&mut self.music_albums);
        update_vec(&mut self.music_suggestions);
        update_vec(&mut self.music_playlists);
        update_vec(&mut self.music_songs);
        update_vec(&mut self.music_collections);
        update_vec(&mut self.music_drill_items);
        if let Some(m) = self.music_drill_item.as_mut()
            && m.id == item_id {
                m.is_favorite = Some(is_favorite);
            }
        if let Some(mp) = self.music_player.as_mut() {
            if mp.current_item.id == item_id {
                mp.current_item.is_favorite = Some(is_favorite);
            }
            update_vec(&mut mp.queue);
        }
        for list in self.library_items.values_mut() {
            update_vec(list);
        }
        if let Some(d) = self.selected_media_for_details.as_mut()
            && d.id == item_id {
                d.is_favorite = Some(is_favorite);
            }
    }

    pub fn play_item(
        &mut self,
        item: MediaItem,
        source_override: Option<String>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a server first", true, cx);
            return;
        };
        let is_series = item
            .media_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Series"))
            .unwrap_or(false);

        if is_series {
            let jf = self.jellyfin.clone();
            let url = sess.server_url.clone();
            let uid = sess.user_id.clone();
            let tok = sess.token.clone();
            let series_id = item.id.clone();
            let prefs = self.media_prefs.clone();
            let mpv_cfg = self.mpv_settings.clone();

            self.show_toast(format!("Finding next episode for {}...", item.title), false, cx);

            cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let target_ep: anyhow::Result<MediaItem> = crate::tokio_rt::run_tokio(async move {
                    if let Ok(next_eps) = jf.fetch_next_up(&url, &uid, &tok).await
                        && let Some(found) = next_eps
                            .into_iter()
                            .find(|e| e.series_id.as_deref() == Some(series_id.as_str()))
                        {
                            return Ok(found);
                        }
                    let all_eps = jf
                        .get_series_episodes(&url, &series_id, &uid, &tok)
                        .await?;
                    let normalized: Vec<MediaItem> = all_eps
                        .into_iter()
                        .filter_map(|e| serde_json::to_value(e).ok())
                        .map(|v| normalize_jellyfin_item(&v, &url))
                        .collect();
                    let first = normalized
                        .iter()
                        .find(|e| !e.is_played.unwrap_or(false))
                        .cloned()
                        .or_else(|| normalized.into_iter().next())
                        .ok_or_else(|| anyhow::anyhow!("No playable episodes found for series"))?;
                    Ok(first)
                })
                .await;

                let _ = this.update(cx, |state, cx| match target_ep {
                    Ok(ep) => {
                        state.spawn_mpv_for_item(ep, None, None, None, true, prefs, mpv_cfg, None, cx);
                    }
                    Err(e) => {
                        state.show_toast(format!("Playback error: {}", e), true, cx);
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
            self.play_music_queue(vec![item], 0, false, cx);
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

    pub fn create_playback_reporter(
        &self,
        item_id: &str,
        media_source_id: Option<String>,
        initial_pos_secs: f64,
    ) -> PlaybackSessionReporter {
        self.reporter_for(PlaybackReportMeta::new(item_id, media_source_id), initial_pos_secs)
    }

    fn reporter_for(&self, meta: PlaybackReportMeta, initial_pos_secs: f64) -> PlaybackSessionReporter {
        let (url, tok) = self
            .active_session
            .as_ref()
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
        self.update_local_playback_position(&sess_info.item.id, pos_secs.round() as i64);
        let completed = snap.eof_reached
            || (snap.duration_secs > 60.0 && pos_secs >= snap.duration_secs * 0.90);
        if completed {
            self.apply_watched_locally(&sess_info.item.id, true);
        }

        let Some(stop_fut) = sess_info.reporter.stop_future(pos_secs) else {
            if refresh_after_stop {
                self.reload_active_item_after_edit(cx);
            }
            return;
        };

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            crate::tokio_rt::run_tokio(stop_fut).await;
            if refresh_after_stop {
                let _ = this.update(cx, |state, cx| {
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
            mp.reporter
                .stop_blocking(pos, Duration::from_millis(1200));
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
                && !finished && observed {
                    reporter.report_progress_blocking(pos, paused, Duration::from_millis(1200));
                }
        }
    }

    pub fn activate_inbuilt_session(
        &mut self,
        session: InbuiltPlaybackSession,
        cx: &mut Context<Self>,
    ) {
        self.pip_release_sub = None;
        if let Some(prev_pip) = self.active_pip_session.take()
            && !Arc::ptr_eq(&prev_pip.player, &session.player) {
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

    pub fn build_inbuilt_playback_request(
        &self,
        item: &MediaItem,
        source_override: Option<&str>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
    ) -> Option<(InbuiltPlaybackRequest, Option<String>, bool, String)> {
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
        source_override: Option<&str>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
        audio_only: bool,
    ) -> Option<(InbuiltPlaybackRequest, Option<String>, bool, String)> {
        let sess = self.active_session.clone()?;
        let is_audio = item
            .media_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Audio"))
            .unwrap_or(false);

        let selected_src = item.media_sources.as_ref().and_then(|srcs| {
            source_override
                .and_then(|sid| srcs.iter().find(|s| s.id == sid))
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

        let is_sub = |t: &&crate::backend::models::MediaStreamTrack| t.stream_type.eq_ignore_ascii_case("Subtitle");
        let embedded_subs: Vec<_> = tracks.iter().filter(is_sub).filter(|t| !t.is_external).collect();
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

        let stream_url = crate::backend::normalizer::build_stream_url_with_options(
            &sess.server_url,
            &item.id,
            resolved_source_id.as_deref(),
            is_audio,
        );

        let start_secs = if resume {
            item.playback_position_seconds.filter(|&s| s > 5).map(|s| s as u64)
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

        let method_label = if is_audio {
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
            audio_lang: alang_arg,
            subtitle_lang: Some(prefs.preferred_subtitle_language.clone()),
            subtitle_style: self.subtitle_settings,
            external_subtitles,
            audio_only,
            initial_volume: audio_only.then_some(self.music_volume),
            initial_muted: audio_only && self.music_muted,
        };
        let is_local = is_probable_local_url(&sess.server_url);
        Some((req, resolved_source_id, is_local, method_label))
    }

    pub fn play_music_queue(
        &mut self,
        queue: Vec<MediaItem>,
        start_index: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if queue.is_empty() {
            self.show_toast("No playable tracks found", true, cx);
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
        self.start_music_track_at(queue, idx, shuffle, shuffle_order, repeat, art_expanded, false, cx);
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
        cx: &mut Context<Self>,
    ) {
        if self.active_session.is_none() {
            self.show_toast("Connect to a server first", true, cx);
            return;
        }
        if mpv_runner::find_libmpv_library().is_none() {
            self.active_modal = Some(ActiveModal::Settings(SettingsTab::Engine));
            self.show_toast(
                "Inbuilt player engine (libmpv) not installed — install it in Engine settings to play music",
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
        let Some((req, resolved_source_id, _, _)) = self
            .build_inbuilt_playback_request_with_mode(&track, None, None, None, false, true)
        else {
            return;
        };
        let reporter = self.create_playback_reporter(&track.id, resolved_source_id, 0.0);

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
                    last_report_secs: 0.0,
                });
                cx.notify();
            }
            Err(e) => {
                self.show_toast(format!("Failed playing music track: {}", crate::backend::jellyfin::user_facing_error(&e)), true, cx);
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
            mp.reporter.report_start(snap.position_secs, snap.paused);
        } else if snap.file_loaded && !snap.eof_reached {
            let elapsed = mp.last_report_at.elapsed();
            let pause_changed = mp.last_report_paused.map(|p| p != snap.paused).unwrap_or(false);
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
                mp.reporter.report_progress(snap.position_secs, snap.paused, ev);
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
        source_override: Option<String>,
        audio_override: Option<i32>,
        subtitle_override: Option<Option<i32>>,
        resume: bool,
        prefs: UserMediaPreferences,
        mpv_cfg: MpvEngineSettings,
        live: Option<LiveStreamInfo>,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        // A Live TV stream plays from where the server opened it, from "now", and its reports
        // name the stream so the server can close the tuner afterwards.
        let use_live = |req: &mut InbuiltPlaybackRequest| {
            if let Some(live) = &live {
                req.stream_url = live.url.clone();
                req.start_seconds = None;
                req.external_subtitles.clear();
            }
        };
        let make_reporter = |state: &Self, item_id: &str, source: Option<String>, start: f64| match &live {
            Some(live) => state.reporter_for(PlaybackReportMeta::for_live_stream(item_id, live), 0.0),
            None => state.create_playback_reporter(item_id, source, start),
        };

        if mpv_cfg.playback_mode == PlaybackEngineMode::Inbuilt {
            self.shutdown_active_music_session(cx);
            if mpv_runner::find_libmpv_library().is_none() {
                self.active_modal = Some(ActiveModal::Settings(SettingsTab::Engine));
                self.show_toast(
                    "Inbuilt player engine (libmpv) not installed — install it or switch to System Player in Engine settings",
                    true,
                    cx,
                );
                return;
            }
            if let Some(prev_player) = self.active_inbuilt_player.take()
                && let Some((prev_sess, live_snap)) =
                    prev_player.update(cx, |v, cx| v.close_from_state(cx))
                {
                    self.stop_inbuilt_session(&prev_sess, &live_snap, false, cx);
                }
            if self.active_pip_session.is_some() || self.active_pip_window.is_some() {
                self.close_active_pip_window(true, cx);
            }
            let Some((mut req, resolved_source_id, is_local, method_label)) = self
                .build_inbuilt_playback_request(
                    &item,
                    source_override.as_deref(),
                    audio_override,
                    subtitle_override,
                    resume,
                )
            else {
                return;
            };
            use_live(&mut req);
            let stream_url = req.stream_url.clone();
            let title = req.title.clone();
            let reporter = make_reporter(
                self,
                &item.id,
                resolved_source_id.clone(),
                req.start_seconds.unwrap_or(0) as f64,
            );
            match InbuiltMpvPlayer::start(req) {
                Ok(player) => {
                    let playback_sess = InbuiltPlaybackSession {
                        player: Arc::new(player),
                        item,
                        source_id: resolved_source_id,
                        stream_url,
                        stream_method_label: method_label,
                        server_is_local: is_local,
                        title,
                        reporter,
                    };
                    self.activate_inbuilt_session(playback_sess, cx);
                }
                Err(e) => {
                    self.show_toast(format!("Failed starting inbuilt player: {}", crate::backend::jellyfin::user_facing_error(&e)), true, cx);
                }
            }
            return;
        }

        let mpv_cfg = self.mpv_settings.clone();
        self.shutdown_active_music_session(cx);
        let Some((mut req, resolved_source_id, _, _)) = self.build_inbuilt_playback_request(
            &item,
            source_override.as_deref(),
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
            &item_id,
            resolved_source_id,
            start_secs.unwrap_or(0) as f64,
        );

        self.show_toast(format!("Launching external player for \"{}\"", title), false, cx);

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
                    let _ = this.update(cx, |state, _| {
                        state
                            .active_external_sessions
                            .retain(|r| !r.lock().map(|g| g.finished).unwrap_or(true));
                        state.active_external_sessions.push(ext_record);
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
                                    state.update_local_playback_position(&item_id, secs);
                                    cx.notify();
                                });
                            }
                            ExtMonitorMsg::Stopped { pos_secs, completed } => {
                                let _ = this.update(cx, |state, cx| {
                                    state
                                        .active_external_sessions
                                        .retain(|r| !r.lock().map(|g| g.finished).unwrap_or(true));
                                    state.update_local_playback_position(
                                        &item_id,
                                        pos_secs.round() as i64,
                                    );
                                    if completed {
                                        state.apply_watched_locally(&item_id, true);
                                    }
                                    state.reload_active_item_after_edit(cx);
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
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let tok = sess.token;
        let item_id = item.id.clone();
        let title = item.title.clone();
        self.show_toast(format!("Refreshing metadata for \"{}\"...", title), false, cx);

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.refresh_metadata(&url, &item_id, &tok).await
            })
            .await;
            let is_ok = res.is_ok();
            let _ = this.update(cx, |state, cx| match res {
                Ok(_) => state.show_toast(
                    format!("Metadata refresh queued for \"{}\"", title),
                    false,
                    cx,
                ),
                Err(e) => state.show_toast(format!("Refresh failed: {}", e), true, cx),
            });
            if is_ok {
                crate::tokio_rt::run_tokio(async {
                    tokio::time::sleep(std::time::Duration::from_millis(1400)).await;
                })
                .await;
                let _ = this.update(cx, |state, cx| {
                    state.reload_active_item_after_edit(cx);
                });
            }
        })
        .detach();
    }

    pub fn trigger_library_scan(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let jf = self.jellyfin.clone();
        let url = sess.server_url;
        let tok = sess.token;

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.refresh_library(&url, &tok).await
            })
            .await;
            let _ = this.update(cx, |state, cx| match res {
                Ok(_) => state.show_toast("Library scan started on server", false, cx),
                Err(e) => state.show_toast(format!("Scan failed: {}", e), true, cx),
            });
        })
        .detach();
    }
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
            && let Ok(sample) =
                mpv_runner::poll_external_player_state(mon, child_pid, started_at.elapsed().as_secs())
        {
            st.apply_sample(sample);
            if let Ok(mut g) = ext_record.lock() {
                g.last_pos_secs = st.last_pos;
                g.last_paused = st.last_paused;
                g.observed_valid_pos = st.observed_valid_pos;
            }
            if st.observed_valid_pos && !exited {
                let elapsed = last_sent_at.elapsed();
                let pause_changed =
                    last_sent_paused.map(|p| p != st.last_paused).unwrap_or(false);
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
    let mut seen = HashSet::new();
    let mut pool = Vec::new();
    for item in recent.iter().chain(movies.iter()).chain(shows.iter()) {
        if item.is_played.unwrap_or(false) {
            continue;
        }
        if item.backdrop_url.is_empty() {
            continue;
        }
        if seen.insert(item.id.clone()) {
            pool.push(item.clone());
        }
    }

    // Prefer items whose backdrop differs from poster (genuine wide art)
    pool.sort_by_key(|m| {
        if m.backdrop_url != m.poster_url {
            0
        } else {
            1
        }
    });

    // Deterministic XorShift64 shuffle within tiers so each launch looks fresh but doesn't thrash
    let split_idx = pool
        .partition_point(|m| m.backdrop_url != m.poster_url);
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

pub fn filter_and_sort_catalog(
    items: &[MediaItem],
    filter: CatalogFilterMode,
    sort: CatalogSortBy,
    genre: Option<&str>,
    query: &str,
) -> Vec<MediaItem> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<MediaItem> = items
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
        .cloned()
        .collect();

    match sort {
        CatalogSortBy::TitleAsc => {
            out.sort_by_key(|a| a.title.to_lowercase());
        }
        CatalogSortBy::TitleDesc => {
            out.sort_by_key(|a| std::cmp::Reverse(a.title.to_lowercase()));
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

    fn sample_item(id: &str, title: &str, year: i32, played: bool, fav: bool, rating: Option<f32>) -> MediaItem {
        MediaItem {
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
        }
    }

    #[test]
    fn catalog_filter_and_sort_works() {
        let items = vec![
            sample_item("1", "Zebra", 2020, true, false, Some(7.0)),
            sample_item("2", "Alpha", 2024, false, true, Some(9.2)),
            sample_item("3", "Middle", 2022, false, false, Some(8.1)),
        ];
        let unwatched = filter_and_sort_catalog(&items, CatalogFilterMode::Unwatched, CatalogSortBy::RatingDesc, None, "");
        assert_eq!(unwatched.len(), 2);
        assert_eq!(unwatched[0].id, "2");
        assert_eq!(unwatched[1].id, "3");

        let favs = filter_and_sort_catalog(&items, CatalogFilterMode::Favorites, CatalogSortBy::TitleAsc, Some("Action"), "alp");
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].id, "2");
    }

    #[test]
    fn hero_spotlight_excludes_watched_and_caps_at_ten() {
        let mut list = Vec::new();
        for i in 0..15 {
            list.push(sample_item(&i.to_string(), &format!("M{}", i), 2024, i % 5 == 0, false, None));
        }
        let hero = build_hero_spotlight(&list, &[], &[], 42);
        assert_eq!(hero.len(), 10);
        assert!(hero.iter().all(|m| !m.is_played.unwrap_or(false)));
    }

    #[test]
    fn reorder_home_sections_moves_target_cleanly() {
        let mut sections = vec![
            HomeSectionConfig { kind: HomeSectionKind::HeroSpotlight, enabled: true },
            HomeSectionConfig { kind: HomeSectionKind::ContinueWatching, enabled: true },
            HomeSectionConfig { kind: HomeSectionKind::RecentlyAddedMovies, enabled: true },
            HomeSectionConfig { kind: HomeSectionKind::RecentlyAddedShows, enabled: true },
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
            effective_playback_stop_secs(st.last_pos, st.last_dur, st.observed_valid_pos, st.saw_eof, 1800.0),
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
            effective_playback_stop_secs(eof.last_pos, eof.last_dur, eof.observed_valid_pos, eof.saw_eof, 0.0),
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
        assert_eq!(current.details_item.as_ref().map(|m| m.id.as_str()), Some("ep-1"));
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
        assert_eq!(current.details_item.as_ref().map(|m| m.id.as_str()), Some("ep-1"));
        current = nav_pop_forward(&mut back, &mut forward, current).unwrap();
        assert_eq!(current.details_item.as_ref().map(|m| m.id.as_str()), Some("ser-1"));
        assert!(nav_pop_forward(&mut back, &mut forward, current.clone()).is_none());

        // Stepping back once then pushing a new navigation clears forward stack
        current = nav_pop_back(&mut back, &mut forward, current).unwrap();
        assert_eq!(forward.len(), 1);
        nav_push_entry(&mut back, &mut forward, current);
        assert!(forward.is_empty());
    }
}
