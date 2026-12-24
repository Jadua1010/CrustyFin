#![allow(dead_code)]

use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyWindowHandle, App, Bounds, ClipboardItem, ContentMask, Context,
    Corners, CursorStyle, Element, ElementId, Entity, FocusHandle, Focusable, GlobalElementId,
    Hitbox, InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton, ObjectFit,
    Pixels, Render, RenderImage, ScrollHandle, SharedString, SharedUri, Style, Subscription,
    Window, WindowBounds, WindowKind, WindowOptions, div, img, linear_color_stop, linear_gradient,
    point, prelude::*, px, size,
};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;

use crate::backend::federation;
use crate::backend::inbuilt_player::{
    InbuiltMpvPlayer, PlayerSnapshot, PlayerTrack, RawVideoFrame,
};
use crate::backend::jellyfin::SyncPlayGroupInfo;
use crate::backend::metadata::{format_date_ymd, truncate_text_at_word};
use crate::backend::models::FederatedItemRef;
use crate::backend::models::{
    JellyfinSession, MediaItem, MediaSegment, MediaSegmentKind, SeasonItem, SubtitleBgStyle,
    SubtitleColorPreset, SubtitleSizePreset, SubtitleStyleSettings, TrickplayCell, TrickplayInfo,
    UpNextWindow, active_skip_segment, entered_by_playback, matching_source, next_episode_after,
    up_next_window,
};
use crate::backend::normalizer::build_image_url;
use crate::backend::remote_control::{RemoteGeneralCommand, RemotePlaystateCommand};
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon, spinner};
use crate::ui::theme::{
    self, colors, format_bytes, format_kbps, format_runtime_hm, hover_pill_layer, lerp_hsla, radii,
};
use crate::ui::transitions;

const SEEK_BAR_IDLE_H: f32 = 4.0;
const SEEK_BAR_HOVER_H: f32 = 6.0;
const IDLE_HUD_TIMEOUT_MS: u64 = 2600;
/// How long picture-in-picture's controls stay after the pointer last moved over it, where the
/// desktop doesn't say when the pointer is over a window (macOS, while it isn't the active one).
const PIP_POINTER_SHOW_MS: u64 = 2500;
const PAUSE_SHOWCASE_DELAY_MS: u64 = 2000;
/// The skip button stays up this long after the playhead enters a segment, then shows only with
/// the rest of the controls.
const SKIP_PROMPT_AUTO_HIDE_MS: u64 = 8000;
/// After a skip, the skipped segment's button stays down this long, so a stale position report from
/// before the seek landed can't flash it back up.
const SKIP_SUPPRESS_MS: u64 = 1200;
/// How long the "Intro skipped · Undo" notice stays up after an automatic skip.
const AUTO_SKIP_NOTICE_MS: u64 = 5000;
/// How long "Skip intros automatically?" waits for an answer. Unanswered, it asks again on a later
/// episode.
const SHOW_SKIP_QUESTION_MS: u64 = 12000;
/// How long the confirmation after answering "Always skip" stays up.
const SKIP_CONFIRM_MS: u64 = 3500;
/// Trickplay frames are requested at this width, Jellyfin's default.
const TRICKPLAY_TARGET_WIDTH: u32 = 320;
/// Decoded trickplay sheets kept for the playing item. A 10 × 10 sheet of 320-pixel frames is
/// about 17 MB, and each covers about 16 minutes at Jellyfin's default 10-second interval.
const TRICKPLAY_SHEETS_KEPT: usize = 3;
/// Width of the seek-bar preview frame, before the player's UI scale.
const TRICKPLAY_PREVIEW_W: f32 = 224.0;
/// The largest trickplay sheet decoded, in pixels per side.
const TRICKPLAY_MAX_SHEET_SIDE: u32 = 16_384;

/// The playing version's trickplay frames, and the sheets fetched so far.
struct Trickplay {
    server: Option<String>,
    item_id: String,
    source_id: Option<String>,
    session: JellyfinSession,
    info: TrickplayInfo,
    /// Decoded sheets, least recently used first.
    sheets: Vec<(u32, Arc<RenderImage>)>,
    /// Sheets being fetched.
    pending: HashSet<u32>,
    /// Sheets that could not be loaded. They are not requested again for this item.
    failed: HashSet<u32>,
}

impl Trickplay {
    fn is_for(&self, server: &Option<String>, item_id: &str, source_id: &Option<String>) -> bool {
        &self.server == server && self.item_id == item_id && &self.source_id == source_id
    }
}

/// After a manual intro skip: the offer to skip this show's intros automatically from now on.
#[derive(Clone)]
struct ShowSkipQuestion {
    series_id: String,
    series_name: String,
    asked_at: Instant,
}

#[derive(Clone)]
pub struct InbuiltPlaybackSession {
    pub player: Arc<InbuiltMpvPlayer>,
    pub item: MediaItem,
    pub syncplay_group: Option<SyncPlayGroupInfo>,
    pub syncplay_playlist_item_id: Option<String>,
    pub source_id: Option<String>,
    pub stream_url: String,
    pub stream_method_label: String,
    pub is_downloaded: bool,
    pub server_is_local: bool,
    pub title: String,
    pub reporter: crate::backend::jellyfin::PlaybackSessionReporter,
}

struct LiveReportThrottle {
    started_sent: bool,
    last_sent_at: Instant,
    last_paused: Option<bool>,
    last_pos_secs: f64,
}

impl LiveReportThrottle {
    fn new(initial_pos: f64) -> Self {
        Self {
            started_sent: false,
            last_sent_at: Instant::now(),
            last_paused: None,
            last_pos_secs: initial_pos,
        }
    }

    fn tick(
        &mut self,
        sess: &InbuiltPlaybackSession,
        snap: &PlayerSnapshot,
        app_state: &Entity<CrustyFinState>,
        cx: &mut App,
    ) {
        if !snap.file_loaded {
            return;
        }
        if !self.started_sent {
            self.started_sent = true;
            let start_pos = if snap.position_secs > 0.1 {
                snap.position_secs
            } else {
                sess.reporter.initial_position_secs()
            };
            sess.reporter.set_volume_state(snap.volume, snap.muted);
            sess.reporter.report_start(start_pos, snap.paused);
            self.last_sent_at = Instant::now();
            self.last_paused = Some(snap.paused);
            self.last_pos_secs = start_pos;
            return;
        }
        if snap.eof_reached {
            return;
        }
        let elapsed = self.last_sent_at.elapsed();
        let pause_changed = self.last_paused.map(|p| p != snap.paused).unwrap_or(false);
        let seek_jumped = (snap.position_secs - self.last_pos_secs).abs() >= 8.0
            && elapsed >= Duration::from_secs(1);

        if pause_changed || seek_jumped || elapsed >= Duration::from_secs(5) {
            let event_name = if pause_changed {
                if snap.paused { "pause" } else { "unpause" }
            } else {
                "timeupdate"
            };
            self.last_sent_at = Instant::now();
            self.last_paused = Some(snap.paused);
            self.last_pos_secs = snap.position_secs;
            sess.reporter.set_volume_state(snap.volume, snap.muted);
            let item_id = sess.item.id.clone();
            let server = sess.item.origin_server_id.as_deref().unwrap_or_default();
            let pos_round = snap.position_secs.round() as i64;
            app_state.update(cx, |state, _| {
                state.update_local_playback_position(server, &item_id, pos_round);
            });
            sess.reporter
                .report_progress(snap.position_secs, snap.paused, event_name);
        }
    }
}

fn merge_player_snapshot(
    view_snap: &PlayerSnapshot,
    sess: &InbuiltPlaybackSession,
) -> PlayerSnapshot {
    let mut live = sess.player.snapshot();
    if view_snap.eof_reached {
        live.eof_reached = true;
    }
    if live.duration_secs <= 0.0 && view_snap.duration_secs > 0.0 {
        live.duration_secs = view_snap.duration_secs;
    }
    live
}

pub struct InbuiltPlayerView {
    app_state: Entity<CrustyFinState>,
    focus_handle: FocusHandle,
    session: Option<InbuiltPlaybackSession>,
    current_frame: Option<Arc<RenderImage>>,
    last_frame_seq: u64,
    snapshot: PlayerSnapshot,
    viewport_px: Rc<Cell<(u32, u32)>>,
    seek_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging_seek: bool,
    dragging_volume: bool,
    /// The subtitle track `V` turned off, to turn back on.
    last_sub: Option<String>,
    /// A short message over the picture ("Subtitles off", "Volume 40%") and when it went up.
    message: Option<(SharedString, Instant)>,
    seek_hovered: bool,
    hover_seek_secs: Option<f64>,
    /// Preview frames for the seek bar, when the server generated trickplay for this version.
    trickplay: Option<Trickplay>,
    subtitles_menu_open: bool,
    audio_menu_open: bool,
    info_panel_open: bool,
    syncplay_menu_open: bool,
    syncplay_loading: bool,
    syncplay_action_pending: bool,
    syncplay_groups: Vec<SyncPlayGroupInfo>,
    syncplay_group: Option<SyncPlayGroupInfo>,
    syncplay_playlist_item_id: Option<String>,
    syncplay_last_buffering: Option<bool>,
    syncplay_ready_sent: bool,
    optimistic_syncplay_paused: Option<bool>,
    episodes_drawer_open: bool,
    season_dropdown_open: bool,
    seasons: Vec<SeasonItem>,
    drawer_season_id: Option<String>,
    episodes_by_season: HashMap<String, Vec<MediaItem>>,
    episodes_loading: bool,
    episodes_scroll: ScrollHandle,
    /// Skippable segments (intro, credits...) of the playing item, from `/MediaSegments`.
    segments: Vec<MediaSegment>,
    /// The segment the playhead is in and when it got there.
    skip_prompt: Option<(usize, Instant)>,
    /// A segment just skipped, and when.
    skip_suppressed: Option<(usize, Instant)>,
    /// Segments already skipped automatically for this item. Each is auto-skipped at most once.
    auto_skipped: Vec<usize>,
    /// The segment last skipped automatically and when, for the Undo notice.
    auto_skip_notice: Option<(usize, Instant)>,
    /// Playhead position at the previous poll; `None` until the file and its segments are loaded.
    prev_skip_pos: Option<f64>,
    show_skip_question: Option<ShowSkipQuestion>,
    /// The question was already put during this item; it is asked at most once per episode.
    show_skip_question_asked: bool,
    skip_confirm: Option<(String, Instant)>,
    /// "Up next" was cancelled for this item: no card, and no auto-play when it ends.
    up_next_dismissed: bool,
    /// Seasons being fetched in the background so the next episode is known before it's needed.
    prefetching_seasons: HashSet<String>,
    last_activity: Instant,
    /// The video was last paused (or played) from the keyboard or media keys: the controls then
    /// stay hidden while it is paused, as they do while it plays.
    quiet_pause: bool,
    /// The window's bounds and the pointer's place in it at the last pointer move (or the first
    /// frame), to tell the user moving the pointer from a move the window reports by itself.
    last_pointer: Option<(gpui::Bounds<Pixels>, gpui::Point<Pixels>)>,
    paused_since: Option<Instant>,
    pre_dblclick_paused: Option<bool>,
    transferred_to_pip: bool,
    is_closed: bool,
    session_token: u64,
    /// The `sub-pos` last sent, and to which player: subtitles move above the controls while
    /// they show.
    sub_pos_sent: Option<(usize, i64)>,
}

impl InbuiltPlayerView {
    pub fn open(
        app_state: Entity<CrustyFinState>,
        session: InbuiltPlaybackSession,
        cx: &mut Context<Self>,
    ) -> Self {
        let snapshot = session.player.snapshot();
        let syncplay_group = session.syncplay_group.clone();
        let syncplay_playlist_item_id = session.syncplay_playlist_item_id.clone();
        let focus_handle = cx.focus_handle();
        let initial_paused = if snapshot.paused {
            Some(Instant::now())
        } else {
            None
        };

        let mut view = Self {
            app_state,
            focus_handle,
            session: Some(session),
            current_frame: None,
            last_frame_seq: 0,
            snapshot,
            viewport_px: Rc::new(Cell::new((1280, 720))),
            seek_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            volume_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            dragging_seek: false,
            dragging_volume: false,
            last_sub: None,
            message: None,
            seek_hovered: false,
            hover_seek_secs: None,
            trickplay: None,
            subtitles_menu_open: false,
            audio_menu_open: false,
            info_panel_open: false,
            syncplay_menu_open: false,
            syncplay_loading: false,
            syncplay_action_pending: false,
            syncplay_groups: Vec::new(),
            syncplay_group,
            syncplay_playlist_item_id,
            syncplay_last_buffering: None,
            syncplay_ready_sent: false,
            optimistic_syncplay_paused: None,
            episodes_drawer_open: false,
            season_dropdown_open: false,
            seasons: Vec::new(),
            drawer_season_id: None,
            episodes_by_season: HashMap::new(),
            episodes_loading: false,
            episodes_scroll: ScrollHandle::new(),
            segments: Vec::new(),
            skip_prompt: None,
            skip_suppressed: None,
            auto_skipped: Vec::new(),
            auto_skip_notice: None,
            prev_skip_pos: None,
            show_skip_question: None,
            show_skip_question_asked: false,
            skip_confirm: None,
            up_next_dismissed: false,
            prefetching_seasons: HashSet::new(),
            last_activity: Instant::now(),
            quiet_pause: false,
            last_pointer: None,
            sub_pos_sent: None,
            paused_since: initial_paused,
            pre_dblclick_paused: None,
            transferred_to_pip: false,
            is_closed: false,
            session_token: 1,
        };

        view.start_poll_loop(true, cx);
        view
    }

    fn start_poll_loop(&mut self, load_drawer: bool, cx: &mut Context<Self>) {
        self.session_token = self.session_token.wrapping_add(1);
        let token = self.session_token;
        let initial_pos = self
            .session
            .as_ref()
            .map(|s| s.reporter.initial_position_secs())
            .unwrap_or(0.0);

        if let Some(sess) = self.session.as_ref() {
            let mut frames = sess.player.subscribe_frames();
            cx.spawn(async move |this, cx| {
                use futures::StreamExt;
                while frames.next().await.is_some() {
                    let alive = this
                        .update(cx, |this, cx| {
                            let alive = !this.is_closed
                                && !this.transferred_to_pip
                                && this.session_token == token;
                            if alive {
                                cx.notify();
                            }
                            alive
                        })
                        .unwrap_or(false);
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        }

        cx.spawn(async move |this, cx| {
            let mut ticks: u64 = 0;
            let mut throttle = LiveReportThrottle::new(initial_pos);
            let mut metadata_requested = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                ticks += 1;
                let mut should_stop = false;
                let updated = this.update(cx, |this, cx| {
                    if this.is_closed || this.transferred_to_pip || this.session_token != token {
                        should_stop = true;
                        return;
                    }
                    let Some(sess) = this.session.clone() else {
                        should_stop = true;
                        return;
                    };

                    let new_seq = sess.player.frame_seq();
                    let snap = sess.player.snapshot();
                    if this.optimistic_syncplay_paused == Some(snap.paused) {
                        this.optimistic_syncplay_paused = None;
                    }

                    if this.syncplay_group.is_some() && this.syncplay_playlist_item_id.is_some() {
                        if snap.buffering && this.syncplay_last_buffering != Some(true) {
                            if this.report_syncplay_status(
                                true,
                                snap.position_secs,
                                !snap.paused,
                                cx,
                            ) {
                                this.syncplay_last_buffering = Some(true);
                            }
                        } else if snap.file_loaded
                            && !snap.buffering
                            && this.syncplay_last_buffering != Some(false)
                        {
                            let initial_ready = !this.syncplay_ready_sent;
                            if initial_ready {
                                this.optimistic_syncplay_paused = Some(true);
                                sess.player.set_paused(true);
                            }
                            if this.report_syncplay_status(
                                false,
                                snap.position_secs,
                                !initial_ready && !snap.paused,
                                cx,
                            ) {
                                this.syncplay_last_buffering = Some(false);
                                this.syncplay_ready_sent = true;
                            }
                        }
                    }

                    // Give the stream first access to the server. This also works when
                    // returning from PiP with an already-loaded session.
                    if snap.file_loaded && !metadata_requested {
                        metadata_requested = true;
                        if load_drawer {
                            this.fetch_series_episodes_if_needed(cx);
                        }
                        this.fetch_media_segments(cx);
                        this.fetch_trickplay(cx);
                    }

                    if snap.paused {
                        if this.paused_since.is_none() {
                            this.paused_since = Some(Instant::now());
                        }
                    } else {
                        this.paused_since = None;
                    }

                    let pos_changed = (snap.position_secs - this.snapshot.position_secs).abs()
                        >= 0.2
                        || (snap.cache_end_secs - this.snapshot.cache_end_secs).abs() >= 0.4
                        || snap.paused != this.snapshot.paused
                        || snap.buffering != this.snapshot.buffering
                        || snap.file_loaded != this.snapshot.file_loaded
                        || snap.eof_reached != this.snapshot.eof_reached
                        || snap.tracks.len() != this.snapshot.tracks.len()
                        || snap.aid != this.snapshot.aid
                        || snap.sid != this.snapshot.sid
                        || snap.sub_visible != this.snapshot.sub_visible
                        || snap.muted != this.snapshot.muted
                        || (snap.volume - this.snapshot.volume).abs() >= 0.5;

                    this.snapshot = snap.clone();
                    let auto_skip = this.auto_skip_intros_enabled(cx);
                    let prompt_changed = this.refresh_skip_prompt(auto_skip, cx);
                    throttle.tick(&sess, &snap, &this.app_state, cx);

                    if snap.eof_reached {
                        if this.up_next_will_autoplay(cx) {
                            this.play_next_episode(None, cx);
                        } else {
                            this.close_player(None, cx);
                        }
                        should_stop = true;
                        return;
                    }
                    if this.maintain_up_next(cx) {
                        // The next episode started, with its own poll loop.
                        should_stop = true;
                        return;
                    }

                    if new_seq != this.last_frame_seq
                        || pos_changed
                        || prompt_changed
                        || ticks.is_multiple_of(5)
                    {
                        cx.notify();
                    }
                });
                // The view is gone (closed, or its window removed): nothing left to poll.
                if should_stop || updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Load the playing show's seasons (from every server holding it) and the playing season's
    /// episodes, for the episodes drawer and "Up next".
    fn fetch_series_episodes_if_needed(&mut self, cx: &mut Context<Self>) {
        let Some(sess_item) = self.session.as_ref().map(|s| s.item.clone()) else {
            return;
        };
        if sess_item.series_id.as_deref().is_none_or(str::is_empty) {
            return;
        }
        let (pool, series_origins, jf) = {
            let st = self.app_state.read(cx);
            (
                st.pool_view(),
                st.series_origins_for(&sess_item),
                st.jellyfin.clone(),
            )
        };
        let initial_season_id = sess_item
            .season_id
            .as_deref()
            .map(|id| SeasonItem::key_for(sess_item.origin_server_id.as_deref(), id));
        let initial_season_num = sess_item.season_number;

        self.episodes_loading = true;
        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                let seasons = pool.fetch_merged_seasons(&jf, &series_origins).await;
                let target = initial_season_id
                    .as_ref()
                    .and_then(|sid| seasons.iter().find(|s| s.contains_key(sid)))
                    .or_else(|| {
                        initial_season_num
                            .and_then(|sn| seasons.iter().find(|s| s.season_number == sn))
                    })
                    .or_else(|| seasons.first());
                let target_sid = target.map(SeasonItem::key);
                let eps = match target {
                    Some(season) => pool
                        .fetch_merged_episodes(
                            &jf,
                            &federation::season_origins(season),
                            &series_origins,
                        )
                        .await
                        .unwrap_or_default(),
                    None => Vec::new(),
                };
                anyhow::Ok((seasons, target_sid, eps))
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.episodes_loading = false;
                if let Ok((seasons, sid, eps)) = res {
                    this.seasons = seasons;
                    this.drawer_season_id = sid.clone();
                    if let Some(sid) = sid {
                        this.episodes_by_season.insert(sid, eps);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What fetching a season's episodes needs: the servers, every server's copy of the season
    /// and of the show.
    fn season_fetch_plan(
        &self,
        season_id: &str,
        cx: &App,
    ) -> Option<(
        crate::ui::app_state::PoolView,
        Vec<FederatedItemRef>,
        Vec<FederatedItemRef>,
    )> {
        let item = &self.session.as_ref()?.item;
        let st = self.app_state.read(cx);
        let season_origins = self
            .seasons
            .iter()
            .find(|s| s.key() == season_id)
            .map(federation::season_origins)?;
        Some((st.pool_view(), season_origins, st.series_origins_for(item)))
    }

    fn load_drawer_season(&mut self, season_id: String, cx: &mut Context<Self>) {
        self.drawer_season_id = Some(season_id.clone());
        self.season_dropdown_open = false;
        self.episodes_scroll.set_offset(point(px(0.), px(0.)));
        transitions::cancel_horizontal_scroll("ip-ep-scroll");

        if self.episodes_by_season.contains_key(&season_id) {
            cx.notify();
            return;
        }

        let Some((pool, season_origins, series_origins)) = self.season_fetch_plan(&season_id, cx)
        else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        self.episodes_loading = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                pool.fetch_merged_episodes(&jf, &season_origins, &series_origins)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.episodes_loading = false;
                if let Ok(list) = res {
                    this.episodes_by_season.insert(season_id, list);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn switch_to_episode(
        &mut self,
        ep: MediaItem,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.touch_activity();
        if let Some(cur) = self.session.as_ref()
            && ep.has_origin(cur.item.origin_server_id.as_deref(), &cur.item.id)
        {
            return;
        }

        // Stay on the version being watched (4K, 1080p, ...) if the next episode has it too.
        let same_version = self.session.as_ref().and_then(|cur| {
            let playing = cur
                .item
                .media_sources
                .as_deref()?
                .iter()
                .find(|s| Some(&s.id) == cur.source_id.as_ref())?;
            matching_source(playing, ep.media_sources.as_deref()?).map(|s| s.key())
        });
        if self.syncplay_group.is_some() {
            self.app_state.update(cx, |state, cx| {
                state.play_item(ep, same_version, None, None, true, cx);
            });
            return;
        }
        if let Some(download_id) = self
            .app_state
            .read(cx)
            .completed_download_id_for_item(&ep, same_version.as_ref())
        {
            self.app_state.update(cx, |state, cx| {
                state.play_download(&download_id, cx);
            });
            return;
        }
        let req_opt = self.app_state.read(cx).build_inbuilt_playback_request(
            &ep,
            same_version.as_ref(),
            None,
            None,
            true,
        );
        let Some((req, source_id, is_local, method_label, played, is_downloaded)) = req_opt else {
            self.app_state.update(cx, |s, cx| {
                s.show_toast(
                    tr("Cannot build playback request for selected episode"),
                    true,
                    cx,
                );
            });
            return;
        };

        let prev_sess = self.session.take();
        if let Some(ref prev) = prev_sess {
            let live_snap = merge_player_snapshot(&self.snapshot, prev);
            prev.player.shutdown();
            self.app_state.update(cx, |state, cx| {
                state.stop_inbuilt_session(prev, &live_snap, false, cx);
            });
        }
        let stream_url = req.stream_url.clone();
        let title = req.title.clone();
        let reporter = self.app_state.read(cx).create_playback_reporter(
            &played,
            source_id.clone(),
            req.start_seconds.unwrap_or(0) as f64,
        );

        match InbuiltMpvPlayer::start(req) {
            Ok(player) => {
                let next_sess = InbuiltPlaybackSession {
                    player: Arc::new(player),
                    item: played,
                    syncplay_group: self.syncplay_group.clone(),
                    syncplay_playlist_item_id: self.syncplay_playlist_item_id.clone(),
                    source_id,
                    stream_url,
                    stream_method_label: method_label,
                    is_downloaded,
                    server_is_local: is_local,
                    title,
                    reporter,
                };
                self.snapshot = next_sess.player.snapshot();
                self.session = Some(next_sess);
                self.last_frame_seq = 0;
                if let Some(prev_img) = self.current_frame.take() {
                    cx.drop_image(prev_img, window.as_deref_mut());
                }
                self.release_trickplay(window.as_deref_mut(), cx);
                self.paused_since = None;
                self.episodes_drawer_open = false;
                self.season_dropdown_open = false;
                self.reset_media_segments();
                self.start_poll_loop(false, cx);
                cx.notify();
            }
            Err(e) => {
                self.app_state.update(cx, |s, cx| {
                    s.show_toast(
                        trf(
                            "Failed switching episode: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&e)],
                        ),
                        true,
                        cx,
                    );
                });
                self.close_player(window, cx);
            }
        }
    }

    /// Load the playing item's skippable segments. Each new item starts with none, so a slow or
    /// failed request never leaves the previous episode's intro behind.
    fn reset_media_segments(&mut self) {
        self.segments.clear();
        self.skip_prompt = None;
        self.skip_suppressed = None;
        self.auto_skipped.clear();
        self.auto_skip_notice = None;
        self.prev_skip_pos = None;
        self.show_skip_question = None;
        self.show_skip_question_asked = false;
        self.skip_confirm = None;
        self.up_next_dismissed = false;
    }

    fn fetch_media_segments(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.session.as_ref().map(|s| s.item.clone()) else {
            return;
        };
        // Songs and Live TV channels have no intro or credits markers.
        if item
            .media_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("Audio") || t.eq_ignore_ascii_case("TvChannel"))
        {
            return;
        }
        let Some(jelly_sess) = self.app_state.read(cx).session_for_item(&item) else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let server = item.origin_server_id;
        let item_id = item.id;

        cx.spawn(async move |this, cx| {
            let req_id = item_id.clone();
            let res = crate::tokio_rt::run_tokio(async move {
                jf.fetch_media_segments(&jelly_sess.server_url, &req_id, &jelly_sess.token)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                let still_playing = this
                    .session
                    .as_ref()
                    .is_some_and(|s| s.item.id == item_id && s.item.origin_server_id == server);
                if !still_playing {
                    return;
                }
                match res {
                    Ok(segments) => {
                        this.segments = segments;
                        // Arriving segments count as a fresh start: an intro the playhead is
                        // already in (the file opened inside it) is fair game for auto-skip.
                        this.prev_skip_pos = None;
                        let auto_skip = this.auto_skip_intros_enabled(cx);
                        this.refresh_skip_prompt(auto_skip, cx);
                        cx.notify();
                    }
                    Err(e) => log::warn!("No media segments for {}: {:#}", item_id, e),
                }
            });
        })
        .detach();
    }

    /// Forget the trickplay frames and free their textures.
    fn release_trickplay(&mut self, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Some(tp) = self.trickplay.take() {
            for (_, sheet) in tp.sheets {
                cx.drop_image(sheet, window.as_deref_mut());
            }
        }
    }

    /// Ask the playing version's server whether it generated trickplay frames. Each item starts
    /// with none, so a slow reply never shows the previous episode's frames.
    fn fetch_trickplay(&mut self, cx: &mut Context<Self>) {
        self.release_trickplay(None, cx);
        let Some(sess) = self.session.as_ref() else {
            return;
        };
        // Songs and Live TV channels have no trickplay.
        if sess
            .item
            .media_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("Audio") || t.eq_ignore_ascii_case("TvChannel"))
        {
            return;
        }
        let Some(jelly_sess) = self.app_state.read(cx).session_for_item(&sess.item) else {
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let server = sess.item.origin_server_id.clone();
        let item_id = sess.item.id.clone();
        let source_id = sess.source_id.clone();

        cx.spawn(async move |this, cx| {
            let req = (jelly_sess.clone(), item_id.clone(), source_id.clone());
            let res = crate::tokio_rt::run_tokio(async move {
                let (s, item_id, source_id) = req;
                jf.fetch_trickplay_info(
                    &s.server_url,
                    &s.user_id,
                    &item_id,
                    source_id.as_deref(),
                    TRICKPLAY_TARGET_WIDTH,
                    &s.token,
                )
                .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                let still_playing = this.session.as_ref().is_some_and(|s| {
                    s.item.id == item_id
                        && s.item.origin_server_id == server
                        && s.source_id == source_id
                });
                if !still_playing || this.trickplay.is_some() {
                    return;
                }
                match res {
                    Ok(Some(info)) => {
                        this.trickplay = Some(Trickplay {
                            server,
                            item_id,
                            source_id,
                            session: jelly_sess,
                            info,
                            sheets: Vec::new(),
                            pending: HashSet::new(),
                            failed: HashSet::new(),
                        });
                        this.request_trickplay_sheet(cx);
                        cx.notify();
                    }
                    Ok(None) => {}
                    Err(e) => log::warn!("No trickplay for {}: {:#}", item_id, e),
                }
            });
        })
        .detach();
    }

    /// Fetch the sheet holding the frame under the pointer, unless it is loaded or on its way.
    fn request_trickplay_sheet(&mut self, cx: &mut Context<Self>) {
        let Some(secs) = self
            .hover_seek_secs
            .filter(|_| self.seek_hovered || self.dragging_seek)
        else {
            return;
        };
        let Some(tp) = self.trickplay.as_mut() else {
            return;
        };
        let Some(cell) = tp.info.cell_at(secs) else {
            return;
        };
        let sheet = cell.sheet;
        if let Some(pos) = tp.sheets.iter().position(|(i, _)| *i == sheet) {
            let used = tp.sheets.remove(pos);
            tp.sheets.push(used);
            return;
        }
        if tp.pending.contains(&sheet) || tp.failed.contains(&sheet) {
            return;
        }
        tp.pending.insert(sheet);
        let jf = self.app_state.read(cx).jellyfin.clone();
        let jelly_sess = tp.session.clone();
        let server = tp.server.clone();
        let item_id = tp.item_id.clone();
        let source_id = tp.source_id.clone();
        let width = tp.info.width;

        cx.spawn(async move |this, cx| {
            let req = (item_id.clone(), source_id.clone());
            let fetched = crate::tokio_rt::run_tokio(async move {
                let (item_id, source_id) = req;
                jf.fetch_trickplay_sheet(
                    &jelly_sess.server_url,
                    &item_id,
                    source_id.as_deref(),
                    width,
                    sheet,
                    &jelly_sess.token,
                )
                .await
            })
            .await;
            let decoded = match fetched {
                Ok(bytes) => {
                    cx.background_executor()
                        .spawn(async move { decode_trickplay_sheet(&bytes) })
                        .await
                }
                Err(e) => Err(e),
            };

            let _ = this.update(cx, |this, cx| {
                let Some(tp) = this
                    .trickplay
                    .as_mut()
                    .filter(|tp| tp.is_for(&server, &item_id, &source_id))
                else {
                    return;
                };
                tp.pending.remove(&sheet);
                match decoded {
                    Ok(image) => {
                        if tp.sheets.iter().any(|(i, _)| *i == sheet) {
                            return;
                        }
                        tp.sheets.push((sheet, image));
                        if tp.sheets.len() > TRICKPLAY_SHEETS_KEPT {
                            let (_, oldest) = tp.sheets.remove(0);
                            cx.drop_image(oldest, None);
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        log::warn!("Trickplay sheet {} of {} failed: {:#}", sheet, item_id, e);
                        tp.failed.insert(sheet);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// The trickplay frame for `secs`, and its sheet once loaded. `None` when there is no
    /// trickplay or that sheet failed.
    fn trickplay_preview(
        &self,
        secs: f64,
    ) -> Option<(TrickplayInfo, TrickplayCell, Option<Arc<RenderImage>>)> {
        let tp = self.trickplay.as_ref()?;
        let cell = tp.info.cell_at(secs)?;
        if tp.failed.contains(&cell.sheet) {
            return None;
        }
        let sheet = tp
            .sheets
            .iter()
            .find(|(i, _)| *i == cell.sheet)
            .map(|(_, s)| s.clone());
        Some((tp.info, cell, sheet))
    }

    /// Track which segment the playhead is in, skipping intros on entry when `auto_skip_intros`
    /// is on. Returns whether anything the player shows changed.
    fn refresh_skip_prompt(&mut self, auto_skip_intros: bool, cx: &mut Context<Self>) -> bool {
        let pos = self.snapshot.position_secs;
        let (active, prev_pos) = if self.snapshot.file_loaded {
            (
                active_skip_segment(&self.segments, pos),
                self.prev_skip_pos.replace(pos),
            )
        } else {
            self.prev_skip_pos = None;
            (None, None)
        };
        if let Some((idx, at)) = self.skip_suppressed
            && active != Some(idx)
            && at.elapsed() >= Duration::from_millis(SKIP_SUPPRESS_MS)
        {
            self.skip_suppressed = None;
        }
        let next = active.filter(|&i| self.skip_suppressed.map(|(s, _)| s) != Some(i));
        if next == self.skip_prompt.map(|(i, _)| i) {
            return false;
        }
        if let Some(idx) = next
            && auto_skip_intros
            && let Some(seg) = self.segments.get(idx).copied()
            && seg.kind == MediaSegmentKind::Intro
            && !self.auto_skipped.contains(&idx)
            && entered_by_playback(prev_pos, pos, seg.start_secs)
        {
            self.seek_to_position(seg.end_secs, cx);
            self.prev_skip_pos = Some(seg.end_secs);
            self.auto_skipped.push(idx);
            self.skip_prompt = None;
            self.skip_suppressed = Some((idx, Instant::now()));
            self.auto_skip_notice = Some((idx, Instant::now()));
            return true;
        }
        self.skip_prompt = next.map(|i| (i, Instant::now()));
        true
    }

    /// Go back to the start of the segment that was just skipped automatically. It is not skipped
    /// again; the Skip button is offered instead.
    fn undo_auto_skip(&mut self, cx: &mut Context<Self>) {
        let Some((idx, _)) = self.auto_skip_notice.take() else {
            return;
        };
        if let Some(seg) = self.segments.get(idx) {
            let position = seg.start_secs;
            self.seek_to_position(position, cx);
            self.skip_suppressed = None;
        }
        cx.notify();
    }

    /// Jump to the end of the segment the playhead is in. Returns false when there is none.
    fn skip_active_segment(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((idx, _)) = self.skip_prompt else {
            return false;
        };
        let Some(seg) = self.segments.get(idx) else {
            return false;
        };
        let kind = seg.kind;
        self.seek_to_position(seg.end_secs, cx);
        self.skip_prompt = None;
        self.skip_suppressed = Some((idx, Instant::now()));
        if kind == MediaSegmentKind::Intro {
            self.ask_about_show_auto_skip(cx);
        }
        cx.notify();
        true
    }

    /// Whether intros of the playing item skip on their own: its show's remembered answer, else the
    /// global setting.
    fn auto_skip_intros_enabled(&self, cx: &App) -> bool {
        let series_id = self
            .session
            .as_ref()
            .and_then(|s| s.item.series_id.as_deref());
        self.app_state
            .read(cx)
            .media_prefs
            .auto_skip_intros_for(series_id)
    }

    /// After a manual intro skip in a show nobody has answered for, offer to skip its intros
    /// automatically from now on.
    fn ask_about_show_auto_skip(&mut self, cx: &mut Context<Self>) {
        if self.show_skip_question_asked {
            return;
        }
        let Some(item) = self.session.as_ref().map(|s| &s.item) else {
            return;
        };
        let Some(series_id) = item.series_id.clone().filter(|s| !s.is_empty()) else {
            return;
        };
        if !self
            .app_state
            .read(cx)
            .media_prefs
            .should_offer_series_auto_skip(&series_id)
        {
            return;
        }
        let series_name = item
            .series_title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| tr("this show").to_string());
        self.show_skip_question_asked = true;
        self.skip_confirm = None;
        self.show_skip_question = Some(ShowSkipQuestion {
            series_id,
            series_name,
            asked_at: Instant::now(),
        });
    }

    /// Remember the answer to "Skip intros automatically?" for the show.
    /// The episode that follows the playing one, once its season (and, for a season's last
    /// episode, the next season) has loaded.
    fn next_episode(&self) -> Option<MediaItem> {
        let item = &self.session.as_ref()?.item;
        let season_id = self.current_season_id()?;
        let current = self.episodes_by_season.get(&season_id)?;
        let next_season = self
            .next_season_id(&season_id)
            .and_then(|id| self.episodes_by_season.get(&id))
            .map(Vec::as_slice);
        next_episode_after(
            item.origin_server_id.as_deref(),
            &item.id,
            current,
            next_season,
        )
        .cloned()
    }

    fn current_season_id(&self) -> Option<String> {
        let item = &self.session.as_ref()?.item;
        item.season_id
            .as_deref()
            .and_then(|id| {
                let key = SeasonItem::key_for(item.origin_server_id.as_deref(), id);
                self.seasons
                    .iter()
                    .find(|s| s.contains_key(&key))
                    .map(SeasonItem::key)
            })
            .or_else(|| {
                let sn = item.season_number?;
                self.seasons
                    .iter()
                    .find(|s| s.season_number == sn)
                    .map(SeasonItem::key)
            })
    }

    fn next_season_id(&self, season_id: &str) -> Option<String> {
        let pos = self.seasons.iter().position(|s| s.key() == season_id)?;
        self.seasons.get(pos + 1).map(SeasonItem::key)
    }

    fn auto_play_next_enabled(&self, cx: &App) -> bool {
        self.app_state.read(cx).media_prefs.auto_play_next
    }

    /// The "Up next" timing and episode for the playing item, unless it was cancelled.
    fn up_next_state(&self) -> Option<(UpNextWindow, MediaItem)> {
        if self.up_next_dismissed {
            return None;
        }
        let window = up_next_window(&self.segments, self.snapshot.duration_secs)?;
        Some((window, self.next_episode()?))
    }

    /// Whether the end of the playing item starts the next episode.
    fn up_next_will_autoplay(&self, cx: &App) -> bool {
        !self.up_next_dismissed && self.auto_play_next_enabled(cx) && self.next_episode().is_some()
    }

    /// Fetches the next season ahead of time when the playing episode ends its season, and starts
    /// the next episode when the credits countdown runs out. Returns whether it started it.
    fn maintain_up_next(&mut self, cx: &mut Context<Self>) -> bool {
        let (loaded, pos, duration) = (
            self.snapshot.file_loaded,
            self.snapshot.position_secs,
            self.snapshot.duration_secs,
        );
        if !loaded || duration <= 0.0 {
            return false;
        }
        if duration - pos < 180.0 {
            self.prefetch_next_season(cx);
        }
        let Some((window, _)) = self.up_next_state() else {
            return false;
        };
        // When the countdown ends with the file, the end-of-file handler starts the next one.
        let credits_countdown = window.autoplay_at_secs < duration - 0.5;
        if credits_countdown
            && pos >= window.autoplay_at_secs - 0.25
            && self.auto_play_next_enabled(cx)
        {
            self.play_next_episode(None, cx);
            return true;
        }
        false
    }

    fn prefetch_next_season(&mut self, cx: &mut Context<Self>) {
        let Some(season_id) = self.current_season_id() else {
            return;
        };
        let Some(next_id) = self.next_season_id(&season_id) else {
            return;
        };
        if self.episodes_by_season.contains_key(&next_id)
            || !self.prefetching_seasons.insert(next_id.clone())
        {
            return;
        }
        let Some((pool, season_origins, series_origins)) = self.season_fetch_plan(&next_id, cx)
        else {
            self.prefetching_seasons.remove(&next_id);
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                pool.fetch_merged_episodes(&jf, &season_origins, &series_origins)
                    .await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.prefetching_seasons.remove(&next_id);
                match res {
                    Ok(list) => {
                        this.episodes_by_season.entry(next_id).or_insert(list);
                        cx.notify();
                    }
                    Err(e) => log::warn!("Could not load the next season: {e:#}"),
                }
            });
        })
        .detach();
    }

    fn play_next_episode(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if let Some(next) = self.next_episode() {
            self.switch_to_episode(next, window, cx);
        }
    }

    /// The video playing here, for the system's media controls.
    pub fn media_session(&self) -> Option<&InbuiltPlaybackSession> {
        self.session.as_ref()
    }

    pub fn set_syncplay_group(&mut self, group: Option<SyncPlayGroupInfo>) {
        let changed = self.syncplay_group.as_ref().map(|g| &g.group_id)
            != group.as_ref().map(|g| &g.group_id);
        self.syncplay_group = group.clone();
        if let Some(session) = self.session.as_mut() {
            session.syncplay_group = group;
        }
        if changed {
            self.syncplay_playlist_item_id = None;
            if let Some(session) = self.session.as_mut() {
                session.syncplay_playlist_item_id = None;
            }
            self.syncplay_last_buffering = None;
            self.syncplay_ready_sent = false;
            self.optimistic_syncplay_paused = None;
        }
    }

    pub fn set_syncplay_playlist_item_id(&mut self, playlist_item_id: Option<String>) {
        if self.syncplay_playlist_item_id != playlist_item_id {
            self.syncplay_last_buffering = None;
            self.syncplay_ready_sent = false;
            self.optimistic_syncplay_paused = None;
        }
        self.syncplay_playlist_item_id = playlist_item_id.clone();
        if let Some(session) = self.session.as_mut() {
            session.syncplay_playlist_item_id = playlist_item_id;
        }
    }

    pub fn set_syncplay_expected_paused(&mut self, paused: bool) {
        self.optimistic_syncplay_paused = Some(paused);
    }

    /// Whether there is an episode to go on to, for the media controls' Next button.
    pub fn has_next_episode(&self) -> bool {
        self.next_episode().is_some()
    }

    /// Carries out a button from the system's media controls: a keyboard's media keys, the
    /// system's media panel, headphones, or a phone remote.
    pub fn media_command(
        &mut self,
        command: crate::ui::media_controls::MediaCommand,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::media_controls::MediaCommand;
        let Some(sess) = self.session.as_ref() else {
            return;
        };
        self.quiet_pause = true;
        match command {
            MediaCommand::Play => self.set_playback_paused(false, cx),
            MediaCommand::Pause => self.set_playback_paused(true, cx),
            MediaCommand::PlayPause => self.toggle_playback(cx),
            MediaCommand::Previous => self.seek_to_position(0.0, cx),
            MediaCommand::SeekTo(secs) => self.seek_to_position(secs, cx),
            MediaCommand::SetVolume(percent) => {
                crate::ui::media_controls::set_video_volume(&sess.player, percent)
            }
            MediaCommand::Next => self.play_next_episode(None, cx),
            MediaCommand::Stop => {
                if self.syncplay_group.is_some() {
                    self.send_syncplay_command("Stop", None, cx);
                } else {
                    self.close_player(None, cx);
                }
            }
            // The media controls bring the window up themselves.
            MediaCommand::Raise => {}
        }
        cx.notify();
    }

    fn answer_show_auto_skip(&mut self, always: bool, cx: &mut Context<Self>) {
        let Some(q) = self.show_skip_question.take() else {
            return;
        };
        if always {
            self.skip_confirm = Some((
                trf("{} intros will skip automatically", &[&q.series_name]),
                Instant::now(),
            ));
        }
        self.app_state.update(cx, |s, cx| {
            s.media_prefs.series_intro_choices.insert(
                q.series_id,
                crate::backend::models::SeriesIntroChoice {
                    series_name: q.series_name,
                    auto_skip: always,
                },
            );
            s.save_media_prefs();
            cx.notify();
        });
        cx.notify();
    }

    /// Keeps subtitles clear of the seek bar and transport row while they show (issue #1).
    fn sync_subtitle_position(&mut self, hud_visible: bool, viewport_h: f32) {
        let Some(sess) = self.session.as_ref() else {
            return;
        };
        let seek = self.seek_bar_bounds.get();
        let pos = if hud_visible && seek.size.height > px(0.) {
            subtitle_pos_above(viewport_h, f32::from(seek.origin.y))
        } else {
            100
        };
        let sent = (Arc::as_ptr(&sess.player) as usize, pos);
        if self.sub_pos_sent != Some(sent) {
            self.sub_pos_sent = Some(sent);
            sess.player.set_subtitle_position(pos);
        }
    }

    fn has_popover_open(&self) -> bool {
        self.subtitles_menu_open
            || self.audio_menu_open
            || self.info_panel_open
            || self.syncplay_menu_open
            || self.episodes_drawer_open
    }

    fn syncplay_account(
        &self,
        cx: &App,
    ) -> Option<(
        Arc<crate::backend::jellyfin::JellyfinService>,
        crate::backend::models::JellyfinSession,
    )> {
        let session = self.session.as_ref()?;
        let state = self.app_state.read(cx);
        Some((
            state.jellyfin.clone(),
            state.session_for_item(&session.item)?,
        ))
    }

    fn refresh_syncplay_groups(&mut self, cx: &mut Context<Self>) {
        let Some((jellyfin, account)) = self.syncplay_account(cx) else {
            return;
        };
        self.syncplay_loading = true;
        let server_url = account.server_url;
        let token = account.token;
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin.syncplay_groups(&server_url, &token).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.syncplay_loading = false;
                match result {
                    Ok(groups) => this.syncplay_groups = groups,
                    Err(error) => this.show_syncplay_error(&error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_syncplay_group(&mut self, cx: &mut Context<Self>) {
        if self.syncplay_action_pending || self.syncplay_group.is_some() {
            return;
        }
        let Some((jellyfin, account)) = self.syncplay_account(cx) else {
            return;
        };
        let item_id = self
            .session
            .as_ref()
            .map(|session| session.item.id.clone())
            .unwrap_or_default();
        if item_id.is_empty() {
            return;
        }
        let group_name = format!("{}'s Watch Party", account.username);
        let server_url = account.server_url;
        let token = account.token;
        let position_ticks = (self.snapshot.position_secs.max(0.0) * 10_000_000.0) as i64;
        let was_paused = self
            .session
            .as_ref()
            .is_none_or(|session| session.player.snapshot().paused);
        self.syncplay_loading = true;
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
            let group = this.update(cx, |this, cx| match created {
                Ok(group) => {
                    this.syncplay_group = Some(group.clone());
                    this.syncplay_last_buffering = None;
                    this.syncplay_ready_sent = false;
                    if let Some(session) = this.session.as_mut() {
                        session.syncplay_group = Some(group.clone());
                    }
                    if let Some(session) = this.session.as_ref() {
                        session.player.set_paused(true);
                    }
                    let state_entity = this.app_state.clone();
                    let group_for_state = group.clone();
                    state_entity.update(cx, |state, cx| {
                        state.set_syncplay_group(Some(group_for_state), cx);
                        cx.notify();
                    });
                    Some(group)
                }
                Err(error) => {
                    this.syncplay_loading = false;
                    this.syncplay_action_pending = false;
                    this.show_syncplay_error(&error, cx);
                    None
                }
            });
            let Ok(Some(group)) = group else {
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
                        position_ticks,
                        &queue_token,
                    )
                    .await
            })
            .await;
            if let Err(error) = setup {
                let _ = crate::tokio_rt::run_tokio(async move {
                    jellyfin.syncplay_leave_group(&server_url, &token).await
                })
                .await;
                let _ = this.update(cx, |this, cx| {
                    this.syncplay_group = None;
                    this.syncplay_loading = false;
                    this.syncplay_action_pending = false;
                    this.syncplay_last_buffering = None;
                    this.syncplay_ready_sent = false;
                    if let Some(session) = this.session.as_mut() {
                        session.syncplay_group = None;
                        session.player.set_paused(was_paused);
                    }
                    let state_entity = this.app_state.clone();
                    state_entity.update(cx, |state, cx| {
                        state.set_syncplay_group(None, cx);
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
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.syncplay_loading = false;
                    this.syncplay_action_pending = false;
                    this.syncplay_menu_open = true;
                    this.syncplay_group = Some(group);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn join_syncplay_group(&mut self, group: SyncPlayGroupInfo, cx: &mut Context<Self>) {
        if self.syncplay_action_pending {
            return;
        }
        let Some((jellyfin, account)) = self.syncplay_account(cx) else {
            return;
        };
        let previous_group = self.syncplay_group.clone();
        self.syncplay_loading = true;
        self.syncplay_action_pending = true;
        self.set_syncplay_group(Some(group.clone()));
        self.app_state.update(cx, |state, cx| {
            state.set_syncplay_group(Some(group.clone()), cx);
            cx.notify();
        });
        let server_url = account.server_url;
        let token = account.token;
        let group_to_join = group.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin
                    .syncplay_join_group(&server_url, &group_to_join.group_id, &token)
                    .await?;
                let groups = jellyfin.syncplay_groups(&server_url, &token).await;
                Ok::<_, anyhow::Error>(groups)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.syncplay_loading = false;
                this.syncplay_action_pending = false;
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
                        this.syncplay_groups = groups_result.unwrap_or_default();
                        this.set_syncplay_group(Some(joined_group.clone()));
                        let state_entity = this.app_state.clone();
                        state_entity.update(cx, |state, cx| {
                            state.set_syncplay_group(Some(joined_group), cx);
                            cx.notify();
                        });
                    }
                    Err(error) => {
                        this.set_syncplay_group(previous_group.clone());
                        let state_entity = this.app_state.clone();
                        state_entity.update(cx, |state, cx| {
                            state.set_syncplay_group(previous_group.clone(), cx);
                            cx.notify();
                        });
                        this.show_syncplay_error(&error, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn leave_syncplay_group(&mut self, cx: &mut Context<Self>) {
        if self.syncplay_action_pending {
            return;
        }
        let Some((jellyfin, account)) = self.syncplay_account(cx) else {
            return;
        };
        let server_url = account.server_url;
        let token = account.token;
        self.syncplay_loading = true;
        self.syncplay_action_pending = true;
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                jellyfin.syncplay_leave_group(&server_url, &token).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.syncplay_loading = false;
                this.syncplay_action_pending = false;
                match result {
                    Ok(()) => {
                        this.syncplay_group = None;
                        if let Some(session) = this.session.as_mut() {
                            session.syncplay_group = None;
                        }
                        let state_entity = this.app_state.clone();
                        state_entity.update(cx, |state, cx| {
                            state.syncplay_group = None;
                            cx.notify();
                        });
                    }
                    Err(error) => this.show_syncplay_error(&error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_syncplay_error(&self, error: &anyhow::Error, cx: &mut Context<Self>) {
        self.app_state.update(cx, |state, cx| {
            state.show_toast(
                trf(
                    "SyncPlay failed: {}",
                    &[&crate::backend::jellyfin::user_facing_error(error)],
                ),
                true,
                cx,
            );
        });
    }

    fn report_syncplay_status(
        &self,
        buffering: bool,
        position_secs: f64,
        is_playing: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(playlist_item_id) = self.syncplay_playlist_item_id.clone() else {
            return false;
        };
        let Some(item) = self.session.as_ref().map(|session| session.item.clone()) else {
            return false;
        };
        self.app_state.update(cx, |state, cx| {
            state.report_syncplay_status_for_item(
                &item,
                &playlist_item_id,
                buffering,
                position_secs,
                is_playing,
                cx,
            )
        })
    }

    fn send_syncplay_command(
        &self,
        command: &'static str,
        position_secs: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.session.as_ref().map(|session| session.item.clone()) else {
            return;
        };
        self.app_state.update(cx, |state, cx| {
            state.send_syncplay_command_for_item(&item, command, position_secs, cx);
        });
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if self.syncplay_group.is_some() {
            let paused = self
                .optimistic_syncplay_paused
                .or_else(|| {
                    self.session
                        .as_ref()
                        .map(|session| session.player.snapshot().paused)
                })
                .unwrap_or(self.snapshot.paused);
            self.set_playback_paused(!paused, cx);
        } else if let Some(session) = self.session.as_ref() {
            session.player.toggle_pause();
        }
    }

    fn set_playback_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if self.syncplay_group.is_some() {
            self.send_syncplay_command(if paused { "Pause" } else { "Unpause" }, None, cx);
            return;
        }
        if let Some(session) = self.session.as_ref() {
            session.player.set_paused(paused);
        }
    }

    fn seek_to_position(&mut self, position_secs: f64, cx: &mut Context<Self>) {
        if self.syncplay_group.is_some() {
            self.send_syncplay_command("Seek", Some(position_secs), cx);
            return;
        }
        if let Some(session) = self.session.as_ref() {
            session.player.seek_absolute(position_secs);
        }
    }

    /// Whether the controls are showing: while paused (unless from the keyboard) or in use, and
    /// for a while after the pointer last moved. Keys never bring them up. The app-drawn title
    /// bar, where there is one, follows them.
    pub fn hud_visible(&self) -> bool {
        (self.snapshot.paused && !self.quiet_pause)
            || self.has_popover_open()
            || self.dragging_seek
            || self.dragging_volume
            || self.last_activity.elapsed() < Duration::from_millis(IDLE_HUD_TIMEOUT_MS)
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    pub fn enter_pip_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_closed || self.transferred_to_pip {
            return;
        }
        let Some(sess) = self.session.take() else {
            return;
        };
        // The small window has no room to lift subtitles over its controls.
        sess.player.set_subtitle_position(100);
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.transferred_to_pip = true;
        self.is_closed = true;
        if let Some(img) = self.current_frame.take() {
            cx.drop_image(img, Some(window));
        }
        self.release_trickplay(Some(&mut *window), cx);

        let state_entity = self.app_state.clone();
        let main_handle = window.window_handle();
        let target_display_id = window.display(cx).map(|d| d.id());
        #[cfg(target_os = "windows")]
        let main_hwnd_raw: Option<isize> =
            raw_window_handle::HasWindowHandle::window_handle(window)
                .ok()
                .and_then(|h| match h.as_raw() {
                    raw_window_handle::RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
                    _ => None,
                });
        #[cfg(not(target_os = "windows"))]
        let main_hwnd_raw: Option<isize> = None;

        self.app_state.update(cx, |state, cx| {
            state.active_inbuilt_player = None;
            state.main_window_handle = Some(main_handle);
            cx.notify();
        });

        window.defer(cx, move |_win, app| {
            if let Err(err) = open_pip_window(
                state_entity.clone(),
                sess.clone(),
                main_handle,
                target_display_id,
                main_hwnd_raw,
                app,
            ) {
                state_entity.update(app, |s, cx| {
                    s.show_toast(
                        trf(
                            "Failed opening PiP: {}",
                            &[&crate::backend::jellyfin::user_facing_error(&err)],
                        ),
                        true,
                        cx,
                    );
                    s.activate_inbuilt_session(sess, cx);
                });
            }
        });
    }

    /// Closes and shuts down the player when called synchronously from inside
    /// `CrustyFinState` so we never re-entrantly lease `app_state`. Returns any
    /// stopped session + live snapshot for `CrustyFinState` to report directly.
    pub fn close_from_state(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(InbuiltPlaybackSession, PlayerSnapshot)> {
        if self.is_closed {
            return None;
        }
        self.is_closed = true;
        let stopped = if !self.transferred_to_pip {
            self.session.take().map(|sess| {
                let live_snap = merge_player_snapshot(&self.snapshot, &sess);
                sess.player.shutdown();
                (sess, live_snap)
            })
        } else {
            None
        };
        if let Some(img) = self.current_frame.take() {
            cx.drop_image(img, None);
        }
        self.release_trickplay(None, cx);
        cx.notify();
        stopped
    }

    pub fn apply_remote_playstate(
        &mut self,
        command: RemotePlaystateCommand,
        seek_position_ticks: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.session.is_none() {
            return;
        }
        self.touch_activity();
        match command {
            RemotePlaystateCommand::Pause => self.set_playback_paused(true, cx),
            RemotePlaystateCommand::Unpause => self.set_playback_paused(false, cx),
            RemotePlaystateCommand::PlayPause => self.toggle_playback(cx),
            RemotePlaystateCommand::Seek => {
                if let Some(ticks) = seek_position_ticks {
                    self.seek_to_position(ticks as f64 / 10_000_000.0, cx);
                }
            }
            RemotePlaystateCommand::Rewind => {
                self.seek_to_position(self.snapshot.position_secs - 10.0, cx)
            }
            RemotePlaystateCommand::FastForward => {
                self.seek_to_position(self.snapshot.position_secs + 30.0, cx)
            }
            RemotePlaystateCommand::PreviousTrack => self.seek_to_position(0.0, cx),
            RemotePlaystateCommand::NextTrack => self.play_next_episode(None, cx),
            RemotePlaystateCommand::Stop => return,
        }
        cx.notify();
    }

    pub fn apply_remote_general_command(
        &mut self,
        command: RemoteGeneralCommand,
        cx: &mut Context<Self>,
    ) {
        let Some(player) = self.session.as_ref().map(|session| session.player.clone()) else {
            return;
        };
        self.touch_activity();
        match command {
            RemoteGeneralCommand::SetVolume(volume) => player.set_volume(volume),
            RemoteGeneralCommand::Mute(muted) => player.set_muted(muted),
            RemoteGeneralCommand::ToggleMute => player.toggle_mute(),
            RemoteGeneralCommand::SetSubtitleStreamIndex(index) => {
                if index < 0 {
                    player.set_subtitles_visible(false);
                } else if let Some(sess) = self.session.as_ref() {
                    let tracks = sess
                        .item
                        .media_sources
                        .as_ref()
                        .and_then(|sources| {
                            sess.source_id
                                .as_deref()
                                .and_then(|id| sources.iter().find(|source| source.id == id))
                        })
                        .map(|source| source.media_streams.as_slice())
                        .or(sess.item.media_streams.as_deref())
                        .unwrap_or(&[]);
                    let embedded: Vec<_> = tracks
                        .iter()
                        .filter(|track| {
                            track.stream_type.eq_ignore_ascii_case("Subtitle") && !track.is_external
                        })
                        .collect();
                    let external: Vec<_> = tracks
                        .iter()
                        .filter(|track| {
                            track.stream_type.eq_ignore_ascii_case("Subtitle") && track.is_external
                        })
                        .collect();
                    if let Some((track, mpv_id)) = tracks
                        .iter()
                        .find(|track| {
                            track.stream_type.eq_ignore_ascii_case("Subtitle")
                                && track.index == index
                        })
                        .map(|track| {
                            let id = if track.is_external {
                                embedded.len()
                                    + external
                                        .iter()
                                        .position(|candidate| candidate.index == track.index)
                                        .unwrap_or_default()
                                    + 1
                            } else {
                                embedded
                                    .iter()
                                    .position(|candidate| candidate.index == track.index)
                                    .unwrap_or_default()
                                    + 1
                            };
                            (track, id)
                        })
                    {
                        let _ = track;
                        player.set_subtitle_track(&mpv_id.to_string());
                        player.set_subtitles_visible(true);
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn close_player(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.is_closed {
            return;
        }
        self.is_closed = true;
        let stopped_sess = if !self.transferred_to_pip {
            self.session.take().map(|sess| {
                let live_snap = merge_player_snapshot(&self.snapshot, &sess);
                if let (Some(group), Some(playlist_item_id)) = (
                    self.syncplay_group.as_ref(),
                    self.syncplay_playlist_item_id.as_deref(),
                ) {
                    let group_id = group.group_id.clone();
                    let item = sess.item.clone();
                    let playlist_item_id = playlist_item_id.to_string();
                    let position_secs = live_snap.position_secs;
                    let is_playing = !live_snap.paused;
                    log::info!(
                        "[SyncPlay] local player closed while staying in group_id={} playlist_item_id={}",
                        group_id,
                        playlist_item_id
                    );
                    self.app_state.update(cx, |state, cx| {
                        state.report_syncplay_status_for_item(
                            &item,
                            &playlist_item_id,
                            true,
                            position_secs,
                            is_playing,
                            cx,
                        );
                    });
                }
                sess.player.shutdown();
                (sess, live_snap)
            })
        } else {
            None
        };
        if let Some(window) = window {
            if let Some(img) = self.current_frame.take() {
                cx.drop_image(img, Some(window));
            }
            self.release_trickplay(Some(&mut *window), cx);
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        } else {
            if let Some(img) = self.current_frame.take() {
                cx.drop_image(img, None);
            }
            self.release_trickplay(None, cx);
            cx.defer(|app| {
                for handle in app.windows() {
                    let _ = handle.update(app, |_, win, _| {
                        if win.is_fullscreen() {
                            win.toggle_fullscreen();
                        }
                    });
                }
            });
        }
        self.app_state.update(cx, |state, cx| {
            state.active_inbuilt_player = None;
            if let Some((sess, live_snap)) = stopped_sess {
                state.stop_inbuilt_session(&sess, &live_snap, true, cx);
            }
            cx.notify();
        });
    }

    /// The pointer or a click was used: bring the controls up for a while.
    fn touch_activity(&mut self) {
        self.last_activity = Instant::now();
        self.quiet_pause = false;
    }

    fn close_all_popups(&mut self) {
        self.subtitles_menu_open = false;
        self.audio_menu_open = false;
        self.info_panel_open = false;
        self.syncplay_menu_open = false;
        self.season_dropdown_open = false;
    }

    fn pull_pending_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sess) = self.session.as_ref() {
            pull_frame_for_session(
                sess,
                &self.viewport_px,
                &mut self.last_frame_seq,
                &mut self.current_frame,
                window,
                cx,
            );
        }
    }

    fn seek_at_mouse_x(&mut self, mouse_x: Pixels) {
        let bounds = self.seek_bar_bounds.get();
        let w = f32::from(bounds.size.width);
        if w <= 1.0 {
            return;
        }
        let rel = ((f32::from(mouse_x - bounds.origin.x)) / w).clamp(0.0, 1.0) as f64;
        let dur = self.snapshot.duration_secs.max(0.0);
        if dur > 0.1 {
            let target = rel * dur;
            if self.syncplay_group.is_some() {
                self.snapshot.position_secs = target;
            } else if let Some(sess) = self.session.as_ref() {
                sess.player.seek_absolute(target);
            }
        }
    }

    fn hover_time_at_mouse_x(&self, mouse_x: Pixels) -> Option<f64> {
        let bounds = self.seek_bar_bounds.get();
        let w = f32::from(bounds.size.width);
        let dur = self.snapshot.duration_secs;
        if w <= 1.0 || dur <= 0.1 {
            return None;
        }
        let rel = ((f32::from(mouse_x - bounds.origin.x)) / w).clamp(0.0, 1.0) as f64;
        Some(rel * dur)
    }

    fn volume_at_mouse_x(&mut self, mouse_x: Pixels) {
        let bounds = self.volume_bar_bounds.get();
        let w = f32::from(bounds.size.width);
        if w <= 1.0 {
            return;
        }
        let rel = ((f32::from(mouse_x - bounds.origin.x)) / w).clamp(0.0, 1.0) as f64;
        if let Some(sess) = self.session.as_ref() {
            if rel > 0.0 && self.snapshot.muted {
                sess.player.set_muted(false);
            }
            sess.player.set_volume(rel * 100.0);
        }
    }

    pub fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing a menu leaves the controls up a moment; leaving fullscreen doesn't bring them up.
        if self.season_dropdown_open
            || self.subtitles_menu_open
            || self.audio_menu_open
            || self.info_panel_open
        {
            self.touch_activity();
            self.close_all_popups();
            cx.notify();
        } else if self.episodes_drawer_open {
            self.touch_activity();
            self.episodes_drawer_open = false;
            cx.notify();
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        } else {
            self.close_player(Some(window), cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A dialog over the player (Settings, say) keeps its keys; the player keeps focus behind it.
        if self.app_state.read(cx).active_modal.is_some() {
            return;
        }
        // Keys work the player without bringing up its controls.
        let sub_lang = self
            .app_state
            .read(cx)
            .media_prefs
            .preferred_subtitle_language
            .clone();
        if let Some(player) = self.session.as_ref().map(|session| session.player.clone()) {
            let said = if self.syncplay_group.is_some() {
                match PlaybackKey::of(&event.keystroke) {
                    Some(PlaybackKey::PlayPause) => {
                        self.toggle_playback(cx);
                        Some(None)
                    }
                    Some(PlaybackKey::Seek(delta)) => {
                        self.seek_to_position(self.snapshot.position_secs + delta, cx);
                        Some(Some(seek_message(delta)))
                    }
                    Some(PlaybackKey::JumpToTenth(tenth)) => {
                        let duration = self.snapshot.duration_secs;
                        (duration > 0.0).then(|| {
                            let position = duration * f64::from(tenth) / 10.0;
                            self.seek_to_position(position, cx);
                            Some(format!(
                                "{} / {}",
                                crate::ui::theme::format_duration_colon(position as i64),
                                crate::ui::theme::format_duration_colon(duration as i64)
                            ))
                        })
                    }
                    Some(_) => {
                        playback_key(&player, &event.keystroke, &mut self.last_sub, &sub_lang)
                    }
                    None => None,
                }
            } else {
                playback_key(&player, &event.keystroke, &mut self.last_sub, &sub_lang)
            };
            if let Some(said) = said {
                self.quiet_pause = true;
                if let Some(text) = said {
                    self.flash(text, cx);
                }
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        let key = event.keystroke.key.as_str();
        match key {
            "i" => {
                self.info_panel_open = !self.info_panel_open;
                if self.info_panel_open {
                    self.subtitles_menu_open = false;
                    self.audio_menu_open = false;
                    self.episodes_drawer_open = false;
                    self.season_dropdown_open = false;
                }
                cx.notify();
                cx.stop_propagation();
            }
            "c" => {
                self.subtitles_menu_open = !self.subtitles_menu_open;
                if self.subtitles_menu_open {
                    self.audio_menu_open = false;
                    self.info_panel_open = false;
                    self.episodes_drawer_open = false;
                    self.season_dropdown_open = false;
                }
                cx.notify();
                cx.stop_propagation();
            }
            "e" => {
                if self.has_series_episodes() {
                    self.episodes_drawer_open = !self.episodes_drawer_open;
                    self.season_dropdown_open = false;
                    if self.episodes_drawer_open {
                        self.subtitles_menu_open = false;
                        self.audio_menu_open = false;
                        self.info_panel_open = false;
                    }
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "p" => {
                self.enter_pip_mode(window, cx);
                cx.stop_propagation();
            }
            "s" => {
                if self.skip_active_segment(cx) {
                    cx.stop_propagation();
                }
            }
            "n" => {
                if self.next_episode().is_some() {
                    self.play_next_episode(Some(window), cx);
                    cx.stop_propagation();
                }
            }
            "f" | "f11" => {
                window.toggle_fullscreen();
                cx.stop_propagation();
            }
            "escape" => {
                self.handle_escape(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// Keys that reached the app's root while this player is open: its own focus went elsewhere
    /// (a menu that took it closed, or the window came back from picture-in-picture).
    pub fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        self.on_key_down(event, window, cx);
    }

    /// Shows `text` over the picture for a moment.
    fn flash(&mut self, text: String, cx: &mut Context<Self>) {
        self.message = Some((text.into(), Instant::now()));
        clear_message_later(cx);
    }

    /// Turns the volume for a scroll over the volume controls.
    fn scroll_volume(&mut self, ev: &gpui::ScrollWheelEvent, cx: &mut Context<Self>) {
        self.touch_activity();
        let step = super::music_player_bar::volume_scroll_step(ev.delta);
        if step != 0.0
            && let Some(sess) = self.session.as_ref()
        {
            let text = change_volume(&sess.player, step);
            self.flash(text, cx);
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn has_series_episodes(&self) -> bool {
        self.session
            .as_ref()
            .map(|s| s.item.series_id.is_some())
            .unwrap_or(false)
            || !self.seasons.is_empty()
    }

    fn update_sub_style(
        &mut self,
        mutate: impl FnOnce(&mut SubtitleStyleSettings),
        cx: &mut Context<Self>,
    ) {
        let mut style = self.app_state.read(cx).subtitle_settings;
        mutate(&mut style);
        self.app_state.update(cx, |s, cx| {
            s.update_subtitle_settings(style, cx);
        });
        if let Some(sess) = self.session.as_ref() {
            sess.player.apply_subtitle_style(style);
        }
        cx.notify();
    }
}

impl Focusable for InbuiltPlayerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for InbuiltPlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::perf::span(crate::perf::Span::Player);
        if !self.focus_handle.is_focused(window) && self.app_state.read(cx).active_modal.is_none() {
            self.focus_handle.focus(window);
        }

        if self.last_pointer.is_none() {
            self.last_pointer = Some((window.bounds(), window.mouse_position()));
        }
        if let Some(sess) = self.session.as_ref() {
            sess.player.set_stats_enabled(self.info_panel_open);
        }
        self.pull_pending_frame(window, cx);

        // New video frames redraw this view through the player's frame stream (start_poll_loop).
        let snap = self.snapshot.clone();
        let has_popover_open = self.has_popover_open();
        let hud_visible = self.hud_visible();
        self.sync_subtitle_position(hud_visible, f32::from(window.viewport_size().height));

        let show_pause_showcase = snap.paused
            && self
                .paused_since
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(PAUSE_SHOWCASE_DELAY_MS))
            && self.last_activity.elapsed() >= Duration::from_millis(PAUSE_SHOWCASE_DELAY_MS)
            && !has_popover_open
            && !self.dragging_seek
            && !snap.buffering
            && snap.error.is_none();

        let (progress_frac, cached_frac) = compute_seek_fractions(
            snap.position_secs,
            snap.cache_end_secs,
            snap.cache_duration_secs,
            snap.duration_secs,
        );
        let vol_frac = if snap.muted {
            0.0
        } else {
            (snap.volume / 100.0).clamp(0.0, 1.0) as f32
        };
        let finish_time =
            remaining_media_seconds(snap.position_secs, snap.duration_secs, snap.speed)
                .map(theme::format_end_time);

        let is_fullscreen = window.is_fullscreen();
        let vp = window.viewport_size();
        let (sub_style, active_session, mpv_cfg_cache_mb, home_prefs) = {
            let s = self.app_state.read(cx);
            (
                s.subtitle_settings,
                self.session
                    .as_ref()
                    .and_then(|p| s.session_for_item(&p.item)),
                s.mpv_settings.cache_size.clone(),
                s.home_prefs.clone(),
            )
        };
        let metrics = theme::DisplayMetrics::compute_for(
            f32::from(vp.width),
            f32::from(vp.height),
            &home_prefs,
        );
        let session_info = self.session.clone();

        let (top_title, top_subtitle) = session_info
            .as_ref()
            .map(|s| format_top_header_titles(&s.item, &s.title))
            .unwrap_or_else(|| (snap.title.clone(), None));

        let can_show_episodes = self.has_series_episodes();
        let seek_track_h = if self.seek_hovered || self.dragging_seek {
            metrics.s(7.5)
        } else {
            metrics.s(5.0)
        };
        let btn_sz = metrics.s(42.0);
        let top_btn_sz = metrics.s(42.0);
        let hud_pad_x = metrics.s(28.0);

        // "Up next" over the credits (or the last seconds). It takes the bottom-right spot, and
        // its Play now replaces Skip Credits there.
        let has_next_episode = self.next_episode().is_some();
        let auto_play_next = self.auto_play_next_enabled(cx);
        let up_next = self
            .up_next_state()
            .filter(|(w, _)| {
                snap.file_loaded
                    && !snap.eof_reached
                    && snap.position_secs >= w.show_at_secs
                    && !has_popover_open
                    && !show_pause_showcase
                    && snap.error.is_none()
            })
            .map(|(w, next)| {
                let secs_left = auto_play_next
                    .then(|| (w.autoplay_at_secs - snap.position_secs).max(0.0).ceil() as u32);
                (next, secs_left)
            });

        // Skip Intro / Credits / Recap: shown for the first seconds of a segment, then with the
        // controls. Kept clear of popovers and the pause showcase it would cover.
        let skip_label = self
            .skip_prompt
            .filter(|(_, entered)| {
                hud_visible || entered.elapsed() < Duration::from_millis(SKIP_PROMPT_AUTO_HIDE_MS)
            })
            .and_then(|(idx, _)| self.segments.get(idx))
            .map(|seg| seg.kind.skip_label())
            .filter(|_| {
                !has_popover_open
                    && !show_pause_showcase
                    && snap.error.is_none()
                    && up_next.is_none()
            });
        let auto_skip_notice = self
            .auto_skip_notice
            .filter(|(_, at)| at.elapsed() < Duration::from_millis(AUTO_SKIP_NOTICE_MS))
            .and_then(|(idx, _)| self.segments.get(idx))
            .map(|seg| seg.kind.skipped_label())
            .filter(|_| {
                skip_label.is_none()
                    && !has_popover_open
                    && !show_pause_showcase
                    && snap.error.is_none()
            });
        // The bottom-right spot shows one thing at a time: a Skip button, else the per-show
        // question, else the auto-skip notice, else the answer's confirmation.
        let slot_free = skip_label.is_none()
            && up_next.is_none()
            && auto_skip_notice.is_none()
            && !has_popover_open
            && !show_pause_showcase
            && snap.error.is_none();
        let show_skip_question = self.show_skip_question.clone().filter(|q| {
            slot_free && q.asked_at.elapsed() < Duration::from_millis(SHOW_SKIP_QUESTION_MS)
        });
        let skip_confirm = self
            .skip_confirm
            .clone()
            .filter(|(_, at)| {
                slot_free
                    && show_skip_question.is_none()
                    && at.elapsed() < Duration::from_millis(SKIP_CONFIRM_MS)
            })
            .map(|(text, _)| text);
        // One fixed spot just above the controls, whether or not they are showing: the mouse move
        // that brings the controls up must not move the button out from under the pointer.
        let skip_bottom = metrics.s(128.0);

        div()
            .id("inbuilt-player-root")
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui::black())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(|this, _, window, cx| {
                    this.handle_escape(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                // Scrolling anywhere over the picture turns the volume, with or without the
                // controls showing (the volume icon and slider handle their own scrolls first).
                cx.stop_propagation();
                if this.app_state.read(cx).active_modal.is_some() {
                    return;
                }
                let step = video_scroll_step(ev.delta);
                if step != 0.0
                    && let Some(sess) = this.session.as_ref()
                {
                    let text = change_volume(&sess.player, step);
                    this.flash(text, cx);
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                if pointer_really_moved(&mut this.last_pointer, window.bounds(), ev.position) {
                    // The view redraws per video frame, not per display refresh: wake it when this
                    // move brings back hidden controls or ends the pause showcase (each needs two
                    // seconds of stillness), so they show at once even when no frames arrive.
                    if this.last_activity.elapsed()
                        >= Duration::from_millis(PAUSE_SHOWCASE_DELAY_MS)
                    {
                        cx.notify();
                    }
                    this.touch_activity();
                }
                if this.dragging_seek {
                    this.seek_at_mouse_x(ev.position.x);
                    this.hover_seek_secs = this.hover_time_at_mouse_x(ev.position.x);
                    this.request_trickplay_sheet(cx);
                    cx.notify();
                } else if this.dragging_volume {
                    this.volume_at_mouse_x(ev.position.x);
                    cx.notify();
                } else if this.seek_hovered {
                    this.hover_seek_secs = this.hover_time_at_mouse_x(ev.position.x);
                    this.request_trickplay_sheet(cx);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_seek && this.syncplay_group.is_some() {
                        let target = this.hover_seek_secs.unwrap_or(this.snapshot.position_secs);
                        this.seek_to_position(target, cx);
                    }
                    if this.dragging_seek || this.dragging_volume {
                        this.dragging_seek = false;
                        this.dragging_volume = false;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_seek && this.syncplay_group.is_some() {
                        let target = this.hover_seek_secs.unwrap_or(this.snapshot.position_secs);
                        this.seek_to_position(target, cx);
                    }
                    if this.dragging_seek || this.dragging_volume {
                        this.dragging_seek = false;
                        this.dragging_volume = false;
                        cx.notify();
                    }
                }),
            )
            // Video frame surface
            .child(
                div()
                    .id("inbuilt-video-surface")
                    .absolute()
                    .inset_0()
                    // The pointer hides with the controls and comes back with them when it moves.
                    .cursor(if hud_visible {
                        CursorStyle::Arrow
                    } else {
                        CursorStyle::None
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                            this.touch_activity();
                            this.focus_handle.focus(window);
                            if ev.click_count >= 2 {
                                if let Some(was_paused) = this.pre_dblclick_paused.take()
                                    && was_paused != this.snapshot.paused
                                {
                                    this.set_playback_paused(was_paused, cx);
                                }
                                window.toggle_fullscreen();
                            } else if this.subtitles_menu_open
                                || this.audio_menu_open
                                || this.info_panel_open
                                || this.season_dropdown_open
                                || this.episodes_drawer_open
                            {
                                this.pre_dblclick_paused = None;
                                this.close_all_popups();
                                this.episodes_drawer_open = false;
                            } else if this.session.is_some() {
                                this.pre_dblclick_paused = Some(this.snapshot.paused);
                                this.toggle_playback(cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(VideoFrameElement {
                        frame: self.current_frame.clone(),
                        viewport_px: self.viewport_px.clone(),
                    }),
            )
            // Loading / buffering spinner overlay for PiP (suppressed on error)
            .when(
                snap.error.is_none() && (snap.buffering || !snap.file_loaded),
                |root| {
                    root.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .px(px(14.))
                                    .py(px(8.))
                                    .rounded(radii::pill())
                                    .bg(gpui::rgba(0x0B0B0ED8))
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::white())
                                    .child(spinner("pip-stream-spinner", 14., colors::white()))
                                    .child(if snap.file_loaded {
                                        tr("Buffering...")
                                    } else {
                                        tr("Opening...")
                                    }),
                            ),
                    )
                },
            )
            // Initial loading / buffering spinner overlay (suppressed on error)
            .when(
                snap.error.is_none() && (snap.buffering || !snap.file_loaded),
                |root| {
                    root.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .px(px(metrics.s(22.)))
                                    .py(px(metrics.s(13.)))
                                    .rounded(radii::pill())
                                    .bg(gpui::rgba(0x0B0B0ED8))
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .flex()
                                    .items_center()
                                    .gap(px(metrics.s(12.)))
                                    .text_size(px(metrics.t(14.5)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::white())
                                    .child(spinner(
                                        "ip-stream-spinner",
                                        metrics.s(18.),
                                        colors::white(),
                                    ))
                                    .child(if snap.file_loaded {
                                        tr("Buffering...")
                                    } else {
                                        tr("Opening stream in MPV...")
                                    }),
                            ),
                    )
                },
            )
            // Error banner if stream failed
            .when_some(snap.error.clone(), |root, err| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .max_w(px(520.))
                                .p(px(22.))
                                .rounded(radii::control())
                                .bg(colors::surface())
                                .border_1()
                                .border_color(colors::red_border())
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .text_size(px(crate::ui::theme::ft(15.)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::red_light())
                                        .child(icon(
                                            IconName::AlertCircle,
                                            18.,
                                            colors::red_light(),
                                        ))
                                        .child(tr("Inbuilt Playback Error")),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::ui::theme::ft(13.)))
                                        .text_color(colors::text_secondary())
                                        .child(err),
                                )
                                .child(
                                    div().flex().justify_end().child(
                                        div()
                                            .id("inbuilt-err-back")
                                            .cursor(CursorStyle::PointingHand)
                                            .px(px(16.))
                                            .py(px(8.))
                                            .rounded(radii::pill())
                                            .bg(colors::white())
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::black())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.close_player(Some(window), cx);
                                            }))
                                            .child(tr("Back")),
                                    ),
                                ),
                        ),
                )
            })
            // Smooth non-blocking top gradient fade when HUD is visible
            .when(hud_visible, |root| {
                root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(metrics.s(156.)))
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(gpui::rgba(0x000000D9), 0.0),
                            linear_color_stop(gpui::rgba(0x00000000), 1.0),
                        )),
                )
            })
            // Smooth non-blocking bottom gradient fade (grows softly when Episodes drawer is open)
            .when(hud_visible, |root| {
                let bot_h = metrics.s(if self.episodes_drawer_open {
                    450.0
                } else {
                    220.0
                });
                root.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(bot_h))
                        .bg(linear_gradient(
                            0.0,
                            linear_color_stop(gpui::rgba(0x000000EB), 0.0),
                            linear_color_stop(gpui::rgba(0x00000000), 1.0),
                        )),
                )
            })
            // Idle Paused Showcase Overlay (Logo, Episode Title, Year/Rating/Badge/S:E, Overview)
            .when(show_pause_showcase, |root| {
                if let Some(ref s_info) = session_info {
                    root.child(render_paused_showcase(
                        &s_info.item,
                        active_session.as_ref(),
                        &metrics,
                    ))
                } else {
                    root
                }
            })
            // Top OSD Header Bar (Left Back arrow, Centered Title + Subtitle, Right Stream Info)
            .when(hud_visible, |root| {
                root.child(
                    div()
                        .id("inbuilt-top-hud")
                        .absolute()
                        .top(px(crate::ui::widgets::window_frame::title_bar_height()))
                        .left_0()
                        .right_0()
                        .px(px(hud_pad_x))
                        .pt(px(metrics.s(20.)))
                        .pb(px(metrics.s(14.)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(metrics.s(16.)))
                        // Left: Back button
                        .child(
                            div().flex_1().flex().items_center().justify_start().child(
                                div()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .child(player_icon_button(
                                        "ip-back-btn",
                                        IconName::ArrowLeft,
                                        top_btn_sz,
                                        metrics.s(20.5),
                                        false,
                                        colors::white(),
                                        cx.listener(|this, _, window, cx| {
                                            this.close_player(Some(window), cx);
                                        }),
                                    )),
                            ),
                        )
                        // Center: Show/Movie Title + S1 E8 / subtitle
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .max_w(px(metrics.s(680.)))
                                .gap(px(metrics.s(3.)))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(metrics.t(19.)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::white())
                                        .child(ellipsis(top_title)),
                                )
                                .when_some(top_subtitle, |col, sub| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .text_size(px(metrics.t(14.5)))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(gpui::rgba(0xFFFFFFB8))
                                            .child(ellipsis(sub)),
                                    )
                                }),
                        )
                        // Right: DirectPlay/Stream Info inspector button
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(metrics.s(8.)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .when(active_session.is_some(), |row| {
                                    row.child(player_icon_button(
                                        "ip-syncplay-btn",
                                        IconName::Users,
                                        top_btn_sz,
                                        metrics.s(20.),
                                        self.syncplay_group.is_some() || self.syncplay_menu_open,
                                        colors::white(),
                                        cx.listener(|this, _, _, cx| {
                                            this.touch_activity();
                                            this.syncplay_menu_open = !this.syncplay_menu_open;
                                            if this.syncplay_menu_open {
                                                this.subtitles_menu_open = false;
                                                this.audio_menu_open = false;
                                                this.info_panel_open = false;
                                                this.episodes_drawer_open = false;
                                                this.refresh_syncplay_groups(cx);
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .child(player_icon_button(
                                    "ip-info-btn",
                                    IconName::Info,
                                    top_btn_sz,
                                    metrics.s(19.5),
                                    self.info_panel_open,
                                    colors::white(),
                                    cx.listener(|this, _, _, cx| {
                                        this.touch_activity();
                                        this.info_panel_open = !this.info_panel_open;
                                        if this.info_panel_open {
                                            this.subtitles_menu_open = false;
                                            this.audio_menu_open = false;
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            // Stream & File Info Inspector Popover (Top-right)
            .when(self.info_panel_open && hud_visible, |root| {
                if let Some(ref s_info) = session_info {
                    root.child(render_stream_info_popover(
                        s_info,
                        &snap,
                        &mpv_cfg_cache_mb,
                        &metrics,
                        cx,
                    ))
                } else {
                    root
                }
            })
            .when(self.syncplay_menu_open && hud_visible, |root| {
                root.child(self.render_syncplay_popover(&metrics, cx))
            })
            // Separate Subtitles Popover (Bottom-right above Subtitles button)
            .when(self.subtitles_menu_open && hud_visible, |root| {
                root.child(self.render_subtitles_popover(
                    &snap.tracks,
                    snap.sub_visible,
                    sub_style,
                    &metrics,
                    cx,
                ))
            })
            // Audio Track & Playback Speed Popover (Bottom-right)
            .when(self.audio_menu_open && hud_visible, |root| {
                root.child(self.render_audio_speed_popover(&snap, &metrics, cx))
            })
            // Episodes Drawer Overlay (Bottom above seeker)
            .when(
                self.episodes_drawer_open && hud_visible && can_show_episodes,
                |root| root.child(self.render_episodes_drawer(&metrics, cx)),
            )
            // Bottom Seeker + Transport Row
            .when(hud_visible, |root| {
                root.child(
                    div()
                        .id("inbuilt-bottom-hud")
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .px(px(hud_pad_x))
                        .pt(px(metrics.s(10.)))
                        .pb(px(metrics.s(22.)))
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(10.)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        // Hover Timestamp Readout above Seek Thumb
                        .when_some(
                            self.hover_seek_secs.filter(|_| {
                                (self.seek_hovered || self.dragging_seek)
                                    && snap.duration_secs > 0.1
                            }),
                            |col, hover_sec| {
                                let rel = (hover_sec / snap.duration_secs).clamp(0.02, 0.98) as f32;
                                let preview = self.trickplay_preview(hover_sec);
                                let bar_w = f32::from(self.seek_bar_bounds.get().size.width);
                                let pointer_x =
                                    (hover_sec / snap.duration_secs).clamp(0.0, 1.0) as f32 * bar_w;
                                col.child(
                                    div()
                                        .w_full()
                                        .h(px(metrics.s(24.)))
                                        .relative()
                                        .when_some(preview, |row, (info, cell, sheet)| {
                                            row.when_some(
                                                trickplay_card(
                                                    info, cell, sheet, pointer_x, bar_w, &metrics,
                                                ),
                                                |row, card| row.child(card),
                                            )
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .child(div().w(gpui::relative(rel)).h(px(1.)))
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .ml(px(-metrics.s(24.)))
                                                        .px(px(metrics.s(8.)))
                                                        .py(px(metrics.s(3.)))
                                                        .rounded(px(6.))
                                                        .bg(gpui::rgba(0x141418EC))
                                                        .border_1()
                                                        .border_color(colors::border_medium())
                                                        .font_family(theme::FONT_MONO)
                                                        .text_size(px(metrics.t(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::white())
                                                        .child(format_hms(hover_sec)),
                                                ),
                                        ),
                                )
                            },
                        )
                        // Seeker Bar (Dark base + Gray Cache Buffer + White Active Progress + Thumb)
                        .child(
                            div()
                                .id("ip-seek-hit")
                                .cursor(CursorStyle::PointingHand)
                                .w_full()
                                .h(px(metrics.s(24.)))
                                .flex()
                                .items_center()
                                .on_hover(cx.listener(|this, hovered, _, cx| {
                                    this.seek_hovered = *hovered;
                                    if !*hovered && !this.dragging_seek {
                                        this.hover_seek_secs = None;
                                    }
                                    cx.notify();
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                        this.touch_activity();
                                        this.dragging_seek = true;
                                        this.seek_at_mouse_x(ev.position.x);
                                        this.hover_seek_secs =
                                            this.hover_time_at_mouse_x(ev.position.x);
                                        this.request_trickplay_sheet(cx);
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(seek_track_h))
                                        .rounded(radii::pill())
                                        .bg(gpui::rgba(0xFFFFFF2E))
                                        .child(BoundsTracker {
                                            slot: self.seek_bar_bounds.clone(),
                                        })
                                        // Cached / Buffered Ahead Segment
                                        .when(cached_frac > 0.001, |track| {
                                            track.child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left_0()
                                                    .w(gpui::relative(cached_frac))
                                                    .rounded(radii::pill())
                                                    .bg(gpui::rgba(0xFFFFFF5A)),
                                            )
                                        })
                                        // Current Playback Fill (White)
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(gpui::relative(progress_frac))
                                                .rounded(radii::pill())
                                                .bg(colors::white()),
                                        )
                                        // Thumb on hover / drag
                                        .when(self.seek_hovered || self.dragging_seek, |track| {
                                            let thumb_sz = metrics.s(15.);
                                            track.child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .flex()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .w(gpui::relative(progress_frac))
                                                            .h(px(1.)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .ml(px(-thumb_sz * 0.5))
                                                            .size(px(thumb_sz))
                                                            .rounded(radii::pill())
                                                            .bg(colors::white())
                                                            .shadow_md(),
                                                    ),
                                            )
                                        }),
                                ),
                        )
                        // Transport Controls Row
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(metrics.s(14.)))
                                // Left Cluster: Play/Pause, -10s, +10s, Volume, Timecode
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(8.)))
                                        .child(
                                            div()
                                                .id("ip-play-toggle")
                                                .relative()
                                                .cursor(CursorStyle::PointingHand)
                                                .size(px(metrics.s(44.)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_hover(|h, w, cx| {
                                                    transitions::set_target(
                                                        "ip-play-toggle",
                                                        if *h { 1.0 } else { 0.0 },
                                                        140,
                                                        w,
                                                        cx,
                                                    );
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.touch_activity();
                                                    this.toggle_playback(cx);
                                                    cx.notify();
                                                }))
                                                .child(hover_pill_layer(
                                                    transitions::is_hover_animated(
                                                        "ip-play-toggle",
                                                    ),
                                                    1.0,
                                                    radii::pill(),
                                                    lerp_hsla(
                                                        gpui::rgba(0xFFFFFF00).into(),
                                                        gpui::rgba(0xFFFFFF22).into(),
                                                        transitions::is_hover_animated(
                                                            "ip-play-toggle",
                                                        ),
                                                    ),
                                                    lerp_hsla(
                                                        gpui::rgba(0xFFFFFF00).into(),
                                                        gpui::rgba(0xFFFFFF2A).into(),
                                                        transitions::is_hover_animated(
                                                            "ip-play-toggle",
                                                        ),
                                                    ),
                                                    colors::white(),
                                                    0.15,
                                                ))
                                                .child(if snap.paused {
                                                    icon(
                                                        IconName::PlayFilled,
                                                        metrics.s(20.),
                                                        colors::white(),
                                                    )
                                                    .into_any_element()
                                                } else {
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(metrics.s(4.)))
                                                        .child(
                                                            div()
                                                                .w(px(metrics.s(4.5)))
                                                                .h(px(metrics.s(16.5)))
                                                                .rounded(px(1.5))
                                                                .bg(colors::white()),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(px(metrics.s(4.5)))
                                                                .h(px(metrics.s(16.5)))
                                                                .rounded(px(1.5))
                                                                .bg(colors::white()),
                                                        )
                                                        .into_any_element()
                                                }),
                                        )
                                        .child(player_icon_button(
                                            "ip-seek-back",
                                            IconName::Rewind10,
                                            btn_sz,
                                            metrics.s(24.5),
                                            false,
                                            colors::white(),
                                            cx.listener(|this, _, _, cx| {
                                                this.touch_activity();
                                                if this.syncplay_group.is_some() {
                                                    this.seek_to_position(
                                                        this.snapshot.position_secs - 10.0,
                                                        cx,
                                                    );
                                                } else if let Some(sess) = this.session.as_ref() {
                                                    sess.player.seek_relative(-10.0);
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(player_icon_button(
                                            "ip-seek-fwd",
                                            IconName::Forward10,
                                            btn_sz,
                                            metrics.s(24.5),
                                            false,
                                            colors::white(),
                                            cx.listener(|this, _, _, cx| {
                                                this.touch_activity();
                                                if this.syncplay_group.is_some() {
                                                    this.seek_to_position(
                                                        this.snapshot.position_secs + 10.0,
                                                        cx,
                                                    );
                                                } else if let Some(sess) = this.session.as_ref() {
                                                    sess.player.seek_relative(10.0);
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .when(has_next_episode, |row| {
                                            row.child(player_icon_button(
                                                "ip-next-ep",
                                                IconName::SkipForward,
                                                btn_sz,
                                                metrics.s(20.),
                                                false,
                                                colors::white(),
                                                cx.listener(|this, _, window, cx| {
                                                    this.touch_activity();
                                                    transitions::set_target(
                                                        "ip-next-ep",
                                                        0.0,
                                                        0,
                                                        window,
                                                        cx,
                                                    );
                                                    this.play_next_episode(Some(window), cx);
                                                }),
                                            ))
                                        })
                                        .child(
                                            div()
                                                .on_scroll_wheel(cx.listener(
                                                    |this, ev: &gpui::ScrollWheelEvent, _, cx| {
                                                        this.scroll_volume(ev, cx);
                                                    },
                                                ))
                                                .child(player_icon_button(
                                                    "ip-mute-btn",
                                                    if snap.muted || snap.volume <= 0.5 {
                                                        IconName::VolumeX
                                                    } else {
                                                        IconName::Volume2
                                                    },
                                                    btn_sz,
                                                    metrics.s(20.),
                                                    false,
                                                    if snap.muted || snap.volume <= 0.5 {
                                                        gpui::rgba(0xFFFFFF99).into()
                                                    } else {
                                                        colors::white()
                                                    },
                                                    cx.listener(|this, _, _, cx| {
                                                        this.touch_activity();
                                                        if let Some(sess) = this.session.as_ref() {
                                                            sess.player.toggle_mute();
                                                        }
                                                        cx.notify();
                                                    }),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("ip-vol-hit")
                                                .on_scroll_wheel(cx.listener(
                                                    |this, ev: &gpui::ScrollWheelEvent, _, cx| {
                                                        this.scroll_volume(ev, cx);
                                                    },
                                                ))
                                                .cursor(CursorStyle::PointingHand)
                                                .w(px(metrics.s(92.)))
                                                .h(px(metrics.s(22.)))
                                                .pr(px(metrics.s(6.)))
                                                .flex()
                                                .items_center()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        |this, ev: &gpui::MouseDownEvent, _, cx| {
                                                            this.touch_activity();
                                                            this.dragging_volume = true;
                                                            this.volume_at_mouse_x(ev.position.x);
                                                            cx.notify();
                                                        },
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .relative()
                                                        .w_full()
                                                        .h(px(metrics.s(5.)))
                                                        .rounded(radii::pill())
                                                        .bg(gpui::rgba(0xFFFFFF2E))
                                                        .child(BoundsTracker {
                                                            slot: self.volume_bar_bounds.clone(),
                                                        })
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(gpui::relative(vol_frac))
                                                                .rounded(radii::pill())
                                                                .bg(colors::white()),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .pl(px(metrics.s(6.)))
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(5.)))
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(metrics.t(13.5)))
                                                .child(
                                                    div()
                                                        .text_color(colors::white())
                                                        .child(format_hms(snap.position_secs)),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(gpui::rgba(0xFFFFFF66))
                                                        .child("/"),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(gpui::rgba(0xFFFFFF99))
                                                        .child(format_hms(snap.duration_secs)),
                                                )
                                                .when_some(finish_time, |row, finish_time| {
                                                    row.child(
                                                        div()
                                                            .pl(px(metrics.s(6.)))
                                                            .text_color(gpui::rgba(0xFFFFFF99))
                                                            .child(finish_time),
                                                    )
                                                }),
                                        ),
                                )
                                // Right Cluster: Episodes, PiP, Subtitles, Audio/Speed, Fullscreen
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(8.)))
                                        .when(can_show_episodes, |row| {
                                            row.child(player_icon_button(
                                                "ip-episodes-btn",
                                                IconName::ListVideo,
                                                btn_sz,
                                                metrics.s(20.5),
                                                self.episodes_drawer_open,
                                                colors::white(),
                                                cx.listener(|this, _, _, cx| {
                                                    this.touch_activity();
                                                    this.episodes_drawer_open =
                                                        !this.episodes_drawer_open;
                                                    this.season_dropdown_open = false;
                                                    if this.episodes_drawer_open {
                                                        this.subtitles_menu_open = false;
                                                        this.audio_menu_open = false;
                                                        this.info_panel_open = false;
                                                    }
                                                    cx.notify();
                                                }),
                                            ))
                                        })
                                        .child(player_icon_button(
                                            "ip-pip-btn",
                                            IconName::Pip,
                                            btn_sz,
                                            metrics.s(20.5),
                                            false,
                                            colors::white(),
                                            cx.listener(|this, _, window, cx| {
                                                this.touch_activity();
                                                this.enter_pip_mode(window, cx);
                                            }),
                                        ))
                                        .child(player_icon_button(
                                            "ip-subtitles-btn",
                                            IconName::Subtitles,
                                            btn_sz,
                                            metrics.s(20.5),
                                            self.subtitles_menu_open,
                                            colors::white(),
                                            cx.listener(|this, _, _, cx| {
                                                this.touch_activity();
                                                this.subtitles_menu_open =
                                                    !this.subtitles_menu_open;
                                                if this.subtitles_menu_open {
                                                    this.audio_menu_open = false;
                                                    this.info_panel_open = false;
                                                    this.episodes_drawer_open = false;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(player_icon_button(
                                            "ip-audio-btn",
                                            IconName::Settings,
                                            btn_sz,
                                            metrics.s(20.),
                                            self.audio_menu_open,
                                            colors::white(),
                                            cx.listener(|this, _, _, cx| {
                                                this.touch_activity();
                                                this.audio_menu_open = !this.audio_menu_open;
                                                if this.audio_menu_open {
                                                    this.subtitles_menu_open = false;
                                                    this.info_panel_open = false;
                                                    this.episodes_drawer_open = false;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(player_icon_button(
                                            "ip-fs-btn",
                                            if is_fullscreen {
                                                IconName::Minimize2
                                            } else {
                                                IconName::Maximize2
                                            },
                                            btn_sz,
                                            metrics.s(20.),
                                            false,
                                            colors::white(),
                                            cx.listener(|this, _, window, _| {
                                                this.touch_activity();
                                                window.toggle_fullscreen();
                                            }),
                                        )),
                                ),
                        ),
                )
            })
            .when_some(up_next, |root, (next, secs_left)| {
                root.child(self.render_up_next_card(
                    &next,
                    secs_left,
                    skip_bottom,
                    hud_pad_x,
                    &metrics,
                    cx,
                ))
            })
            .when_some(skip_label, |root, label| {
                root.child(self.render_skip_segment_button(
                    label,
                    skip_bottom,
                    hud_pad_x,
                    &metrics,
                    cx,
                ))
            })
            .when_some(
                self.message
                    .clone()
                    .filter(|(_, at)| at.elapsed() < Duration::from_millis(PLAYER_MESSAGE_MS)),
                |root, (text, _)| root.child(player_message(text, metrics.s(96.), metrics.t(15.))),
            )
            .when_some(auto_skip_notice, |root, label| {
                root.child(self.render_auto_skip_notice(
                    label,
                    skip_bottom,
                    hud_pad_x,
                    &metrics,
                    cx,
                ))
            })
            .when_some(show_skip_question, |root, q| {
                root.child(self.render_show_skip_question(
                    &q.series_name,
                    skip_bottom,
                    hud_pad_x,
                    &metrics,
                    cx,
                ))
            })
            .when_some(skip_confirm, |root, text| {
                root.child(render_skip_confirm(text, skip_bottom, hud_pad_x, &metrics))
            })
    }
}

impl InbuiltPlayerView {
    fn render_syncplay_popover(
        &self,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let groups = self.syncplay_groups.clone();
        let current_group = self.syncplay_group.clone();
        div()
            .absolute()
            .top(px(
                crate::ui::widgets::window_frame::title_bar_height() + metrics.s(72.)
            ))
            .right(px(metrics.s(28.)))
            .w(px(metrics.s(360.)))
            .max_h(px(metrics.s(480.)))
            .flex()
            .flex_col()
            .gap(px(metrics.s(10.)))
            .p(px(metrics.s(16.)))
            .rounded(px(metrics.s(16.)))
            .bg(gpui::rgba(0x101014F2))
            .border_1()
            .border_color(colors::border_medium())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(metrics.s(8.)))
                    .child(icon(IconName::Users, metrics.s(18.), colors::white()))
                    .child(
                        div()
                            .text_size(px(metrics.t(15.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::white())
                            .child(tr("Watch together")),
                    ),
            )
            .when_some(current_group, |panel, group| {
                panel
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(4.)))
                            .child(
                                div()
                                    .text_size(px(metrics.t(14.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::white())
                                    .child(group.group_name),
                            )
                            .child(
                                div()
                                    .text_size(px(metrics.t(12.)))
                                    .text_color(colors::text_secondary())
                                    .child(trf(
                                        "{} participants",
                                        &[&group.participants.len().to_string()],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("ip-syncplay-leave")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(metrics.s(12.)))
                            .py(px(metrics.s(9.)))
                            .rounded(radii::control())
                            .bg(gpui::rgba(0xFFFFFF18))
                            .text_size(px(metrics.t(12.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::white())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.leave_syncplay_group(cx);
                            }))
                            .child(tr("Leave group")),
                    )
            })
            .when(self.syncplay_group.is_none(), |panel| {
                panel
                    .child(
                        div()
                            .id("ip-syncplay-create")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(metrics.s(12.)))
                            .py(px(metrics.s(9.)))
                            .rounded(radii::control())
                            .bg(colors::white())
                            .text_size(px(metrics.t(12.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::black())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_syncplay_group(cx);
                            }))
                            .child(tr("Start a watch party")),
                    )
                    .when(self.syncplay_loading, |panel| {
                        panel.child(
                            div()
                                .text_size(px(metrics.t(12.)))
                                .text_color(colors::text_secondary())
                                .child(tr("Loading groups...")),
                        )
                    })
                    .when(!self.syncplay_loading && groups.is_empty(), |panel| {
                        panel.child(
                            div()
                                .text_size(px(metrics.t(12.)))
                                .text_color(colors::text_secondary())
                                .child(tr("No active groups. Start one to invite others.")),
                        )
                    })
                    .children(groups.into_iter().map(|group| {
                        let group_id = group.group_id.clone();
                        let participant_count = group.participants.len().to_string();
                        let join_group = group.clone();
                        div()
                            .id(SharedString::from(format!("ip-syncplay-join-{group_id}")))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(metrics.s(10.)))
                            .py(px(metrics.s(8.)))
                            .rounded(radii::control())
                            .bg(gpui::rgba(0xFFFFFF0D))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(metrics.s(8.)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.join_syncplay_group(join_group.clone(), cx);
                            }))
                            .child(
                                div()
                                    .text_size(px(metrics.t(12.)))
                                    .text_color(colors::white())
                                    .child(group.group_name),
                            )
                            .child(
                                div()
                                    .text_size(px(metrics.t(11.)))
                                    .text_color(colors::text_secondary())
                                    .child(participant_count),
                            )
                    }))
            })
    }

    fn render_skip_segment_button(
        &self,
        label: &'static str,
        bottom: f32,
        right: f32,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = transitions::is_hover_animated("ip-skip-seg");
        let fg = lerp_hsla(colors::white(), colors::black(), t);
        div()
            .absolute()
            .right(px(right))
            .bottom(px(bottom))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("ip-skip-seg")
                    .relative()
                    .cursor(CursorStyle::PointingHand)
                    .px(px(metrics.s(22.)))
                    .py(px(metrics.s(12.)))
                    .flex()
                    .items_center()
                    .gap(px(metrics.s(10.)))
                    .text_size(px(metrics.t(15.)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(fg)
                    .on_hover(|h, w, cx| {
                        transitions::set_target(
                            "ip-skip-seg",
                            if *h { 1.0 } else { 0.0 },
                            160,
                            w,
                            cx,
                        );
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.touch_activity();
                        transitions::set_target("ip-skip-seg", 0.0, 0, window, cx);
                        this.skip_active_segment(cx);
                    }))
                    .child(hover_pill_layer(
                        t,
                        1.5,
                        radii::pill(),
                        lerp_hsla(gpui::rgba(0x0B0B0ED9).into(), colors::white(), t),
                        lerp_hsla(gpui::rgba(0xFFFFFF59).into(), colors::white(), t),
                        colors::white(),
                        0.22,
                    ))
                    .child(label)
                    .child(icon(IconName::SkipForward, metrics.s(17.), fg)),
            )
            .with_animation(
                "ip-skip-seg-fade",
                Animation::new(Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
                |el, delta| el.opacity(delta),
            )
    }

    fn render_up_next_card(
        &self,
        next: &MediaItem,
        secs_left: Option<u32>,
        bottom: f32,
        right: f32,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let thumb = next
            .thumb_url
            .clone()
            .filter(|u| !u.is_empty())
            .or_else(|| Some(next.backdrop_url.clone()).filter(|u| !u.is_empty()))
            .or_else(|| Some(next.poster_url.clone()).filter(|u| !u.is_empty()));
        let episode_label = match (next.season_number, next.episode_number) {
            (Some(s), Some(e)) => format!("S{} E{}", s, e),
            (None, Some(e)) => trf("Episode {}", &[&e]),
            _ => tr("Next episode").to_string(),
        };
        let thumb_w = metrics.s(128.);
        let thumb_h = metrics.s(72.);
        div()
            .absolute()
            .right(px(right))
            .bottom(px(bottom))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(metrics.s(380.)))
                    .p(px(metrics.s(14.)))
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(14.)))
                    .rounded(px(metrics.s(16.)))
                    .bg(gpui::rgba(0x0B0B0EE6))
                    .border_1()
                    .border_color(gpui::rgba(0xFFFFFF40))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(12.)))
                            .child(
                                div()
                                    .w(px(thumb_w))
                                    .h(px(thumb_h))
                                    .flex_shrink_0()
                                    .rounded(px(metrics.s(9.)))
                                    .overflow_hidden()
                                    .bg(colors::card_placeholder())
                                    .when_some(thumb, |d, url| {
                                        d.child(
                                            img(SharedUri::from(url))
                                                .id(SharedString::from(format!(
                                                    "ip-up-next-thumb-{}",
                                                    next.id
                                                )))
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(metrics.s(3.)))
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(11.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(gpui::rgba(0xFFFFFF99))
                                            .child(match secs_left {
                                                Some(s) if s > 0 => trf("UP NEXT IN {}s", &[&s]),
                                                Some(_) => tr("STARTING…").to_string(),
                                                None => tr("UP NEXT").to_string(),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(12.5)))
                                            .text_color(gpui::rgba(0xFFFFFFB3))
                                            .child(episode_label),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(metrics.t(15.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::white())
                                            .child(ellipsis(next.title.clone())),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(metrics.s(8.)))
                            .child(question_button(
                                "ip-up-next-play",
                                tr("Play now"),
                                true,
                                metrics,
                                cx.listener(|this, _, window, cx| {
                                    this.touch_activity();
                                    transitions::set_target("ip-up-next-play", 0.0, 0, window, cx);
                                    this.play_next_episode(Some(window), cx);
                                }),
                            ))
                            .child(question_button(
                                "ip-up-next-cancel",
                                if secs_left.is_some() {
                                    tr("Cancel")
                                } else {
                                    tr("Hide")
                                },
                                false,
                                metrics,
                                cx.listener(|this, _, window, cx| {
                                    this.touch_activity();
                                    transitions::set_target(
                                        "ip-up-next-cancel",
                                        0.0,
                                        0,
                                        window,
                                        cx,
                                    );
                                    this.up_next_dismissed = true;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .with_animation(
                "ip-up-next-fade",
                Animation::new(Duration::from_millis(260)).with_easing(gpui::ease_out_quint()),
                |el, delta| el.opacity(delta),
            )
    }

    fn render_show_skip_question(
        &self,
        series_name: &str,
        bottom: f32,
        right: f32,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .absolute()
            .right(px(right))
            .bottom(px(bottom))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(metrics.s(340.)))
                    .p(px(metrics.s(16.)))
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(14.)))
                    .rounded(px(metrics.s(16.)))
                    .bg(gpui::rgba(0x0B0B0EE6))
                    .border_1()
                    .border_color(gpui::rgba(0xFFFFFF40))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(4.)))
                            .child(
                                div()
                                    .text_size(px(metrics.t(15.5)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::white())
                                    .child(tr("Skip intros automatically?")),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(metrics.t(13.)))
                                    .text_color(gpui::rgba(0xFFFFFFB3))
                                    .child(ellipsis(trf(
                                        "For every episode of {}",
                                        &[&series_name],
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(metrics.s(8.)))
                            .child(question_button(
                                "ip-show-skip-yes",
                                tr("Always skip"),
                                true,
                                metrics,
                                cx.listener(|this, _, window, cx| {
                                    this.touch_activity();
                                    transitions::set_target("ip-show-skip-yes", 0.0, 0, window, cx);
                                    this.answer_show_auto_skip(true, cx);
                                }),
                            ))
                            .child(question_button(
                                "ip-show-skip-no",
                                tr("No thanks"),
                                false,
                                metrics,
                                cx.listener(|this, _, window, cx| {
                                    this.touch_activity();
                                    transitions::set_target("ip-show-skip-no", 0.0, 0, window, cx);
                                    this.answer_show_auto_skip(false, cx);
                                }),
                            )),
                    ),
            )
            .with_animation(
                "ip-show-skip-question-fade",
                Animation::new(Duration::from_millis(240)).with_easing(gpui::ease_out_quint()),
                |el, delta| el.opacity(delta),
            )
    }

    fn render_auto_skip_notice(
        &self,
        label: &'static str,
        bottom: f32,
        right: f32,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = transitions::is_hover_animated("ip-skip-undo");
        let fg = lerp_hsla(colors::white(), colors::black(), t);
        div()
            .absolute()
            .right(px(right))
            .bottom(px(bottom))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .pl(px(metrics.s(18.)))
                    .pr(px(metrics.s(6.)))
                    .py(px(metrics.s(6.)))
                    .flex()
                    .items_center()
                    .gap(px(metrics.s(10.)))
                    .rounded(radii::pill())
                    .bg(gpui::rgba(0x0B0B0ED9))
                    .border_1()
                    .border_color(gpui::rgba(0xFFFFFF59))
                    .child(icon(IconName::Check, metrics.s(15.), colors::white()))
                    .child(
                        div()
                            .text_size(px(metrics.t(14.5)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::white())
                            .child(label),
                    )
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(metrics.s(18.)))
                            .bg(gpui::rgba(0xFFFFFF33)),
                    )
                    .child(
                        div()
                            .id("ip-skip-undo")
                            .relative()
                            .cursor(CursorStyle::PointingHand)
                            .px(px(metrics.s(14.)))
                            .py(px(metrics.s(7.)))
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(7.)))
                            .text_size(px(metrics.t(14.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(fg)
                            .on_hover(|h, w, cx| {
                                transitions::set_target(
                                    "ip-skip-undo",
                                    if *h { 1.0 } else { 0.0 },
                                    160,
                                    w,
                                    cx,
                                );
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.touch_activity();
                                transitions::set_target("ip-skip-undo", 0.0, 0, window, cx);
                                this.undo_auto_skip(cx);
                            }))
                            .child(hover_pill_layer(
                                t,
                                1.0,
                                radii::pill(),
                                lerp_hsla(gpui::rgba(0xFFFFFF00).into(), colors::white(), t),
                                lerp_hsla(gpui::rgba(0xFFFFFF00).into(), colors::white(), t),
                                colors::white(),
                                0.18,
                            ))
                            .child(icon(IconName::RotateCcw, metrics.s(14.), fg))
                            .child(tr("Undo")),
                    ),
            )
            .with_animation(
                "ip-skip-notice-fade",
                Animation::new(Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
                |el, delta| el.opacity(delta),
            )
    }

    fn render_subtitles_popover(
        &self,
        tracks: &[PlayerTrack],
        sub_visible: bool,
        sub_style: SubtitleStyleSettings,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sub_tracks: Vec<PlayerTrack> = tracks
            .iter()
            .filter(|t| t.track_type == "sub")
            .cloned()
            .collect();
        // A hidden track counts as off: "Off" hides the track rather than switching it off, so
        // turning it back on is instant.
        let sub_off = !sub_visible || sub_tracks.iter().all(|t| !t.selected);
        let sub_pop_max_h = (metrics.vh - metrics.s(102.) - metrics.s(76.))
            .max(200.)
            .min(metrics.s(540.));
        let preview_bg = match sub_style.background {
            SubtitleBgStyle::Outline => gpui::rgba(0x00000000),
            SubtitleBgStyle::Shadow => gpui::rgba(0x00000055),
            SubtitleBgStyle::SoftBox => gpui::rgba(0x08080BA6),
            SubtitleBgStyle::DarkBox => gpui::rgba(0x060608EB),
        };
        let preview_text_col = gpui::rgb(sub_style.color.preview_rgb());
        let preview_sz = match sub_style.size {
            SubtitleSizePreset::Small => metrics.s(12.5),
            SubtitleSizePreset::Medium => metrics.s(14.0),
            SubtitleSizePreset::Large => metrics.s(16.0),
            SubtitleSizePreset::XLarge => metrics.s(18.0),
        };

        div()
            .id("ip-subtitles-popover")
            .absolute()
            .bottom(px(metrics.s(102.)))
            .right(px(metrics.s(28.)))
            .w(px(metrics
                .s(376.)
                .min((metrics.vw - metrics.s(56.)).max(260.))))
            .max_h(px(sub_pop_max_h))
            .overflow_y_scroll()
            .p(px(16.))
            .rounded(radii::modal())
            .bg(gpui::rgba(0x131317F2))
            .border_1()
            .border_color(colors::border_medium())
            .shadow_2xl()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(14.))
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(crate::ui::theme::ft(13.5)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::white())
                            .child(icon(IconName::Subtitles, 15., colors::white()))
                            .child(tr("Subtitles & Style")),
                    )
                    .child(
                        div()
                            .id("ip-sub-pop-close")
                            .cursor(CursorStyle::PointingHand)
                            .size(px(26.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.subtitles_menu_open = false;
                                cx.notify();
                            }))
                            .child(icon(IconName::X, 13., colors::text_muted())),
                    ),
            )
            // Tracks section
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section_label(tr("SUBTITLE TRACK")))
                    .child(
                        div()
                            .id("ip-sid-no")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .bg(if sub_off {
                                gpui::rgba(0xFFFFFF1E).into()
                            } else {
                                colors::pill_surface()
                            })
                            .border_1()
                            .border_color(if sub_off {
                                gpui::rgba(0xFFFFFF44).into()
                            } else {
                                colors::border_faint()
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(if sub_off {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if sub_off {
                                colors::white()
                            } else {
                                colors::text_secondary()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.touch_activity();
                                if let Some(sess) = this.session.as_ref() {
                                    sess.player.set_subtitles_visible(false);
                                }
                                cx.notify();
                            }))
                            .child(tr("Off (Disabled)"))
                            .when(sub_off, |d| {
                                d.child(icon(IconName::Check, 13., colors::white()))
                            }),
                    )
                    .children(sub_tracks.into_iter().map(|t| {
                        let active = t.selected && sub_visible;
                        let already_selected = t.selected;
                        let tid = t.id.to_string();
                        let label = format_track_label(tr("Subtitle"), &t);
                        div()
                            .id(SharedString::from(format!("ip-sid-{}", t.id)))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .bg(if active {
                                gpui::rgba(0xFFFFFF1E).into()
                            } else {
                                colors::pill_surface()
                            })
                            .border_1()
                            .border_color(if active {
                                gpui::rgba(0xFFFFFF44).into()
                            } else {
                                colors::border_faint()
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(if active {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                colors::white()
                            } else {
                                colors::text_secondary()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.touch_activity();
                                if let Some(sess) = this.session.as_ref() {
                                    // Showing the hidden track needs no switch (and no rebuffer).
                                    if !already_selected {
                                        sess.player.set_subtitle_track(&tid);
                                    }
                                    sess.player.set_subtitles_visible(true);
                                }
                                cx.notify();
                            }))
                            .child(div().min_w_0().truncate().child(ellipsis(label)))
                            .when(active, |d| {
                                d.child(icon(IconName::Check, 13., colors::white()))
                            })
                    })),
            )
            // Divider
            .child(div().h(px(1.)).bg(colors::border_faint()))
            // Size preset
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section_label(tr("TEXT SIZE")))
                    .child(div().grid().grid_cols(4).gap(px(6.)).children(
                        SubtitleSizePreset::all().into_iter().map(|sz| {
                            let active = sub_style.size == sz;
                            div()
                                .id(SharedString::from(format!("ip-sub-sz-{}", sz.label())))
                                .cursor(CursorStyle::PointingHand)
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(if active {
                                    colors::white()
                                } else {
                                    colors::pill_surface()
                                })
                                .border_1()
                                .border_color(if active {
                                    colors::white()
                                } else {
                                    colors::border_faint()
                                })
                                .text_center()
                                .text_size(px(crate::ui::theme::ft(11.5)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if active {
                                    colors::black()
                                } else {
                                    colors::text_secondary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.touch_activity();
                                    this.update_sub_style(|s| s.size = sz, cx);
                                }))
                                .child(sz.label())
                        }),
                    )),
            )
            // Background preset
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section_label(tr("BACKGROUND")))
                    .child(div().grid().grid_cols(2).gap(px(6.)).children(
                        SubtitleBgStyle::all().into_iter().map(|bg_mode| {
                            let active = sub_style.background == bg_mode;
                            div()
                                .id(SharedString::from(format!("ip-sub-bg-{}", bg_mode.label())))
                                .cursor(CursorStyle::PointingHand)
                                .py(px(6.))
                                .px(px(8.))
                                .rounded(px(8.))
                                .bg(if active {
                                    colors::white()
                                } else {
                                    colors::pill_surface()
                                })
                                .border_1()
                                .border_color(if active {
                                    colors::white()
                                } else {
                                    colors::border_faint()
                                })
                                .text_center()
                                .text_size(px(crate::ui::theme::ft(11.5)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if active {
                                    colors::black()
                                } else {
                                    colors::text_secondary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.touch_activity();
                                    this.update_sub_style(|s| s.background = bg_mode, cx);
                                }))
                                .child(bg_mode.label())
                        }),
                    )),
            )
            // Color swatches
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section_label(tr("TEXT COLOR")))
                    .child(div().flex().items_center().gap(px(6.)).children(
                        SubtitleColorPreset::all().into_iter().map(|col| {
                            let active = sub_style.color == col;
                            div()
                                .id(SharedString::from(format!("ip-sub-col-{}", col.label())))
                                .flex_1()
                                .cursor(CursorStyle::PointingHand)
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(if active {
                                    gpui::rgba(0xFFFFFF22).into()
                                } else {
                                    colors::pill_surface()
                                })
                                .border_1()
                                .border_color(if active {
                                    colors::white()
                                } else {
                                    colors::border_faint()
                                })
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(4.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.touch_activity();
                                    this.update_sub_style(|s| s.color = col, cx);
                                }))
                                .child(
                                    div()
                                        .size(px(14.))
                                        .rounded(radii::pill())
                                        .bg(gpui::rgb(col.preview_rgb()))
                                        .border_1()
                                        .border_color(gpui::rgba(0xFFFFFF44)),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::ui::theme::ft(10.)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(if active {
                                            colors::white()
                                        } else {
                                            colors::text_muted()
                                        })
                                        .child(col.label()),
                                )
                        }),
                    )),
            )
            // Visual mini preview
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(gpui::rgba(0x09090CB8))
                    .border_1()
                    .border_color(colors::border_faint())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(preview_bg)
                            .text_size(px(preview_sz))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(preview_text_col)
                            .child(tr("Sample subtitle preview")),
                    ),
            )
    }

    fn render_audio_speed_popover(
        &self,
        snap: &PlayerSnapshot,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let audio_tracks: Vec<PlayerTrack> = snap
            .tracks
            .iter()
            .filter(|t| t.track_type == "audio")
            .cloned()
            .collect();

        div()
            .id("ip-audio-popover")
            .absolute()
            .bottom(px(metrics.s(102.)))
            .right(px(metrics.s(28.)))
            .w(px(metrics.s(352.)))
            .max_h(px(metrics.s(480.)))
            .overflow_y_scroll()
            .p(px(16.))
            .rounded(radii::modal())
            .bg(gpui::rgba(0x131317F2))
            .border_1()
            .border_color(colors::border_medium())
            .shadow_2xl()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(crate::ui::theme::ft(13.5)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::white())
                            .child(icon(IconName::Settings, 15., colors::white()))
                            .child(tr("Audio & Playback")),
                    )
                    .child(
                        div()
                            .id("ip-aud-pop-close")
                            .cursor(CursorStyle::PointingHand)
                            .size(px(26.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.audio_menu_open = false;
                                cx.notify();
                            }))
                            .child(icon(IconName::X, 13., colors::text_muted())),
                    ),
            )
            // Playback Speed
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section_label(tr("PLAYBACK SPEED")))
                    .child(div().grid().grid_cols(5).gap(px(5.)).children(
                        [0.75_f64, 1.0, 1.25, 1.5, 2.0].into_iter().map(|spd| {
                            let active = (snap.speed - spd).abs() < 0.05;
                            let label = if (spd - 1.0).abs() < 0.01 {
                                "1x".to_string()
                            } else {
                                format!("{}x", spd)
                            };
                            div()
                                .id(SharedString::from(format!("ip-speed-{}", spd)))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(if active {
                                    colors::white()
                                } else {
                                    colors::pill_surface()
                                })
                                .border_1()
                                .border_color(if active {
                                    colors::white()
                                } else {
                                    colors::border_faint()
                                })
                                .text_center()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(crate::ui::theme::ft(11.)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if active {
                                    colors::black()
                                } else {
                                    colors::text_secondary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.touch_activity();
                                    if let Some(sess) = this.session.as_ref() {
                                        sess.player.set_speed(spd);
                                    }
                                    cx.notify();
                                }))
                                .child(label)
                        }),
                    )),
            )
            // Audio Tracks
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section_label(tr("AUDIO TRACK")))
                    .when(audio_tracks.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .text_color(colors::text_muted())
                                .child(tr("Default audio track")),
                        )
                    })
                    .children(audio_tracks.into_iter().map(|t| {
                        let active = t.selected;
                        let tid = t.id.to_string();
                        let label = format_track_label(tr("Audio"), &t);
                        div()
                            .id(SharedString::from(format!("ip-aid-{}", t.id)))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .bg(if active {
                                gpui::rgba(0xFFFFFF1E).into()
                            } else {
                                colors::pill_surface()
                            })
                            .border_1()
                            .border_color(if active {
                                gpui::rgba(0xFFFFFF44).into()
                            } else {
                                colors::border_faint()
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(if active {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                colors::white()
                            } else {
                                colors::text_secondary()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.touch_activity();
                                if let Some(sess) = this.session.as_ref() {
                                    sess.player.set_audio_track(&tid);
                                }
                                cx.notify();
                            }))
                            .child(div().min_w_0().truncate().child(ellipsis(label)))
                            .when(active, |d| {
                                d.child(icon(IconName::Check, 13., colors::white()))
                            })
                    })),
            )
            // Quick Stream Info trigger
            .child(
                div()
                    .id("ip-aud-open-info")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(colors::pill_surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .hover(|s| s.bg(colors::pill_hover()))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(crate::ui::theme::ft(12.)))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(colors::white())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.touch_activity();
                        this.audio_menu_open = false;
                        this.info_panel_open = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon(IconName::Info, 14., colors::text_secondary()))
                            .child(tr("Stream & File Info (I)")),
                    )
                    .child(icon(IconName::ChevronRight, 13., colors::text_muted())),
            )
    }

    fn render_episodes_drawer(
        &self,
        metrics: &theme::DisplayMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current_server = self
            .session
            .as_ref()
            .and_then(|s| s.item.origin_server_id.clone());
        let current_ep_id = self
            .session
            .as_ref()
            .map(|s| s.item.id.clone())
            .unwrap_or_default();
        let active_season = self
            .drawer_season_id
            .as_ref()
            .and_then(|sid| self.seasons.iter().find(|s| &s.key() == sid))
            .or_else(|| self.seasons.first());
        let active_sid = active_season
            .map(SeasonItem::key)
            .or_else(|| self.drawer_season_id.clone())
            .unwrap_or_default();
        let season_label = active_season
            .map(|s| s.name.clone())
            .unwrap_or_else(|| tr("Season 1").to_string());

        let episodes = self
            .episodes_by_season
            .get(&active_sid)
            .cloned()
            .unwrap_or_default();

        let sh = self.episodes_scroll.clone();
        let cur_x = f32::from(sh.offset().x);
        let max_w = f32::from(sh.max_offset().width).max(0.0);
        let at_start = cur_x >= -2.0;
        let at_end = max_w <= 2.0 || -cur_x >= max_w - 2.0;

        let card_w = metrics.s(236.);
        let card_h = metrics.s(133.);
        let chev_sz = metrics.s(34.);

        div()
            .id("ip-episodes-drawer")
            .absolute()
            .bottom(px(metrics.s(102.)))
            .left(px(metrics.s(28.)))
            .right(px(metrics.s(28.)))
            .p(px(metrics.s(16.)))
            .rounded(radii::modal())
            .bg(gpui::rgba(0x111115E6))
            .border_1()
            .border_color(gpui::rgba(0xFFFFFF18))
            .shadow_2xl()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(metrics.s(12.)))
            // Header: Season dropdown + episode count
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("ip-ep-season-trigger")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(8.))
                                    .bg(gpui::rgba(0xFFFFFF12))
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF1E)))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(crate::ui::theme::ft(13.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.touch_activity();
                                        this.season_dropdown_open = !this.season_dropdown_open;
                                        cx.notify();
                                    }))
                                    .child(season_label)
                                    .when(self.seasons.len() > 1, |d| {
                                        d.child(icon(
                                            IconName::ChevronDown,
                                            13.,
                                            colors::text_muted(),
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(11.5)))
                                    .text_color(colors::text_muted())
                                    .child(if self.episodes_loading {
                                        tr("Loading episodes...").to_string()
                                    } else {
                                        trf("{} episodes", &[&episodes.len()])
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("ip-ep-drawer-close")
                            .cursor(CursorStyle::PointingHand)
                            .size(px(28.))
                            .rounded(radii::pill())
                            .bg(colors::pill_surface())
                            .hover(|s| s.bg(colors::pill_hover()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.episodes_drawer_open = false;
                                this.season_dropdown_open = false;
                                cx.notify();
                            }))
                            .child(icon(IconName::X, 13., colors::text_muted())),
                    )
                    // Season picker popover (deferred so episode carousel doesn't paint over it)
                    .when(
                        self.season_dropdown_open && !self.seasons.is_empty(),
                        |hdr| {
                            hdr.child(
                                gpui::deferred(
                                    div()
                                        .id("ip-ep-season-menu")
                                        .absolute()
                                        .top(px(34.))
                                        .left_0()
                                        .w(px(210.))
                                        .max_h(px(210.))
                                        .overflow_y_scroll()
                                        .p(px(6.))
                                        .rounded(px(10.))
                                        .bg(gpui::rgba(0x16161CF8))
                                        .border_1()
                                        .border_color(colors::border_medium())
                                        .shadow_2xl()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .children(self.seasons.iter().map(|s| {
                                            let sid = s.key();
                                            let is_cur = sid == active_sid;
                                            div()
                                                .id(SharedString::from(format!("ip-ep-s-{}", sid)))
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(10.))
                                                .py(px(6.))
                                                .rounded(px(7.))
                                                .bg(if is_cur {
                                                    gpui::rgba(0xFFFFFF1F)
                                                } else {
                                                    gpui::rgba(0xFFFFFF00)
                                                })
                                                .hover(|st| st.bg(gpui::rgba(0xFFFFFF16)))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(if is_cur {
                                                    gpui::FontWeight::BOLD
                                                } else {
                                                    gpui::FontWeight::MEDIUM
                                                })
                                                .text_color(colors::white())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.touch_activity();
                                                    this.load_drawer_season(sid.clone(), cx);
                                                }))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .child(ellipsis(s.name.clone())),
                                                )
                                                .when(is_cur, |d| {
                                                    d.child(icon(
                                                        IconName::Check,
                                                        12.,
                                                        colors::white(),
                                                    ))
                                                })
                                        })),
                                )
                                .with_priority(3),
                            )
                        },
                    ),
            )
            // Episode Horizontal Carousel Strip with smooth < / > chevrons & zero scrollbar
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    // Left smooth scroll chevron
                    .child({
                        let sh_prev = sh.clone();
                        div()
                            .id("ip-ep-scroll-prev")
                            .cursor(if at_start {
                                CursorStyle::Arrow
                            } else {
                                CursorStyle::PointingHand
                            })
                            .size(px(chev_sz))
                            .rounded(radii::pill())
                            .bg(gpui::rgba(0xFFFFFF12))
                            .hover(|s| s.bg(gpui::rgba(0xFFFFFF22)))
                            .opacity(if at_start { 0.35 } else { 1.0 })
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .on_click(move |_, window, cx| {
                                transitions::animate_horizontal_scroll(
                                    "ip-ep-scroll",
                                    sh_prev.clone(),
                                    -680.0,
                                    380,
                                    window,
                                    cx,
                                );
                            })
                            .child(icon(IconName::ChevronLeft, metrics.s(18.), colors::white()))
                    })
                    // Scrollable cards row
                    .child(
                        div()
                            .id("ip-ep-cards-track")
                            .flex_1()
                            .min_w_0()
                            .map(|row| {
                                transitions::horizontal_strip(
                                    row,
                                    &self.episodes_scroll,
                                    "ip-ep-scroll",
                                )
                            })
                            .flex()
                            .flex_row()
                            .gap(px(12.))
                            .when(episodes.is_empty() && !self.episodes_loading, |row| {
                                row.child(
                                    div()
                                        .py(px(36.))
                                        .px(px(16.))
                                        .text_size(px(crate::ui::theme::ft(12.5)))
                                        .text_color(colors::text_muted())
                                        .child(tr("No episodes found for this season.")),
                                )
                            })
                            .children(episodes.into_iter().map(|ep| {
                                let is_now =
                                    ep.has_origin(current_server.as_deref(), &current_ep_id);
                                let sn = ep.season_number.unwrap_or(1);
                                let en = ep.episode_number.unwrap_or(1);
                                let badge_txt = if is_now {
                                    trf("S{}E{} • Now Playing", &[&sn, &en])
                                } else {
                                    format!("S{}E{}", sn, en)
                                };
                                let thumb = ep
                                    .thumb_url
                                    .clone()
                                    .filter(|u| !u.is_empty())
                                    .unwrap_or_else(|| {
                                        if !ep.backdrop_url.is_empty() {
                                            ep.backdrop_url.clone()
                                        } else {
                                            ep.poster_url.clone()
                                        }
                                    });
                                let snippet = if ep.overview.trim().is_empty() {
                                    tr("Click to watch episode").to_string()
                                } else {
                                    truncate_text_at_word(&ep.overview, 82)
                                };
                                let prog_pct =
                                    match (ep.playback_position_seconds, ep.total_duration_seconds)
                                    {
                                        (Some(p), Some(tot)) if tot > 10 && p > 5 => {
                                            Some((p as f32 / tot as f32).clamp(0.03, 1.0))
                                        }
                                        _ => None,
                                    };
                                let ep_switch = ep.clone();
                                let card_id = format!("ip-ep-card-{}", ep.id);

                                div()
                                    .id(SharedString::from(card_id))
                                    .w(px(card_w))
                                    .flex_shrink_0()
                                    .cursor(CursorStyle::PointingHand)
                                    .flex()
                                    .flex_col()
                                    .gap(px(metrics.s(7.)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.switch_to_episode(ep_switch.clone(), Some(window), cx);
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .w(px(card_w))
                                            .h(px(card_h))
                                            .rounded(px(10.))
                                            .overflow_hidden()
                                            .bg(colors::card_placeholder())
                                            .border_1()
                                            .border_color(if is_now {
                                                colors::white()
                                            } else {
                                                colors::border_subtle()
                                            })
                                            .child(
                                                img(SharedUri::from(thumb))
                                                    .id(SharedString::from(format!(
                                                        "ip-ep-thumb-{}",
                                                        ep.id
                                                    )))
                                                    .size_full()
                                                    .object_fit(ObjectFit::Cover),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top(px(8.))
                                                    .left(px(8.))
                                                    .px(px(8.))
                                                    .py(px(2.5))
                                                    .rounded(px(5.))
                                                    .bg(if is_now {
                                                        colors::white()
                                                    } else {
                                                        gpui::rgba(0x000000B8).into()
                                                    })
                                                    .text_size(px(metrics.t(11.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(if is_now {
                                                        colors::black()
                                                    } else {
                                                        colors::white()
                                                    })
                                                    .child(badge_txt),
                                            )
                                            .when_some(prog_pct, |box_d, pct| {
                                                box_d.child(
                                                    div()
                                                        .absolute()
                                                        .bottom_0()
                                                        .left_0()
                                                        .right_0()
                                                        .h(px(3.5))
                                                        .bg(gpui::rgba(0xFFFFFF2E))
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(gpui::relative(pct))
                                                                .bg(colors::white()),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(metrics.t(13.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::white())
                                            .child(ellipsis(ep.title)),
                                    )
                                    .child(
                                        div()
                                            .h(px(metrics.s(32.)))
                                            .overflow_hidden()
                                            .text_size(px(metrics.t(11.5)))
                                            .line_height(px(metrics.lh(15.5)))
                                            .text_color(colors::text_muted())
                                            .child(snippet),
                                    )
                            })),
                    )
                    // Right smooth scroll chevron
                    .child({
                        let sh_next = sh;
                        div()
                            .id("ip-ep-scroll-next")
                            .cursor(if at_end {
                                CursorStyle::Arrow
                            } else {
                                CursorStyle::PointingHand
                            })
                            .size(px(chev_sz))
                            .rounded(radii::pill())
                            .bg(gpui::rgba(0xFFFFFF12))
                            .hover(|s| s.bg(gpui::rgba(0xFFFFFF22)))
                            .opacity(if at_end { 0.35 } else { 1.0 })
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .on_click(move |_, window, cx| {
                                transitions::animate_horizontal_scroll(
                                    "ip-ep-scroll",
                                    sh_next.clone(),
                                    680.0,
                                    380,
                                    window,
                                    cx,
                                );
                            })
                            .child(icon(
                                IconName::ChevronRight,
                                metrics.s(18.),
                                colors::white(),
                            ))
                    }),
            )
            .with_animation(
                "ip-ep-drawer-fade",
                Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_out_quint()),
                |el, delta| el.opacity(delta),
            )
    }
}

fn render_paused_showcase(
    item: &MediaItem,
    jelly_sess: Option<&crate::backend::models::JellyfinSession>,
    metrics: &theme::DisplayMetrics,
) -> impl IntoElement {
    let is_episode = item
        .media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Episode"))
        .unwrap_or(false)
        || (item.series_title.is_some() && item.episode_number.is_some());

    let display_brand = if is_episode {
        item.series_title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| item.title.clone())
    } else {
        item.title.clone()
    };

    let candidate_logo = item.logo_url.clone().filter(|u| !u.is_empty()).or_else(|| {
        if is_episode {
            let sid = item.series_id.as_deref()?;
            let sess = jelly_sess?;
            Some(build_image_url(
                &sess.server_url,
                sid,
                "Logo",
                None,
                Some(900),
                Some(92),
            ))
        } else {
            None
        }
    });

    let year_opt = if item.year > 0 {
        Some(item.year.to_string())
    } else {
        item.premiere_date
            .as_deref()
            .and_then(|d| d.get(..4))
            .map(|y| y.to_string())
    };
    let ep_tag = if is_episode {
        Some(format!(
            "S{} E{}",
            item.season_number.unwrap_or(1),
            item.episode_number.unwrap_or(1)
        ))
    } else if item.duration_minutes > 0 {
        Some(format_runtime_hm(item.duration_minutes))
    } else {
        None
    };
    let official_badge = item
        .official_rating
        .clone()
        .filter(|r| !r.trim().is_empty());
    let overview = if item.overview.trim().is_empty() {
        None
    } else {
        Some(truncate_text_at_word(&item.overview, 230))
    };

    let upper_brand = display_brand.to_uppercase();
    let fb_max_w = metrics.s(620.);
    let fb_text_sz = metrics.s(54.);
    let fb_line_h = metrics.s(58.);
    let brand_fallback = {
        let txt = upper_brand.clone();
        move || {
            div()
                .max_w(px(fb_max_w))
                .text_size(px(fb_text_sz))
                .line_height(px(fb_line_h))
                .font_weight(gpui::FontWeight::BLACK)
                .text_color(colors::white())
                .child(txt.clone())
                .into_any_element()
        }
    };

    let logo_max_w = metrics.s(540.);
    let logo_box_h = metrics.s(142.);
    let logo_img_h = metrics.s(138.);

    div()
        .id("ip-pause-showcase")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        // Left soft cinematic scrim for readability over paused frame
        .bg(linear_gradient(
            90.0,
            linear_color_stop(gpui::rgba(0x000000D8), 0.0),
            linear_color_stop(gpui::rgba(0x00000000), 0.65),
        ))
        .child(
            div()
                .pl(px(metrics.s(64.)))
                .pr(px(metrics.s(32.)))
                .max_w(px(metrics.s(720.)))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(metrics.s(14.)))
                // Brand ClearLogo or Bold Display Title
                .child(match candidate_logo {
                    Some(logo_uri) => {
                        let loading_fb = brand_fallback.clone();
                        let err_fb = brand_fallback;
                        div()
                            .max_w(px(metrics.s(560.)))
                            .h(px(logo_box_h))
                            .flex()
                            .items_end()
                            .justify_start()
                            .overflow_hidden()
                            .child(
                                img(SharedUri::from(logo_uri))
                                    .id(SharedString::from(format!("ip-pause-logo-{}", item.id)))
                                    .h(px(logo_img_h))
                                    .max_w(px(logo_max_w))
                                    .object_fit(ObjectFit::Contain)
                                    .with_loading(loading_fb)
                                    .with_fallback(err_fb),
                            )
                            .into_any_element()
                    }
                    None => brand_fallback(),
                })
                // Episode title (or secondary line)
                .when(is_episode, |col| {
                    col.child(
                        div()
                            .text_size(px(metrics.t(26.)))
                            .line_height(px(metrics.lh(30.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::white())
                            .child(item.title.clone()),
                    )
                })
                // Metadata row (Year · ★ Rating · [OfficialRating] · S1 E8)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(metrics.s(10.)))
                        .text_size(px(metrics.t(16.)))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(colors::text_secondary())
                        .when_some(year_opt, |row, y| row.child(y))
                        .when_some(item.community_rating, |row, score| {
                            row.child("•").child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(metrics.s(5.)))
                                    .text_color(colors::white())
                                    .child(icon(
                                        IconName::StarFilled,
                                        metrics.s(15.),
                                        colors::amber_light(),
                                    ))
                                    .child(format!("{:.1}", score)),
                            )
                        })
                        .when_some(official_badge, |row, rating| {
                            row.child(
                                div()
                                    .px(px(metrics.s(8.)))
                                    .py(px(metrics.s(2.5)))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(colors::border_medium())
                                    .text_size(px(metrics.t(13.5)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::white())
                                    .child(rating),
                            )
                        })
                        .when_some(ep_tag, |row, tag| {
                            row.child("•")
                                .child(div().text_color(colors::text_secondary()).child(tag))
                        }),
                )
                // Synopsis
                .when_some(overview, |col, ov| {
                    col.child(
                        div()
                            .pt(px(metrics.s(4.)))
                            .max_w(px(metrics.s(640.)))
                            .text_size(px(metrics.t(16.5)))
                            .line_height(px(metrics.lh(24.)))
                            .text_color(gpui::rgba(0xFFFFFFCC))
                            .child(ov),
                    )
                }),
        )
        .with_animation(
            "ip-pause-showcase-anim",
            Animation::new(Duration::from_millis(320)).with_easing(gpui::ease_out_quint()),
            |el, delta| el.opacity(delta),
        )
}

fn render_stream_info_popover(
    s_info: &InbuiltPlaybackSession,
    snap: &PlayerSnapshot,
    cache_mb: &str,
    metrics: &theme::DisplayMetrics,
    cx: &mut Context<InbuiltPlayerView>,
) -> impl IntoElement {
    let item = &s_info.item;
    let src = item.media_sources.as_ref().and_then(|list| {
        s_info
            .source_id
            .as_deref()
            .and_then(|sid| list.iter().find(|m| m.id == sid))
            .or_else(|| list.first())
    });
    let tracks = src
        .map(|s| s.media_streams.as_slice())
        .or(item.media_streams.as_deref())
        .unwrap_or(&[]);
    let vid_track = tracks
        .iter()
        .find(|t| t.stream_type.eq_ignore_ascii_case("Video"));
    let aud_track = tracks
        .iter()
        .find(|t| t.stream_type.eq_ignore_ascii_case("Audio"));

    let st = &snap.stats;
    let container = st
        .file_format
        .as_deref()
        .map(|f| f.split(',').next().unwrap_or(f).to_uppercase())
        .or_else(|| {
            src.and_then(|s| s.container.as_ref())
                .map(|c| c.to_uppercase())
        })
        .unwrap_or_else(|| "—".into());
    let video_codec = st
        .video_codec
        .as_deref()
        .map(|c| c.to_uppercase())
        .or_else(|| vid_track.map(|v| v.codec.to_uppercase()))
        .unwrap_or_else(|| "—".into());
    let resolution = match (
        st.video_width
            .or_else(|| vid_track.and_then(|v| v.width.map(|w| w as i64))),
        st.video_height
            .or_else(|| vid_track.and_then(|v| v.height.map(|h| h as i64))),
    ) {
        (Some(w), Some(h)) => format!("{}×{}", w, h),
        _ if !item.resolution.is_empty() => item.resolution.clone(),
        _ => "—".into(),
    };
    let fps_str = st
        .video_fps
        .filter(|f| *f > 1.0)
        .map(|f| format!("{:.3} fps", f))
        .unwrap_or_else(|| "—".into());
    let hdr_str = match (st.video_primaries.as_deref(), st.video_gamma.as_deref()) {
        (Some(p), Some(g)) => {
            if p.contains("2020") || g.contains("pq") || g.contains("hlg") {
                format!("HDR ({} / {})", p.to_uppercase(), g.to_uppercase())
            } else {
                format!("SDR ({} / {})", p.to_uppercase(), g.to_uppercase())
            }
        }
        _ if item.resolution.contains("HDR") => "HDR -> sRGB".into(),
        _ => "SDR".into(),
    };
    let hwdec = st
        .hwdec_current
        .as_deref()
        .map(|h| {
            if h == "no" {
                tr("Software CPU").to_string()
            } else {
                h.to_uppercase()
            }
        })
        .unwrap_or_else(|| "Auto".into());
    let audio_codec = st
        .audio_codec
        .as_deref()
        .map(|c| c.to_uppercase())
        .or_else(|| aud_track.map(|a| a.codec.to_uppercase()))
        .unwrap_or_else(|| item.audio_codec.clone());
    let audio_detail = match (st.audio_channels, st.audio_samplerate) {
        (Some(ch), Some(sr)) => format!("{} • {}ch • {} Hz", audio_codec, ch, sr),
        (Some(ch), None) => format!("{} • {}ch", audio_codec, ch),
        _ => audio_codec,
    };
    let file_size_str = format_bytes(st.file_size_bytes.or_else(|| src.and_then(|s| s.size)));
    let bitrate_str = format_kbps(
        st.video_bitrate
            .or_else(|| src.and_then(|s| s.bitrate))
            .or_else(|| vid_track.and_then(|v| v.bit_rate)),
    );
    let cache_ahead = trf(
        "{}s buffered",
        &[&format!("{:.1}", snap.cache_duration_secs)],
    );
    let cache_mem = st
        .cache_fw_bytes
        .filter(|&b| b > 0)
        .map(|b| trf("{} / {} MB max", &[&format_bytes(Some(b)), &cache_mb]))
        .unwrap_or_else(|| trf("{} MB max", &[&cache_mb]));
    let premiere = item
        .premiere_date
        .as_deref()
        .map(|date| format_date_ymd(Some(date)))
        .filter(|date| !date.is_empty())
        .unwrap_or_else(|| {
            if item.year > 0 {
                item.year.to_string()
            } else {
                "—".into()
            }
        });
    let date_added = item
        .date_created
        .as_deref()
        .map(|date| format_date_ymd(Some(date)))
        .filter(|date| !date.is_empty())
        .unwrap_or_else(|| "—".into());
    let drops = match (st.dropped_frames, st.decoder_dropped_frames) {
        (Some(vo), Some(dec)) => format!("{} vo / {} dec", vo, dec),
        (Some(vo), None) => trf("{} frames", &[&vo]),
        _ => tr("0 frames").into(),
    };
    let network_tag = if s_info.is_downloaded {
        tr("This Device")
    } else if s_info.server_is_local {
        tr("Local LAN")
    } else {
        tr("Remote HTTPS")
    };
    let file_path = if s_info.is_downloaded {
        tr("Encrypted offline download").into()
    } else {
        src.and_then(|s| s.path.clone())
            .unwrap_or_else(|| crate::backend::normalizer::redact_url_token(&s_info.stream_url))
    };
    let path_copy = file_path.clone();
    let max_pop_h = (metrics.vh - metrics.s(78.) - metrics.s(112.))
        .max(200.)
        .min(metrics.s(560.));

    div()
        .id("ip-info-popover")
        .absolute()
        .top(px(metrics.s(78.)))
        .right(px(metrics.s(28.)))
        .w(px(metrics
            .s(430.)
            .min((metrics.vw - metrics.s(56.)).max(280.))))
        .max_h(px(max_pop_h))
        .overflow_y_scroll()
        .p(px(16.))
        .rounded(radii::modal())
        .bg(gpui::rgba(0x111116F2))
        .border_1()
        .border_color(colors::border_medium())
        .shadow_2xl()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .gap(px(12.))
        // Header + DirectPlay badge
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(IconName::Activity, 15., colors::white()))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(13.5)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(colors::white())
                                .child(tr("Playback & File Info")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.5))
                                .rounded(radii::pill())
                                .bg(colors::emerald_tint())
                                .border_1()
                                .border_color(colors::emerald_border())
                                .font_family(theme::FONT_MONO)
                                .text_size(px(crate::ui::theme::ft(10.)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(colors::emerald_light())
                                .child(s_info.stream_method_label.clone()),
                        )
                        .child(
                            div()
                                .id("ip-info-close")
                                .cursor(CursorStyle::PointingHand)
                                .size(px(26.))
                                .rounded(radii::pill())
                                .bg(colors::pill_surface())
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.info_panel_open = false;
                                    cx.notify();
                                }))
                                .child(icon(IconName::X, 13., colors::text_muted())),
                        ),
                ),
        )
        // Specs Grid
        .child(
            div()
                .p(px(12.))
                .rounded(px(10.))
                .bg(colors::surface())
                .border_1()
                .border_color(colors::border_faint())
                .grid()
                .grid_cols(2)
                .gap(px(10.))
                .child(info_cell(
                    tr("PLAYBACK METHOD"),
                    s_info.stream_method_label.clone(),
                ))
                .child(info_cell(tr("ENDPOINT"), network_tag.to_string()))
                .child(info_cell(tr("CONTAINER"), container))
                .child(info_cell(tr("RESOLUTION"), resolution))
                .child(info_cell(tr("VIDEO CODEC"), video_codec))
                .child(info_cell(tr("FRAME RATE"), fps_str))
                .child(info_cell(tr("COLOR & RANGE"), hdr_str))
                .child(info_cell(tr("HW DECODER"), hwdec))
                .child(info_cell(tr("AUDIO STREAM"), audio_detail))
                .child(info_cell(tr("VIDEO BITRATE"), bitrate_str))
                .child(info_cell(tr("CACHE AHEAD"), cache_ahead))
                .child(info_cell(tr("BUFFER MEMORY"), cache_mem))
                .child(info_cell(tr("FILE SIZE"), file_size_str))
                .child(info_cell(tr("DROPPED FRAMES"), drops))
                .child(info_cell(tr("RELEASE / AIRED"), premiere))
                .child(info_cell(tr("ADDED TO SERVER"), date_added)),
        )
        // Media File Path + Copy button
        .child(
            div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(gpui::rgba(0x09090CE0))
                .border_1()
                .border_color(colors::border_faint())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(crate::ui::theme::ft(10.5)))
                        .text_color(colors::text_muted())
                        .truncate()
                        .child(ellipsis(file_path)),
                )
                .when(!s_info.is_downloaded, |path_row| {
                    path_row.child(
                        div()
                            .id("ip-info-copy-path")
                            .flex_shrink_0()
                            .cursor(CursorStyle::PointingHand)
                            .size(px(26.))
                            .rounded(px(6.))
                            .bg(colors::pill_surface())
                            .hover(|s| s.bg(colors::pill_hover()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(path_copy.clone()));
                                this.app_state.update(cx, |s, cx| {
                                    s.show_toast(tr("Copied stream file path"), false, cx);
                                });
                            }))
                            .child(icon(IconName::Copy, 12., colors::text_secondary())),
                    )
                }),
        )
}

// ── Floating Always-On-Top Picture-in-Picture Window ────────────────────────────

pub struct InbuiltPipView {
    app_state: Entity<CrustyFinState>,
    focus_handle: FocusHandle,
    session: Option<InbuiltPlaybackSession>,
    main_win_handle: AnyWindowHandle,
    current_frame: Option<Arc<RenderImage>>,
    last_frame_seq: u64,
    snapshot: PlayerSnapshot,
    viewport_px: Rc<Cell<(u32, u32)>>,
    seek_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging_seek: bool,
    transferred_back: bool,
    is_closed: bool,
    /// A left press on the picture or the controls bar, until it either moves far enough to move
    /// the window or comes up as a click.
    press: Option<PipPress>,
    /// Whether it was paused before the last click on the picture toggled it, and when, to put
    /// back if that click turns out to be the first of a double-click. Only a double-click that
    /// follows such a click returns to the full player.
    pre_click_paused: Option<(bool, Instant)>,
    /// When the pointer last moved over the window.
    pointer_moved_at: Option<Instant>,
    /// Paused (or played) from the keyboard: the controls don't come up for it.
    quiet_pause: bool,
    /// The last place the pointer moved with the button held and no press pending (see
    /// `drag_picture`).
    moved_from: Option<gpui::Point<Pixels>>,
    /// The video shape the window keeps, once known.
    applied_aspect: Option<f64>,
    /// Whether the window is being kept above others.
    on_top: bool,
    /// The subtitle track `V` turned off, to turn back on.
    last_sub: Option<String>,
    syncplay_group_id: Option<String>,
    syncplay_playlist_item_id: Option<String>,
    syncplay_last_buffering: Option<bool>,
    syncplay_ready_sent: bool,
    optimistic_syncplay_paused: Option<bool>,
    /// A short message over the picture and when it went up.
    message: Option<(SharedString, Instant)>,
    /// Tells `note_placement` each time the window moves or is resized.
    _bounds_sub: Option<Subscription>,
}

/// How far the pointer moves with the button down before a press on the picture moves the window.
const PIP_MOVE_THRESHOLD_PX: f32 = 4.0;

/// A left press in the picture-in-picture window that may yet move it.
#[derive(Clone, Copy)]
struct PipPress {
    at: gpui::Point<Pixels>,
    /// On the picture, where a click plays or pauses; on the controls bar, a click does nothing.
    on_picture: bool,
}

impl InbuiltPipView {
    fn new(
        app_state: Entity<CrustyFinState>,
        session: InbuiltPlaybackSession,
        main_win_handle: AnyWindowHandle,
        applied_aspect: Option<f64>,
        on_top: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let snapshot = session.player.snapshot();
        let focus_handle = cx.focus_handle();
        let initial_pos = session.reporter.initial_position_secs();
        let syncplay_group_id = session
            .syncplay_group
            .as_ref()
            .map(|group| group.group_id.clone());
        let syncplay_playlist_item_id = session.syncplay_playlist_item_id.clone();
        let syncplay_ready_sent = syncplay_group_id.is_some()
            && syncplay_playlist_item_id.is_some()
            && snapshot.file_loaded
            && !snapshot.buffering;

        let mut frames = session.player.subscribe_frames();
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while frames.next().await.is_some() {
                let alive = this
                    .update(cx, |this, cx| {
                        let alive = !this.is_closed && !this.transferred_back;
                        if alive {
                            cx.notify();
                        }
                        alive
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let mut ticks: u64 = 0;
            let mut throttle = LiveReportThrottle::new(initial_pos);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                ticks += 1;
                let mut should_stop = false;
                let updated = this.update(cx, |this, cx| {
                    if this.is_closed || this.transferred_back {
                        should_stop = true;
                        return;
                    }
                    let Some(sess) = this.session.clone() else {
                        should_stop = true;
                        return;
                    };
                    let still_active_pip = this
                        .app_state
                        .read(cx)
                        .active_pip_session
                        .as_ref()
                        .map(|p| Arc::ptr_eq(&p.player, &sess.player))
                        .unwrap_or(false);
                    if !still_active_pip {
                        this.mark_transferred_back(cx);
                        should_stop = true;
                        return;
                    }
                    let syncplay_state = this
                        .app_state
                        .read(cx)
                        .active_pip_session
                        .as_ref()
                        .filter(|active| Arc::ptr_eq(&active.player, &sess.player))
                        .map(|active| {
                            (
                                active
                                    .syncplay_group
                                    .as_ref()
                                    .map(|group| group.group_id.clone()),
                                active.syncplay_playlist_item_id.clone(),
                            )
                        });
                    if let Some((group_id, playlist_item_id)) = syncplay_state
                        && (this.syncplay_group_id != group_id
                            || this.syncplay_playlist_item_id != playlist_item_id)
                    {
                        this.syncplay_group_id = group_id;
                        this.syncplay_playlist_item_id = playlist_item_id;
                        this.syncplay_last_buffering = None;
                        this.syncplay_ready_sent = false;
                        this.optimistic_syncplay_paused = None;
                    }
                    if sess.player.is_stopped() {
                        this.close_pip(None, cx);
                        should_stop = true;
                        return;
                    }
                    let new_seq = sess.player.frame_seq();
                    let snap = sess.player.snapshot();
                    if this.optimistic_syncplay_paused == Some(snap.paused) {
                        this.optimistic_syncplay_paused = None;
                    }
                    if let (Some(playlist_item_id), Some(_)) = (
                        this.syncplay_playlist_item_id.clone(),
                        this.syncplay_group_id.as_ref(),
                    ) {
                        if snap.buffering && this.syncplay_last_buffering != Some(true) {
                            let reported = this.app_state.update(cx, |state, cx| {
                                state.report_syncplay_status_for_item(
                                    &sess.item,
                                    &playlist_item_id,
                                    true,
                                    snap.position_secs,
                                    !snap.paused,
                                    cx,
                                )
                            });
                            if reported {
                                this.syncplay_last_buffering = Some(true);
                            }
                        } else if snap.file_loaded
                            && !snap.buffering
                            && this.syncplay_last_buffering != Some(false)
                        {
                            let initial_ready = !this.syncplay_ready_sent;
                            if initial_ready {
                                this.optimistic_syncplay_paused = Some(true);
                                sess.player.set_paused(true);
                            }
                            let reported = this.app_state.update(cx, |state, cx| {
                                state.report_syncplay_status_for_item(
                                    &sess.item,
                                    &playlist_item_id,
                                    false,
                                    snap.position_secs,
                                    !initial_ready && !snap.paused,
                                    cx,
                                )
                            });
                            if reported {
                                this.syncplay_last_buffering = Some(false);
                                this.syncplay_ready_sent = true;
                            }
                        }
                    }
                    let pos_changed = (snap.position_secs - this.snapshot.position_secs).abs()
                        >= 0.25
                        || snap.paused != this.snapshot.paused
                        || snap.muted != this.snapshot.muted
                        || snap.eof_reached != this.snapshot.eof_reached;
                    this.snapshot = snap.clone();

                    throttle.tick(&sess, &snap, &this.app_state, cx);

                    if snap.eof_reached {
                        this.close_pip(None, cx);
                        should_stop = true;
                        return;
                    }

                    // The window takes a new shape or pin setting when it next draws. Its shape
                    // stops at the widest and tallest, so a video beyond them is compared as that
                    // (else it would never match, and redraw on every tick).
                    let shape_changed = snap
                        .shown_aspect()
                        .map(super::pip_window::window_aspect)
                        .is_some_and(|a| {
                            this.applied_aspect
                                .is_none_or(|b| (a / b - 1.0).abs() > 0.01)
                        });
                    let pin_changed = this.app_state.read(cx).media_prefs.pip_on_top != this.on_top;

                    if new_seq != this.last_frame_seq
                        || pos_changed
                        || shape_changed
                        || pin_changed
                        || ticks.is_multiple_of(6)
                    {
                        cx.notify();
                    }
                });
                // The view is gone (closed, or its window removed): nothing left to poll.
                if should_stop || updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            app_state,
            focus_handle,
            session: Some(session),
            main_win_handle,
            current_frame: None,
            last_frame_seq: 0,
            snapshot,
            viewport_px: Rc::new(Cell::new((464, 261))),
            seek_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            dragging_seek: false,
            transferred_back: false,
            is_closed: false,
            press: None,
            pre_click_paused: None,
            pointer_moved_at: None,
            quiet_pause: false,
            moved_from: None,
            applied_aspect,
            on_top,
            last_sub: None,
            syncplay_group_id,
            syncplay_playlist_item_id,
            syncplay_last_buffering: None,
            syncplay_ready_sent,
            optimistic_syncplay_paused: None,
            message: None,
            _bounds_sub: None,
        }
    }

    /// A media key (the system's media controls) worked the player: like a key, it doesn't bring
    /// up the controls.
    pub fn note_media_key(&mut self) {
        self.quiet_pause = true;
    }

    fn send_syncplay_command(
        &self,
        command: &'static str,
        position_secs: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.session.as_ref().map(|session| session.item.clone()) else {
            return;
        };
        self.app_state.update(cx, |state, cx| {
            state.send_syncplay_command_for_item(&item, command, position_secs, cx);
        });
    }

    fn set_playback_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        let syncplay_active = self.app_state.read(cx).syncplay_group.is_some();
        if syncplay_active {
            self.send_syncplay_command(if paused { "Pause" } else { "Unpause" }, None, cx);
            return;
        }
        if let Some(session) = self.session.as_ref() {
            session.player.set_paused(paused);
        }
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.session.as_ref().map(|session| session.player.clone()) else {
            return;
        };
        if self.app_state.read(cx).syncplay_group.is_some() {
            let paused = self
                .optimistic_syncplay_paused
                .unwrap_or_else(|| player.snapshot().paused);
            self.set_playback_paused(!paused, cx);
        } else {
            player.toggle_pause();
        }
    }

    fn seek_to_position(&mut self, position_secs: f64, cx: &mut Context<Self>) {
        if self.app_state.read(cx).syncplay_group.is_some() {
            self.send_syncplay_command("Seek", Some(position_secs), cx);
            return;
        }
        if let Some(session) = self.session.as_ref() {
            session.player.seek_absolute(position_secs);
        }
    }

    pub fn media_command(
        &mut self,
        command: crate::ui::media_controls::MediaCommand,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::media_controls::MediaCommand;
        let Some(player) = self.session.as_ref().map(|session| session.player.clone()) else {
            return;
        };
        self.quiet_pause = true;
        match command {
            MediaCommand::Play => self.set_playback_paused(false, cx),
            MediaCommand::Pause => self.set_playback_paused(true, cx),
            MediaCommand::PlayPause => self.toggle_playback(cx),
            MediaCommand::Previous => self.seek_to_position(0.0, cx),
            MediaCommand::SeekTo(secs) => self.seek_to_position(secs, cx),
            MediaCommand::SetVolume(percent) => {
                crate::ui::media_controls::set_video_volume(&player, percent)
            }
            MediaCommand::Next | MediaCommand::Raise => {}
            MediaCommand::Stop => {
                self.app_state
                    .update(cx, |state, cx| state.close_active_pip_window(true, cx));
            }
        }
        cx.notify();
    }

    /// The pointer is over the window now: keep the controls up for a while.
    fn note_pointer(&mut self, cx: &mut Context<Self>) {
        let was_moving = self.pointer_recently_moved();
        self.pointer_moved_at = Some(Instant::now());
        self.quiet_pause = false;
        if cfg!(target_os = "macos") && !was_moving {
            cx.notify();
        }
    }

    fn pointer_recently_moved(&self) -> bool {
        self.pointer_moved_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(PIP_POINTER_SHOW_MS))
    }

    /// Remembers where the window is and how big, to open it there next time.
    fn note_placement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_closed || self.transferred_back {
            return;
        }
        let WindowBounds::Windowed(bounds) = window.window_bounds() else {
            return;
        };
        let placement = crate::backend::models::PipPlacement {
            display: window
                .display(cx)
                .and_then(|d| d.uuid().ok())
                .map(|uuid| uuid.to_string()),
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
            screen_px: super::pip_window::screen_px(window),
        };
        self.app_state
            .update(cx, |state, cx| state.note_pip_placement(placement, cx));
    }

    /// Gives the window the video's shape when it becomes known or changes, and applies the
    /// "keep on top" setting when it changes (from the pin button or Settings).
    fn sync_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(aspect) = self
            .snapshot
            .shown_aspect()
            .map(super::pip_window::window_aspect)
            && self
                .applied_aspect
                .is_none_or(|old| (aspect / old - 1.0).abs() > 0.01)
        {
            self.applied_aspect = Some(aspect);
            super::pip_window::keep_aspect(window, aspect);
            let vp = window.viewport_size();
            let area = f64::from(f32::from(vp.width)) * f64::from(f32::from(vp.height));
            let (w, h) = super::pip_window::size_for(aspect, area);
            // Whole points: macOS rounds a fraction up, and the window would creep larger with
            // each change of shape.
            super::pip_window::resize_on_screen(window, (w.round(), h.round()), cx);
        }
        let on_top = self.app_state.read(cx).media_prefs.pip_on_top;
        if on_top != self.on_top {
            self.on_top = on_top;
            super::pip_window::set_on_top(window, on_top);
        }
    }

    fn toggle_on_top(&mut self, cx: &mut Context<Self>) {
        self.app_state.update(cx, |state, cx| {
            state.media_prefs.pip_on_top = !state.media_prefs.pip_on_top;
            state.save_media_prefs();
            cx.notify();
        });
        cx.notify();
    }

    /// A left press on the picture: a double-click returns to the full player; anything else waits
    /// to see whether it is a click (play/pause) or a drag (moves the window).
    fn press_picture(
        &mut self,
        ev: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        // The desktop counts presses close together anywhere in the window, including one that
        // started a move or was on the controls bar; only a click on the picture just before
        // makes this a double-click on it.
        let first_click = self
            .pre_click_paused
            .take()
            .filter(|(_, at)| at.elapsed() < super::pip_window::double_click_time());
        if ev.click_count >= 2
            && let Some((was_paused, _)) = first_click
        {
            self.press = None;
            // The first click of the two paused or resumed it: undo that.
            self.set_playback_paused(was_paused, cx);
            self.expand_to_full(window, cx);
            return;
        }
        self.press = Some(PipPress {
            at: ev.position,
            on_picture: true,
        });
    }

    /// A left press on the controls bar, between its buttons: it can move the window too.
    fn press_controls_bar(&mut self, ev: &gpui::MouseDownEvent, window: &mut Window) {
        self.focus_handle.focus(window);
        self.pre_click_paused = None;
        self.press = Some(PipPress {
            at: ev.position,
            on_picture: false,
        });
    }

    fn drag_picture(
        &mut self,
        ev: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // On macOS GPUI repeats the last move made with the button held until it sees the button
        // come up, which the system can keep from it after moving the window; a repeat of that is
        // not the pointer moving. Moves with the button held while nothing is pressed here (the
        // last few before the move began, and any repeats) are where those repeats come from.
        let Some(press) = self.press else {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.moved_from = Some(ev.position);
            }
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.press = None;
            return;
        }
        if self.moved_from == Some(ev.position) {
            return;
        }
        let d = ev.position - press.at;
        if f32::from(d.x).hypot(f32::from(d.y)) >= PIP_MOVE_THRESHOLD_PX {
            self.press = None;
            self.pre_click_paused = None;
            self.moved_from = Some(ev.position);
            super::pip_window::begin_move(window, cx);
        }
    }

    fn release_picture(&mut self, cx: &mut Context<Self>) {
        let Some(press) = self.press.take() else {
            return;
        };
        if press.on_picture
            && let Some(sess) = self.session.as_ref()
        {
            self.pre_click_paused = Some((sess.player.snapshot().paused, Instant::now()));
            self.toggle_playback(cx);
        }
        cx.notify();
    }

    fn pull_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sess) = self.session.as_ref() {
            pull_frame_for_session(
                sess,
                &self.viewport_px,
                &mut self.last_frame_seq,
                &mut self.current_frame,
                window,
                cx,
            );
        }
    }

    fn expand_to_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.transferred_back || self.is_closed {
            return;
        }
        let Some(sess) = self.session.take() else {
            return;
        };
        self.transferred_back = true;
        self.is_closed = true;
        if let Some(img) = self.current_frame.take() {
            cx.drop_image(img, Some(window));
        }
        self.app_state.update(cx, |state, cx| {
            state.activate_inbuilt_session(sess, cx);
        });
        // macOS: the PiP is a non-activating panel, so a click or key on it leaves another app
        // active, and raising the main window alone would leave it behind that app.
        if cfg!(target_os = "macos") {
            cx.activate(true);
        }
        window.remove_window();
    }

    pub fn mark_transferred_back(&mut self, cx: &mut Context<Self>) {
        self.transferred_back = true;
        self.is_closed = true;
        if let Some(img) = self.current_frame.take() {
            cx.drop_image(img, None);
        }
    }

    fn close_pip(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.is_closed {
            return;
        }
        self.is_closed = true;
        let has_win = window.is_some();
        if let Some(img) = self.current_frame.take() {
            cx.drop_image(img, window);
        }
        let mut stale_win = self.app_state.read(cx).active_pip_window;
        if !self.transferred_back
            && let Some(sess) = self.session.take()
        {
            let live_snap = merge_player_snapshot(&self.snapshot, &sess);
            stale_win = self.app_state.update(cx, |state, cx| {
                state.active_pip_session = None;
                let w = state.active_pip_window.take();
                state.pip_release_sub = None;
                sess.player.shutdown();
                state.stop_inbuilt_session(&sess, &live_snap, true, cx);
                cx.notify();
                w
            });
        }
        if !has_win && let Some(h) = stale_win {
            cx.defer(move |app| {
                let _ = h.update(app, |_, win, _| win.remove_window());
            });
        }
    }

    pub fn on_external_window_release(
        &mut self,
        state: &mut CrustyFinState,
        cx: &mut Context<CrustyFinState>,
    ) {
        if self.transferred_back || self.is_closed {
            return;
        }
        self.is_closed = true;
        if let Some(sess) = self.session.take() {
            let live_snap = merge_player_snapshot(&self.snapshot, &sess);
            sess.player.shutdown();
            state.active_pip_session = None;
            state.active_pip_window = None;
            state.pip_release_sub = None;
            state.stop_inbuilt_session(&sess, &live_snap, true, cx);
            cx.notify();
        }
    }

    fn seek_at_mouse_x(&mut self, mouse_x: Pixels) {
        let bounds = self.seek_bar_bounds.get();
        let w = f32::from(bounds.size.width).max(1.0);
        let rel = ((f32::from(mouse_x - bounds.origin.x)) / w).clamp(0.0, 1.0) as f64;
        let dur = self.snapshot.duration_secs.max(0.0);
        if dur > 0.1
            && let Some(sess) = self.session.as_ref()
        {
            sess.player.seek_absolute(rel * dur);
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let sub_lang = self
            .app_state
            .read(cx)
            .media_prefs
            .preferred_subtitle_language
            .clone();
        let syncplay_active = self.app_state.read(cx).syncplay_group.is_some();
        let Some(player) = self.session.as_ref().map(|session| session.player.clone()) else {
            return;
        };
        let said = if syncplay_active {
            match PlaybackKey::of(&ev.keystroke) {
                Some(PlaybackKey::PlayPause) => {
                    self.toggle_playback(cx);
                    Some(None)
                }
                Some(PlaybackKey::Seek(delta)) => {
                    let position = player.snapshot().position_secs + delta;
                    self.seek_to_position(position, cx);
                    Some(Some(seek_message(delta)))
                }
                Some(PlaybackKey::JumpToTenth(tenth)) => {
                    let duration = player.snapshot().duration_secs;
                    (duration > 0.0).then(|| {
                        let position = duration * f64::from(tenth) / 10.0;
                        self.seek_to_position(position, cx);
                        Some(format!(
                            "{} / {}",
                            crate::ui::theme::format_duration_colon(position as i64),
                            crate::ui::theme::format_duration_colon(duration as i64)
                        ))
                    })
                }
                Some(_) => playback_key(&player, &ev.keystroke, &mut self.last_sub, &sub_lang),
                None => None,
            }
        } else {
            playback_key(&player, &ev.keystroke, &mut self.last_sub, &sub_lang)
        };
        if let Some(said) = said {
            self.quiet_pause = true;
            if let Some(text) = said {
                self.message = Some((text.into(), Instant::now()));
                clear_message_later(cx);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let mods = ev.keystroke.modifiers;
        if mods.control || mods.alt || mods.platform || mods.function {
            return;
        }
        match ev.keystroke.key.as_str() {
            // There is no fullscreen picture-in-picture: back to the full player.
            "escape" | "f" => {
                self.expand_to_full(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Focusable for InbuiltPipView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for InbuiltPipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::perf::span(crate::perf::Span::Pip);
        // Keys work as soon as the window is in front, not only after a click on the picture.
        if !self.focus_handle.is_focused(window) {
            self.focus_handle.focus(window);
        }
        self.pull_frame(window, cx);
        self.sync_window(window, cx);
        let snap = self.snapshot.clone();
        // On macOS GPUI counts a window as hovered whenever it is the key one, and this panel is
        // key from the moment it opens, so that would keep its controls up wherever the pointer
        // is. The panel hears the pointer anyway: there its controls show while the pointer moves.
        let pointer_moving = cfg!(target_os = "macos") && self.pointer_recently_moved();
        let window_hovered = !cfg!(target_os = "macos") && window.is_window_hovered();
        let hovered = window_hovered
            || (snap.paused && !self.quiet_pause)
            || self.dragging_seek
            || pointer_moving;
        let on_top = self.on_top;
        let (progress_frac, cached_frac) = compute_seek_fractions(
            snap.position_secs,
            snap.cache_end_secs,
            snap.cache_duration_secs,
            snap.duration_secs,
        );
        let compact_title = self
            .session
            .as_ref()
            .map(|s| s.item.title.clone())
            .unwrap_or_else(|| snap.title.clone());

        div()
            .id("pip-root")
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(gpui::black())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(|this, _, window, cx| {
                    this.expand_to_full(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                // A wheel or two-finger scroll doesn't move the pointer: count it as being here,
                // so the controls (and the mute button's scroll) don't vanish under it.
                this.note_pointer(cx);
                // Anywhere over the picture it turns the volume, as over the mute button (which
                // handles its own scrolls first).
                let step = video_scroll_step(ev.delta);
                if step != 0.0
                    && let Some(sess) = this.session.as_ref()
                {
                    let text = change_volume(&sess.player, step);
                    this.message = Some((text.into(), Instant::now()));
                    clear_message_later(cx);
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                this.note_pointer(cx);
                if this.dragging_seek {
                    // The button came up somewhere this window didn't hear of.
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.dragging_seek = false;
                    } else {
                        this.seek_at_mouse_x(ev.position.x);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_seek {
                        let position = this
                            .session
                            .as_ref()
                            .map(|session| session.player.snapshot().position_secs)
                            .unwrap_or(this.snapshot.position_secs);
                        this.seek_to_position(position, cx);
                        this.dragging_seek = false;
                        cx.notify();
                    }
                    this.moved_from = None;
                    this.release_picture(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.press = None;
                    this.moved_from = None;
                    if this.dragging_seek {
                        let position = this
                            .session
                            .as_ref()
                            .map(|session| session.player.snapshot().position_secs)
                            .unwrap_or(this.snapshot.position_secs);
                        this.seek_to_position(position, cx);
                        this.dragging_seek = false;
                        cx.notify();
                    }
                }),
            )
            // The picture, and the top strip over it: a click plays or pauses, a double-click
            // returns to the full player, and a drag moves the window.
            .child(
                div()
                    .id("pip-video-surface")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::Arrow)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                            this.quiet_pause = false;
                            this.press_picture(ev, window, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                        this.drag_picture(ev, window, cx);
                    }))
                    .child(VideoFrameElement {
                        frame: self.current_frame.clone(),
                        viewport_px: self.viewport_px.clone(),
                    }),
            )
            // Loading / buffering spinner overlay for PiP (suppressed on error)
            .when(snap.error.is_none() && (snap.buffering || !snap.file_loaded), |root| {
                root.child(
                    div().absolute().inset_0().flex().items_center().justify_center().child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(radii::pill())
                            .bg(gpui::rgba(0x0B0B0ED8))
                            .border_1()
                            .border_color(colors::border_medium())
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::white())
                            .child(spinner("pip-stream-spinner", 14., colors::white()))
                            .child(if snap.file_loaded { tr("Buffering...") } else { tr("Opening...") }),
                    ),
                )
            })
            // Return / title / pin / close. Presses between the buttons reach the picture below.
            .child(
                div()
                    .id("pip-top-bar")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(40.))
                    .px(px(10.))
                    .pt(px(6.))
                    .when(hovered, |bar| {
                        bar.bg(linear_gradient(
                            180.0,
                            linear_color_stop(gpui::rgba(0x000000D0), 0.0),
                            linear_color_stop(gpui::rgba(0x00000000), 1.0),
                        ))
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .when(hovered, |w| w)
                            .when(!hovered, |w| w.invisible())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(pip_mini_button(
                                "pip-expand-btn",
                                // Not the fullscreen icon: this returns to the main player.
                                IconName::PipExit,
                                13.0,
                                cx.listener(|this, _, window, cx| {
                                    this.expand_to_full(window, cx);
                                }),
                            )),
                    )
                    .child(div().flex_1().h_full().flex().items_center().justify_center().when(hovered, |g| {
                        g.child(
                            div()
                                .max_w(px(220.))
                                .truncate()
                                .text_size(px(crate::ui::theme::ft(11.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(gpui::rgba(0xFFFFFFD8))
                                .child(ellipsis(compact_title)),
                        )
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(!hovered, |w| w.invisible())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .when(super::pip_window::can_stay_on_top(), |row| {
                                row.child(pip_pin_button(on_top, cx.listener(|this, _, _, cx| this.toggle_on_top(cx))))
                            })
                            .child(pip_mini_button(
                                "pip-close-btn",
                                IconName::X,
                                13.5,
                                cx.listener(|this, _, window, cx| {
                                    this.close_pip(Some(window), cx);
                                    window.remove_window();
                                }),
                            )),
                    ),
            )
            .when_some(
                self.message
                    .clone()
                    .filter(|(_, at)| at.elapsed() < Duration::from_millis(PLAYER_MESSAGE_MS)),
                |root, (text, _)| root.child(player_message(text, 40.0, 12.5)),
            )
            // Bottom hover controls + white/cache seek bar
            .when(hovered, |root| {
                root.child(
                    div()
                        .id("pip-bottom-hud")
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .px(px(12.))
                        .pt(px(14.))
                        .pb(px(10.))
                        .bg(linear_gradient(
                            0.0,
                            linear_color_stop(gpui::rgba(0x000000E4), 0.0),
                            linear_color_stop(gpui::rgba(0x00000000), 1.0),
                        ))
                        // Between the seek bar and buttons, a drag moves the window (a click does
                        // nothing here).
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                                this.press_controls_bar(ev, window);
                                cx.stop_propagation();
                            }),
                        )
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        // Mini Seek Bar
                        .child(
                            div()
                                .id("pip-seek-hit")
                                .cursor(CursorStyle::PointingHand)
                                .w_full()
                                .h(px(14.))
                                .flex()
                                .items_center()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                        this.dragging_seek = true;
                                        this.seek_at_mouse_x(ev.position.x);
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(3.5))
                                        .rounded(radii::pill())
                                        .bg(gpui::rgba(0xFFFFFF30))
                                        .child(BoundsTracker {
                                            slot: self.seek_bar_bounds.clone(),
                                        })
                                        .when(cached_frac > 0.001, |track| {
                                            track.child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left_0()
                                                    .w(gpui::relative(cached_frac))
                                                    .rounded(radii::pill())
                                                    .bg(gpui::rgba(0xFFFFFF58)),
                                            )
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(gpui::relative(progress_frac))
                                                .rounded(radii::pill())
                                                .bg(colors::white()),
                                        ),
                                ),
                        )
                        // Mini Transport Controls
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .child(
                                            div()
                                                .id("pip-play-btn")
                                                .cursor(CursorStyle::PointingHand)
                                                .size(px(30.))
                                                .rounded(radii::pill())
                                                .bg(gpui::rgba(0xFFFFFF18))
                                                .hover(|s| s.bg(gpui::rgba(0xFFFFFF2E)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_playback(cx);
                                                    cx.notify();
                                                }))
                                                .child(if snap.paused {
                                                    icon(IconName::PlayFilled, 12.0, colors::white()).into_any_element()
                                                } else {
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(2.5))
                                                        .child(div().w(px(3.0)).h(px(11.0)).rounded(px(1.0)).bg(colors::white()))
                                                        .child(div().w(px(3.0)).h(px(11.0)).rounded(px(1.0)).bg(colors::white()))
                                                        .into_any_element()
                                                }),
                                        )
                                        .child(pip_mini_button(
                                            "pip-back10-btn",
                                            IconName::Rewind10,
                                            15.5,
                                            cx.listener(|this, _, _, cx| {
                                                let position = this
                                                    .session
                                                    .as_ref()
                                                    .map(|session| {
                                                        session.player.snapshot().position_secs - 10.0
                                                    })
                                                    .unwrap_or_default();
                                                this.seek_to_position(position, cx);
                                                cx.notify();
                                            }),
                                        ))
                                        .child(pip_mini_button(
                                            "pip-fwd10-btn",
                                            IconName::Forward10,
                                            15.5,
                                            cx.listener(|this, _, _, cx| {
                                                let position = this
                                                    .session
                                                    .as_ref()
                                                    .map(|session| {
                                                        session.player.snapshot().position_secs + 10.0
                                                    })
                                                    .unwrap_or_default();
                                                this.seek_to_position(position, cx);
                                                cx.notify();
                                            }),
                                        ))
                                        .child(
                                            div()
                                                .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                                                    this.note_pointer(cx);
                                                    let step = super::music_player_bar::volume_scroll_step(ev.delta);
                                                    if step != 0.0
                                                        && let Some(sess) = this.session.as_ref()
                                                    {
                                                        let text = change_volume(&sess.player, step);
                                                        this.message = Some((text.into(), Instant::now()));
                                                        clear_message_later(cx);
                                                    }
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                }))
                                                .child(pip_mini_button(
                                                    "pip-mute-btn",
                                                    if snap.muted || snap.volume <= 0.5 {
                                                        IconName::VolumeX
                                                    } else {
                                                        IconName::Volume2
                                                    },
                                                    13.0,
                                                    cx.listener(|this, _, _, cx| {
                                                        if let Some(sess) = this.session.as_ref() {
                                                            sess.player.toggle_mute();
                                                        }
                                                        cx.notify();
                                                    }),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::FONT_MONO)
                                        .text_size(px(crate::ui::theme::ft(10.5)))
                                        .text_color(colors::text_secondary())
                                        .child(format!("{} / {}", format_hms(snap.position_secs), format_hms(snap.duration_secs))),
                                ),
                        ),
                )
            })
            // GNOME on Wayland leaves resizing the window to the app.
            .children(crate::ui::widgets::window_frame::resize_edges(window))
    }
}

fn open_pip_window(
    app_state: Entity<CrustyFinState>,
    session: InbuiltPlaybackSession,
    main_win_handle: AnyWindowHandle,
    target_display_id: Option<gpui::DisplayId>,
    main_hwnd_raw: Option<isize>,
    app: &mut App,
) -> anyhow::Result<()> {
    use super::pip_window;

    // In the video's shape from the start when it is known (it is, coming from the player).
    let aspect = session
        .player
        .snapshot()
        .shown_aspect()
        .map(pip_window::window_aspect);
    let on_top = app_state.read(app).media_prefs.pip_on_top;
    let saved = app_state.read(app).pip_placement.clone();
    // Linux desktops don't keep the window's shape, nor let the minimum follow a later one.
    let (min_w, min_h) = if cfg!(target_os = "linux") {
        pip_window::MIN_SIZE
    } else {
        aspect.map_or(pip_window::MIN_SIZE, pip_window::min_size_for)
    };
    let target_display = target_display_id
        .and_then(|id| app.displays().into_iter().find(|d| d.id() == id))
        .or_else(|| app.primary_display());
    // The screen it was last left on, if that is still connected.
    let saved_display = saved.as_ref().and_then(|p| match &p.display {
        Some(uuid) => app
            .displays()
            .into_iter()
            .find(|d| d.uuid().is_ok_and(|u| u.to_string() == *uuid)),
        None => app.primary_display(),
    });
    // The size it was last left at (in this video's shape), else the default.
    let (w, h) = match &saved {
        Some(p) => {
            let screen = saved_display
                .as_ref()
                .or(target_display.as_ref())
                .map(|d| d.bounds().size)
                .map_or((f64::INFINITY, f64::INFINITY), |s| {
                    (
                        f64::from(f32::from(s.width)) - 24.0,
                        f64::from(f32::from(s.height)) - 64.0,
                    )
                });
            pip_window::reopen_size((f64::from(p.width), f64::from(p.height)), aspect, screen)
        }
        None => {
            let (default_w, default_h) = pip_window::DEFAULT_SIZE;
            aspect.map_or(pip_window::DEFAULT_SIZE, |a| {
                pip_window::size_for(a, default_w * default_h)
            })
        }
    };
    // Whole points, as for a change of shape: macOS rounds a fraction, and since the size it
    // opens at is saved, the window would creep larger with each reopen.
    let (w, h) = (w.round(), h.round());
    let pip_w = px(w as f32);
    let pip_h = px(h as f32);
    let (bounds, display, spot) = match (&saved, saved_display) {
        // Where it was last left, pulled onto that screen if it hung off it: GPUI opens a window
        // whose middle is off its screen at its default size in the middle instead.
        (Some(p), Some(disp)) => {
            let db = disp.bounds();
            let (left, top) = (f64::from(p.x), f64::from(p.y));
            let screen_left = f64::from(f32::from(db.origin.x));
            let screen_top = f64::from(f32::from(db.origin.y));
            let (dx, dy) = pip_window::nudge_inside(
                [left, top, left + w, top + h],
                [
                    screen_left,
                    screen_top,
                    screen_left + f64::from(f32::from(db.size.width)),
                    screen_top + f64::from(f32::from(db.size.height)),
                ],
            );
            let pulled_in = dx != 0.0 || dy != 0.0;
            (
                Bounds {
                    origin: point(px((left + dx) as f32), px((top + dy) as f32)),
                    size: size(pip_w, pip_h),
                },
                Some(disp),
                PipSpot::Saved {
                    // Those pixels are where it hung off; it goes where it was pulled to.
                    screen_px: if pulled_in { None } else { p.screen_px },
                },
            )
        }
        // The bottom-right corner of the screen the main window is on.
        _ => {
            let bounds = if let Some(ref disp) = target_display {
                let db = disp.bounds();
                Bounds {
                    origin: point(
                        (db.origin.x + db.size.width - pip_w - px(24.)).max(db.origin.x + px(12.)),
                        (db.origin.y + db.size.height - pip_h - px(64.)).max(db.origin.y + px(12.)),
                    ),
                    size: size(pip_w, pip_h),
                }
            } else {
                Bounds::centered(None, size(pip_w, pip_h), app)
            };
            (bounds, target_display, PipSpot::Corner)
        }
    };

    let pip_title = trf("{} — Picture-in-Picture", &[&session.title]);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: display.as_ref().map(|d| d.id()),
        window_min_size: Some(size(px(min_w as f32), px(min_h as f32))),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(pip_title.clone().into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        focus: false,
        show: true,
        // On macOS a non-activating panel, like the system's picture-in-picture: it can show over
        // fullscreen apps, a click on it doesn't bring CrustyFin forward, and it hears the pointer
        // while another app is active.
        kind: if cfg!(target_os = "linux") {
            WindowKind::Normal
        } else if cfg!(target_os = "macos") {
            WindowKind::PopUp
        } else {
            WindowKind::Floating
        },
        is_movable: true,
        is_resizable: true,
        is_minimizable: false,
        app_id: Some("com.crustyfin.desktop".into()),
        window_decorations: crate::ui::widgets::window_frame::decorations_to_request(),
        ..Default::default()
    };

    let mut created_entity: Option<Entity<InbuiltPipView>> = None;
    let st_clone = app_state.clone();
    let handle = app.open_window(options, |win, app| {
        crate::apply_window_title(win, &pip_title);
        pip_window::prepare(win);
        if let Some(a) = aspect {
            pip_window::keep_aspect(win, a);
        }
        place_pip_window(win, main_hwnd_raw, on_top, spot);
        win.defer(app, move |win, _cx| {
            place_pip_window(win, main_hwnd_raw, on_top, spot);
        });
        let ent = app.new(|cx| {
            let mut view = InbuiltPipView::new(
                st_clone,
                session.clone(),
                main_win_handle,
                aspect,
                on_top,
                cx,
            );
            view._bounds_sub = Some(cx.observe_window_bounds(win, |view, window, cx| {
                view.note_placement(window, cx);
            }));
            view
        });
        created_entity = Some(ent.clone());
        ent
    })?;

    // Remember the spot it was put in (kept on screen, or the corner) once it is open: it is moved
    // there while GPUI is busy opening it, which keeps GPUI from hearing of the move.
    // It also takes the keys: it opens without focus (so it doesn't flash in front first), and
    // the keys would otherwise go to the library behind it, where Space would press Play and start
    // the video over. It was just asked for from the app, so CrustyFin is in front; on macOS the
    // panel takes the keys without bringing CrustyFin forward.
    app.spawn(async move |cx| {
        let _ = handle.update(cx, |view, window, cx| {
            view.note_placement(window, cx);
            window.activate_window();
        });
    })
    .detach();

    let any_handle: AnyWindowHandle = handle.into();
    app_state.update(app, |state, cx| {
        state.active_pip_session = Some(session);
        state.active_pip_window = Some(any_handle);
        if let Some(ent) = created_entity {
            let sub = cx.observe_release(&ent, |state, pip_view, cx| {
                pip_view.on_external_window_release(state, cx);
            });
            state.pip_release_sub = Some(sub);
        }
        cx.notify();
    });

    Ok(())
}

/// Computes outer Win32 `(x, y)` for `SetWindowPos` so the visible PiP frame (`ext_rect`)
/// sits `margin_px` inside the monitor work area's bottom-right corner (`work_rect`),
/// compensating for invisible DWM resize borders between `win_rect` and `ext_rect`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn pip_bottom_right_origin(
    work_rect: (i32, i32, i32, i32),
    win_rect: (i32, i32, i32, i32),
    ext_rect: (i32, i32, i32, i32),
    margin_px: i32,
) -> (i32, i32) {
    let (wl, wt, wr, wb) = work_rect;
    let ext_w = (ext_rect.2 - ext_rect.0).max(1);
    let ext_h = (ext_rect.3 - ext_rect.1).max(1);
    let inset_left = ext_rect.0 - win_rect.0;
    let inset_top = ext_rect.1 - win_rect.1;

    // Bottom-right inside the work area; never past its top-left on tiny screens.
    let target_ext_x = (wr - ext_w - margin_px).max(wl);
    let target_ext_y = (wb - ext_h - margin_px).max(wt);

    (target_ext_x - inset_left, target_ext_y - inset_top)
}

/// Where a new picture-in-picture window goes.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
enum PipSpot {
    /// The bottom-right corner of the screen the main window is on.
    Corner,
    /// Where it was last left, which GPUI placed it at from the saved bounds; kept on screen, and
    /// on Windows moved to the saved screen pixels (`PipPlacement::screen_px`).
    Saved { screen_px: Option<(i32, i32)> },
}

/// Puts a new picture-in-picture window in its spot, above other windows when `on_top`.
#[cfg(target_os = "windows")]
fn place_pip_window(
    window: &mut Window,
    main_hwnd_raw: Option<isize>,
    on_top: bool,
    spot: PipSpot,
) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Dwm::{
        DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmGetWindowAttribute, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
    };
    let z_order = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
    let lookup_hwnd = main_hwnd_raw
        .map(|raw| HWND(raw as *mut core::ffi::c_void))
        .unwrap_or(hwnd);
    let in_corner = matches!(spot, PipSpot::Corner);
    if let PipSpot::Saved { screen_px } = spot {
        super::pip_window::keep_on_screen(window, screen_px);
    }

    unsafe {
        let mut hmon = MonitorFromWindow(lookup_hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut win_rect = RECT::default();
        let got_win_rect = GetWindowRect(hwnd, &mut win_rect).is_ok();
        let mut ext_rect = RECT::default();
        let got_ext_rect = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut ext_rect as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok();

        if in_corner && GetMonitorInfoW(hmon, &mut mi).as_bool() && got_win_rect {
            let eff_ext =
                if got_ext_rect && ext_rect.right > ext_rect.left && ext_rect.bottom > ext_rect.top
                {
                    ext_rect
                } else {
                    win_rect
                };
            let margin_px = (20.0 * window.scale_factor()).round() as i32;
            let (tx, ty) = pip_bottom_right_origin(
                (
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                ),
                (win_rect.left, win_rect.top, win_rect.right, win_rect.bottom),
                (eff_ext.left, eff_ext.top, eff_ext.right, eff_ext.bottom),
                margin_px,
            );
            let _ = SetWindowPos(
                hwnd,
                Some(z_order),
                tx,
                ty,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        } else {
            let _ = SetWindowPos(
                hwnd,
                Some(z_order),
                0,
                0,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&corner) as u32,
        );
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
fn place_pip_window(
    window: &mut Window,
    _main_hwnd_raw: Option<isize>,
    on_top: bool,
    spot: PipSpot,
) {
    use cocoa::appkit::{NSScreen, NSWindow};
    use cocoa::base::{id, nil};
    use cocoa::foundation::NSPoint;
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    super::pip_window::set_on_top(window, on_top);
    if let PipSpot::Saved { screen_px } = spot {
        super::pip_window::keep_on_screen(window, screen_px);
        return;
    }
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    unsafe {
        let ns_view = appkit.ns_view.as_ptr() as id;
        let ns_window: id = msg_send![ns_view, window];
        if ns_window == nil {
            return;
        }
        let screen: id = NSWindow::screen(ns_window);
        if screen != nil {
            let vis = NSScreen::visibleFrame(screen);
            let frame = NSWindow::frame(ns_window);
            let margin = 20.0_f64;
            let x = (vis.origin.x + vis.size.width - frame.size.width - margin)
                .max(vis.origin.x + 12.0);
            let y = (vis.origin.y + margin)
                .min(vis.origin.y + vis.size.height - frame.size.height)
                .max(vis.origin.y);
            NSWindow::setFrameOrigin_(ns_window, NSPoint::new(x, y));
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn place_pip_window(
    _window: &mut Window,
    _main_hwnd_raw: Option<isize>,
    _on_top: bool,
    _spot: PipSpot,
) {
}

// ── Playback keys, shared by the full player and picture-in-picture ───────────

/// How long a player message ("Subtitles off", "Volume 40%") stays up.
const PLAYER_MESSAGE_MS: u64 = 1200;

/// The playback speeds on offer, slowest first: the speed menu's, which `<` and `>` step through.
const PLAYER_SPEEDS: [f64; 5] = [0.75, 1.0, 1.25, 1.5, 2.0];

/// What a playback key does on its own (no Ctrl, Alt or Cmd):
///
/// | Key | Does |
/// |---|---|
/// | Space, K | play / pause |
/// | J, Left / L, Right | back / on 10 s (30 s with Shift) |
/// | Up / Down | volume up / down 5% |
/// | M | mute / unmute |
/// | V | subtitles off / back on |
/// | 0 to 9 | jump to 0% to 90% of the way through |
/// | , / . | back / on one frame, paused |
/// | < / > (Shift+, / Shift+.) | slower / faster |
#[derive(Debug, Clone, Copy, PartialEq)]
enum PlaybackKey {
    PlayPause,
    Seek(f64),
    Volume(f64),
    Mute,
    Subtitles,
    JumpToTenth(u8),
    Frame(bool),
    Speed(bool),
}

impl PlaybackKey {
    fn of(keystroke: &gpui::Keystroke) -> Option<Self> {
        let mods = keystroke.modifiers;
        if mods.control || mods.alt || mods.platform || mods.function {
            return None;
        }
        let skip = if mods.shift { 30.0 } else { 10.0 };
        Some(match keystroke.key.as_str() {
            "space" | "k" => Self::PlayPause,
            "left" | "j" => Self::Seek(-skip),
            "right" | "l" => Self::Seek(skip),
            "up" => Self::Volume(5.0),
            "down" => Self::Volume(-5.0),
            "m" => Self::Mute,
            "v" => Self::Subtitles,
            // macOS reports Shift+, as "<"; Windows and Linux as "," with Shift.
            "<" => Self::Speed(false),
            ">" => Self::Speed(true),
            "," | "." if mods.shift => Self::Speed(keystroke.key == "."),
            "," | "." => Self::Frame(keystroke.key == "."),
            digit if !mods.shift && digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => {
                Self::JumpToTenth(digit.as_bytes()[0] - b'0')
            }
            _ => return None,
        })
    }
}

/// Does a playback key's job. `None` when `keystroke` isn't one; otherwise the message to show
/// for it, if any. `last_sub` is the subtitle track `V` last turned off, and `sub_lang` the
/// language to turn on when there is none.
fn playback_key(
    player: &InbuiltMpvPlayer,
    keystroke: &gpui::Keystroke,
    last_sub: &mut Option<String>,
    sub_lang: &str,
) -> Option<Option<String>> {
    let key = PlaybackKey::of(keystroke)?;
    // The player's own state, not the view's copy, which lags while keys repeat.
    let snap = player.snapshot();
    let said = match key {
        PlaybackKey::PlayPause => {
            player.toggle_pause();
            None
        }
        // The controls stay hidden for keys, so a seek says how far it went or where it landed.
        PlaybackKey::Seek(delta) => {
            player.seek_relative(delta);
            Some(seek_message(delta))
        }
        PlaybackKey::Volume(step) => Some(change_volume(player, step)),
        PlaybackKey::Mute => {
            player.toggle_mute();
            Some(if snap.muted {
                volume_message(snap.volume, false)
            } else {
                tr("Muted").to_string()
            })
        }
        PlaybackKey::Subtitles => Some(toggle_subtitles(player, &snap, last_sub, sub_lang)),
        PlaybackKey::JumpToTenth(tenth) => (snap.duration_secs > 0.0).then(|| {
            let to = snap.duration_secs * f64::from(tenth) / 10.0;
            player.seek_absolute(to);
            format!(
                "{} / {}",
                crate::ui::theme::format_duration_colon(to as i64),
                crate::ui::theme::format_duration_colon(snap.duration_secs as i64)
            )
        }),
        PlaybackKey::Frame(forward) => {
            player.frame_step(forward);
            None
        }
        PlaybackKey::Speed(faster) => {
            let next = next_speed(snap.speed, faster);
            player.set_speed(next);
            Some(trf("Speed {}×", &[&next]))
        }
    };
    Some(said)
}

/// "+10 s" for a seek forward of ten seconds, "−10 s" for one back.
fn seek_message(delta: f64) -> String {
    let sign = if delta < 0.0 { '−' } else { '+' };
    format!("{sign}{} s", delta.abs().round() as i64)
}

/// The next speed on offer above (`faster`) or below `current`, or the fastest or slowest.
fn next_speed(current: f64, faster: bool) -> f64 {
    let next = if faster {
        PLAYER_SPEEDS.iter().copied().find(|s| *s > current + 0.01)
    } else {
        PLAYER_SPEEDS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < current - 0.01)
    };
    next.unwrap_or(if faster {
        PLAYER_SPEEDS[PLAYER_SPEEDS.len() - 1]
    } else {
        PLAYER_SPEEDS[0]
    })
}

/// How far the pointer has to go before it counts as moved: a mouse left alone can still report
/// a pixel or two of jitter.
const POINTER_STILL_RADIUS_PX: f32 = 4.0;

/// Whether a pointer move came from the user. A window that changes size or place (going
/// fullscreen, say) reports a move with the pointer still where it was, and Windows can send one
/// when other windows on screen change: those don't bring back the controls, and nor does
/// jitter within `POINTER_STILL_RADIUS_PX` of where the pointer last counted. `last` keeps that
/// spot, so a slow drift still adds up to a move.
fn pointer_really_moved(
    last: &mut Option<(gpui::Bounds<Pixels>, gpui::Point<Pixels>)>,
    window: gpui::Bounds<Pixels>,
    position: gpui::Point<Pixels>,
) -> bool {
    match *last {
        Some((was_window, was_position)) if was_window == window => {
            let d = position - was_position;
            if f32::from(d.x).hypot(f32::from(d.y)) < POINTER_STILL_RADIUS_PX {
                return false;
            }
            *last = Some((window, position));
            true
        }
        // The window changed under the pointer: start again from here.
        Some(_) => {
            *last = Some((window, position));
            false
        }
        // Nothing to compare with yet: count it.
        None => {
            *last = Some((window, position));
            true
        }
    }
}

/// How far a scroll over the picture turns the volume (in percent), up for a scroll up. Only
/// up-and-down scrolls count there: a sideways swipe on a touchpad is left alone.
fn video_scroll_step(delta: gpui::ScrollDelta) -> f64 {
    let (x, y) = match delta {
        gpui::ScrollDelta::Lines(pt) => (pt.x, pt.y),
        gpui::ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
    };
    if y.abs() > x.abs() {
        super::music_player_bar::volume_scroll_step(delta)
    } else {
        0.0
    }
}

/// Turns the volume by `step` percent (up also unmutes) and says where it is.
fn change_volume(player: &InbuiltMpvPlayer, step: f64) -> String {
    let snap = player.snapshot();
    let volume = (snap.volume + step).clamp(0.0, 100.0);
    let still_muted = snap.muted && step <= 0.0;
    if snap.muted && step > 0.0 {
        player.set_muted(false);
    }
    player.set_volume(volume);
    volume_message(volume, still_muted)
}

fn volume_message(volume: f64, muted: bool) -> String {
    let percent = volume.round() as i64;
    if muted {
        trf("Volume {}% (muted)", &[&percent])
    } else {
        trf("Volume {}%", &[&percent])
    }
}

/// Turns subtitles off or back on. A selected track is hidden and shown rather than switched off
/// and on, which would make mpv read the stream again for it (a rebuffer). With no track selected,
/// turns on the one last used if it is still there, else one in `sub_lang`, else the first.
fn toggle_subtitles(
    player: &InbuiltMpvPlayer,
    snap: &PlayerSnapshot,
    last_sub: &mut Option<String>,
    sub_lang: &str,
) -> String {
    let subs: Vec<&PlayerTrack> = snap
        .tracks
        .iter()
        .filter(|t| t.track_type == "sub")
        .collect();
    if let Some(on) = subs.iter().find(|t| t.selected) {
        *last_sub = Some(on.id.to_string());
        if snap.sub_visible {
            player.set_subtitles_visible(false);
            return tr("Subtitles off").to_string();
        }
        player.set_subtitles_visible(true);
        return trf("Subtitles: {}", &[&format_track_label(tr("Subtitle"), on)]);
    }
    let remembered = last_sub
        .as_deref()
        .and_then(|id| subs.iter().find(|t| t.id.to_string() == id));
    let in_language = || {
        subs.iter().find(|t| {
            t.lang.as_deref().is_some_and(|lang| {
                crate::backend::audio_ranker::normalize_language_code(lang)
                    == crate::backend::audio_ranker::normalize_language_code(sub_lang)
            })
        })
    };
    match remembered.or_else(in_language).or(subs.first()) {
        Some(track) => {
            player.set_subtitle_track(&track.id.to_string());
            player.set_subtitles_visible(true);
            trf(
                "Subtitles: {}",
                &[&format_track_label(tr("Subtitle"), track)],
            )
        }
        None => tr("No subtitles").to_string(),
    }
}

/// Redraws once a player message has had its time, when no video frame would.
fn clear_message_later<V: 'static>(cx: &mut Context<V>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(PLAYER_MESSAGE_MS + 50))
            .await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// A player message, centred `top` pixels from the top.
fn player_message(text: SharedString, top: f32, text_size: f32) -> impl IntoElement {
    div()
        .absolute()
        .top(px(top))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .px(px(text_size * 1.1))
                .py(px(text_size * 0.45))
                .rounded(radii::pill())
                .bg(gpui::rgba(0x0B0B0ED9))
                .border_1()
                .border_color(gpui::rgba(0xFFFFFF59))
                .text_size(px(text_size))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::white())
                .child(text),
        )
}

// ── Shared Compact UI Widgets & Formatting Helpers ────────────────────────────

fn player_icon_button(
    id: &'static str,
    ic: IconName,
    btn_sz: f32,
    icon_sz: f32,
    active: bool,
    color: gpui::Hsla,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = transitions::is_hover_animated(id);
    let eff = if active { 1.0 } else { t };
    div()
        .id(id)
        .relative()
        .cursor(CursorStyle::PointingHand)
        .size(px(btn_sz))
        .flex()
        .items_center()
        .justify_center()
        .on_hover(move |h, w, cx| {
            transitions::set_target(id, if *h { 1.0 } else { 0.0 }, 140, w, cx);
        })
        .on_click(on_click)
        .child(hover_pill_layer(
            eff,
            1.0,
            radii::pill(),
            lerp_hsla(
                gpui::rgba(0xFFFFFF00).into(),
                gpui::rgba(0xFFFFFF22).into(),
                eff,
            ),
            lerp_hsla(
                gpui::rgba(0xFFFFFF00).into(),
                gpui::rgba(0xFFFFFF30).into(),
                eff,
            ),
            colors::white(),
            0.16,
        ))
        .child(icon(ic, icon_sz, color))
}

/// A button in the "Skip intros automatically?" card: solid white when `primary`, outlined otherwise.
fn question_button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    metrics: &theme::DisplayMetrics,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = transitions::is_hover_animated(id);
    let (bg, border, fg) = if primary {
        (
            lerp_hsla(colors::white(), gpui::rgba(0xD9D9DEFF).into(), t),
            lerp_hsla(colors::white(), gpui::rgba(0xD9D9DEFF).into(), t),
            colors::black(),
        )
    } else {
        (
            lerp_hsla(
                gpui::rgba(0xFFFFFF00).into(),
                gpui::rgba(0xFFFFFF26).into(),
                t,
            ),
            gpui::rgba(0xFFFFFF59).into(),
            colors::white(),
        )
    };
    div()
        .id(id)
        .relative()
        .flex_1()
        .cursor(CursorStyle::PointingHand)
        .py(px(metrics.s(9.)))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(metrics.t(13.5)))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(fg)
        .on_hover(move |h, w, cx| {
            transitions::set_target(id, if *h { 1.0 } else { 0.0 }, 160, w, cx);
        })
        .on_click(on_click)
        .child(hover_pill_layer(
            t,
            1.0,
            radii::pill(),
            bg,
            border,
            colors::white(),
            0.14,
        ))
        .child(label)
}

/// Brief confirmation shown where the skip controls sit, e.g. after "Always skip".
fn render_skip_confirm(
    text: String,
    bottom: f32,
    right: f32,
    metrics: &theme::DisplayMetrics,
) -> impl IntoElement {
    div()
        .absolute()
        .right(px(right))
        .bottom(px(bottom))
        .child(
            div()
                .max_w(px(metrics.s(440.)))
                .px(px(metrics.s(18.)))
                .py(px(metrics.s(12.)))
                .flex()
                .items_center()
                .gap(px(metrics.s(10.)))
                .rounded(radii::pill())
                .bg(gpui::rgba(0x0B0B0ED9))
                .border_1()
                .border_color(gpui::rgba(0xFFFFFF59))
                .child(icon(IconName::Check, metrics.s(15.), colors::white()))
                .child(
                    div()
                        .truncate()
                        .text_size(px(metrics.t(14.5)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::white())
                        .child(ellipsis(text)),
                ),
        )
        .with_animation(
            "ip-skip-confirm-fade",
            Animation::new(Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
            |el, delta| el.opacity(delta),
        )
}

/// Keeps the window above others (pin) or lets them cover it (crossed-out pin).
fn pip_pin_button(
    on_top: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id("pip-pin-btn")
        .cursor(CursorStyle::PointingHand)
        .size(px(26.))
        .rounded(radii::pill())
        .bg(if on_top {
            gpui::rgba(0xFFFFFF30)
        } else {
            gpui::rgba(0x00000088)
        })
        .hover(|s| s.bg(gpui::rgba(0xFFFFFF40)))
        .flex()
        .items_center()
        .justify_center()
        .on_click(on_click)
        .child(icon(
            if on_top {
                IconName::Pin
            } else {
                IconName::PinOff
            },
            13.0,
            if on_top {
                colors::white()
            } else {
                gpui::rgba(0xFFFFFFB3).into()
            },
        ))
}

fn pip_mini_button(
    id: &'static str,
    ic: IconName,
    icon_sz: f32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .size(px(26.))
        .rounded(radii::pill())
        .bg(gpui::rgba(0x00000088))
        .hover(|s| s.bg(gpui::rgba(0xFFFFFF28)))
        .flex()
        .items_center()
        .justify_center()
        .on_click(on_click)
        .child(icon(ic, icon_sz, colors::white()))
}

fn section_label(txt: &'static str) -> impl IntoElement {
    div()
        .font_family(theme::FONT_MONO)
        .text_size(px(crate::ui::theme::ft(10.)))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(colors::text_muted())
        .child(txt)
}

fn info_cell(label: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(crate::ui::theme::ft(9.5)))
                .text_color(colors::text_muted())
                .child(label),
        )
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(crate::ui::theme::ft(11.5)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::white())
                .truncate()
                .child(ellipsis(value)),
        )
}

fn format_track_label(kind: &str, t: &PlayerTrack) -> String {
    match (&t.title, &t.lang) {
        (Some(title), Some(lang)) => format!("{} ({})", title, lang.to_uppercase()),
        (Some(title), None) => title.clone(),
        (None, Some(lang)) => format!("{} #{} ({})", kind, t.id, lang.to_uppercase()),
        (None, None) => trf("{} Track #{}", &[&kind, &t.id]),
    }
}

pub fn format_top_header_titles(
    item: &MediaItem,
    fallback_title: &str,
) -> (String, Option<String>) {
    let is_episode = item
        .media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Episode"))
        .unwrap_or(false)
        || (item.series_title.is_some() && item.episode_number.is_some());

    if is_episode {
        let series = item
            .series_title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback_title.to_string());
        let sub = format!(
            "S{} E{}",
            item.season_number.unwrap_or(1),
            item.episode_number.unwrap_or(1)
        );
        (series, Some(sub))
    } else {
        let sub = if item.year > 0 {
            Some(item.year.to_string())
        } else if !item.resolution.is_empty() {
            Some(item.resolution.clone())
        } else {
            None
        };
        (item.title.clone(), sub)
    }
}

/// mpv `sub-pos` that puts the bottom line of subtitles just above `controls_top`, the top of
/// the seek bar. mpv draws text subtitles a 22/720-of-the-height margin above the bottom and
/// moves them up by `100 - sub-pos` percent of the height.
pub fn subtitle_pos_above(viewport_h: f32, controls_top: f32) -> i64 {
    if viewport_h <= 0.0 || controls_top <= 0.0 || controls_top >= viewport_h {
        return 100;
    }
    const GAP: f32 = 12.0;
    let margin = viewport_h * 22.0 / 720.0;
    let lift = viewport_h - margin - (controls_top - GAP);
    if lift <= 0.0 {
        return 100;
    }
    // Round the lift up so the subtitle never ends up behind the bar.
    (100.0 - (lift / viewport_h * 100.0).ceil()).clamp(50.0, 100.0) as i64
}

pub fn compute_seek_fractions(
    position_secs: f64,
    cache_end_secs: f64,
    cache_duration_secs: f64,
    duration_secs: f64,
) -> (f32, f32) {
    if duration_secs <= 0.1 {
        return (0.0, 0.0);
    }
    let progress = (position_secs / duration_secs).clamp(0.0, 1.0) as f32;
    let buf_end = cache_end_secs.max(position_secs + cache_duration_secs.max(0.0));
    let cached = (buf_end / duration_secs).clamp(progress as f64, 1.0) as f32;
    (progress, cached)
}

fn format_hms(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

fn remaining_media_seconds(position_secs: f64, duration_secs: f64, speed: f64) -> Option<i64> {
    if !position_secs.is_finite()
        || !duration_secs.is_finite()
        || !speed.is_finite()
        || duration_secs <= 0.0
        || speed <= 0.0
    {
        return None;
    }

    let remaining_secs = (duration_secs - position_secs.max(0.0)).max(0.0) / speed;
    (remaining_secs > 0.0 && remaining_secs.is_finite()).then(|| remaining_secs.ceil() as i64)
}

/// The trickplay frame above the hover time, centred on the pointer but kept within the bar's
/// width. Black until its sheet arrives.
fn trickplay_card(
    info: TrickplayInfo,
    cell: TrickplayCell,
    sheet: Option<Arc<RenderImage>>,
    pointer_x: f32,
    bar_w: f32,
    metrics: &theme::DisplayMetrics,
) -> Option<impl IntoElement> {
    const PAD: f32 = 2.0;
    const BORDER: f32 = 1.0;
    let thumb_w = metrics
        .s(TRICKPLAY_PREVIEW_W)
        .min(bar_w - 2.0 * (PAD + BORDER));
    if thumb_w < 32.0 {
        return None;
    }
    let thumb_h = thumb_w * info.height as f32 / info.width as f32;
    let card_w = thumb_w + 2.0 * (PAD + BORDER);
    let left = (pointer_x - card_w * 0.5).clamp(0.0, bar_w - card_w);
    Some(
        div()
            .absolute()
            .left(px(left))
            // Above the 24-pixel row that holds the time.
            .bottom(px(metrics.s(24.) + metrics.s(6.)))
            .p(px(PAD))
            .rounded(px(6.))
            .bg(gpui::rgba(0x141418EC))
            .border_1()
            .border_color(colors::border_medium())
            .shadow_lg()
            .child(
                div()
                    .w(px(thumb_w))
                    .h(px(thumb_h))
                    .bg(gpui::rgba(0x000000FF))
                    .when_some(sheet, |frame, sheet| {
                        frame.child(TrickplayFrame { sheet, info, cell })
                    }),
            ),
    )
}

/// Decode a trickplay sheet into the BGRA image the renderer takes.
fn decode_trickplay_sheet(bytes: &[u8]) -> anyhow::Result<Arc<RenderImage>> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(TRICKPLAY_MAX_SHEET_SIDE);
    limits.max_image_height = Some(TRICKPLAY_MAX_SHEET_SIDE);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits);
    let mut sheet = reader.decode()?.into_rgba8();
    for px in sheet.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(SmallVec::from_elem(
        Frame::new(sheet),
        1,
    ))))
}

/// One trickplay frame: its whole sheet, scaled so the frame fills the bounds and clipped to
/// them. The sheet is uploaded once and shared by all of its frames.
struct TrickplayFrame {
    sheet: Arc<RenderImage>,
    info: TrickplayInfo,
    cell: TrickplayCell,
}

impl IntoElement for TrickplayFrame {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TrickplayFrame {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let sheet_px = self.sheet.size(0);
        let scale = f32::from(bounds.size.width) / self.info.width as f32;
        let frame_x = (self.cell.col * self.info.width) as f32 * scale;
        let frame_y = (self.cell.row * self.info.height) as f32 * scale;
        let sheet_bounds = Bounds::new(
            point(bounds.origin.x - px(frame_x), bounds.origin.y - px(frame_y)),
            size(
                px(sheet_px.width.0 as f32 * scale),
                px(sheet_px.height.0 as f32 * scale),
            ),
        );
        let sheet = self.sheet.clone();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let _ = window.paint_image(sheet_bounds, Corners::default(), sheet, 0, false);
        });
    }
}

struct VideoFrameElement {
    frame: Option<Arc<RenderImage>>,
    viewport_px: Rc<Cell<(u32, u32)>>,
}

impl IntoElement for VideoFrameElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for VideoFrameElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let scale = window.scale_factor();
        let px_w = (f32::from(bounds.size.width) * scale).round().max(320.0) as u32;
        let px_h = (f32::from(bounds.size.height) * scale).round().max(180.0) as u32;
        self.viewport_px.set((px_w, px_h));
        None
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(img) = self.frame.clone() {
            let sz = img.size(0);
            let fit_bounds = fit_image_contain_bounds(
                bounds,
                sz.width.0 as f32,
                sz.height.0 as f32,
                window.scale_factor(),
            );
            let _ = window.paint_image(fit_bounds, Corners::default(), img, 0, false);
        }
    }
}

fn pull_frame_for_session(
    sess: &InbuiltPlaybackSession,
    viewport_px: &Cell<(u32, u32)>,
    last_frame_seq: &mut u64,
    current_frame: &mut Option<Arc<RenderImage>>,
    window: &mut Window,
    cx: &mut App,
) {
    let vp = window.viewport_size();
    let scale = window.scale_factor();
    let vp_w = (f32::from(vp.width) * scale).round().max(320.0) as u32;
    let vp_h = (f32::from(vp.height) * scale).round().max(180.0) as u32;
    viewport_px.set((vp_w, vp_h));
    sess.player.set_target_size(vp_w, vp_h);
    let seq = sess.player.frame_seq();
    if seq != *last_frame_seq
        && let Some(RawVideoFrame {
            width,
            height,
            bgra,
        }) = sess.player.take_latest_frame()
        && let Some(buf) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, bgra)
    {
        let next_img = Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(buf), 1)));
        if let Some(prev) = current_frame.replace(next_img) {
            cx.drop_image(prev, Some(window));
        }
        *last_frame_seq = seq;
    }
}

fn snap_origin_logical(phys: f32, scale: f32) -> f32 {
    let mut log = phys / scale;
    let mut steps = 0;
    while (log * scale).floor() < phys && steps < 4 {
        log = if log >= 0.0 {
            f32::from_bits(log.to_bits().saturating_add(1))
        } else {
            f32::from_bits(log.to_bits().saturating_sub(1))
        };
        steps += 1;
    }
    log
}

fn snap_size_logical(phys: f32, scale: f32) -> f32 {
    let mut log = phys / scale;
    let mut steps = 0;
    while (log * scale).ceil() > phys && steps < 4 {
        log = if log > 0.0 {
            f32::from_bits(log.to_bits().saturating_sub(1))
        } else {
            f32::from_bits(log.to_bits().saturating_add(1))
        };
        steps += 1;
    }
    log
}

/// Preserves the rendered frame's true aspect ratio within `bounds` and snaps to exact
/// physical device pixels under `scale_factor` so GPUI does not trigger a 1px resample blur.
fn fit_image_contain_bounds(
    bounds: Bounds<Pixels>,
    img_w: f32,
    img_h: f32,
    scale_factor: f32,
) -> Bounds<Pixels> {
    let s = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let bw = f32::from(bounds.size.width) * s;
    let bh = f32::from(bounds.size.height) * s;
    if bw <= 0.0 || bh <= 0.0 || img_w <= 0.0 || img_h <= 0.0 {
        return bounds;
    }
    let bx = f32::from(bounds.origin.x) * s;
    let by = f32::from(bounds.origin.y) * s;
    let fit_scale = (bw / img_w).min(bh / img_h);
    let dw = (img_w * fit_scale).round().max(1.0);
    let dh = (img_h * fit_scale).round().max(1.0);
    let ox = (bx + (bw - dw) * 0.5).round();
    let oy = (by + (bh - dh) * 0.5).round();
    Bounds {
        origin: gpui::point(
            px(snap_origin_logical(ox, s)),
            px(snap_origin_logical(oy, s)),
        ),
        size: gpui::size(px(snap_size_logical(dw, s)), px(snap_size_logical(dh, s))),
    }
}

pub(crate) struct BoundsTracker {
    pub(crate) slot: Rc<Cell<Bounds<Pixels>>>,
}

pub(crate) fn bounds_fraction_x(bounds: Bounds<Pixels>, mouse_x: Pixels) -> Option<f32> {
    let w = f32::from(bounds.size.width);
    if w <= 1.0 {
        return None;
    }
    Some(((f32::from(mouse_x - bounds.origin.x)) / w).clamp(0.0, 1.0))
}

impl IntoElement for BoundsTracker {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for BoundsTracker {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let zero: gpui::Length = px(0.).into();
        let style = Style {
            position: gpui::Position::Absolute,
            inset: gpui::Edges {
                top: zero,
                right: zero,
                bottom: zero,
                left: zero,
            },
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        self.slot.set(bounds);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PlaybackKey, compute_seek_fractions, fit_image_contain_bounds, next_speed,
        pointer_really_moved, remaining_media_seconds, seek_message, subtitle_pos_above,
        video_scroll_step, volume_message,
    };
    use gpui::{Bounds, point, px, size};

    /// Where the bottom of a subtitle lands for a given `sub-pos`, by mpv's placement rule.
    fn subtitle_bottom(viewport_h: f32, sub_pos: i64) -> f32 {
        viewport_h - viewport_h * 22.0 / 720.0 - viewport_h * (100 - sub_pos) as f32 / 100.0
    }

    #[test]
    fn subtitles_clear_the_seek_bar_while_the_controls_show() {
        for (h, seek_top) in [
            (900.0, 800.0),
            (1080.0, 960.0),
            (2160.0, 1990.0),
            (600.0, 520.0),
        ] {
            let pos = subtitle_pos_above(h, seek_top);
            let bottom = subtitle_bottom(h, pos);
            assert!(
                bottom <= seek_top - 12.0,
                "h={h}: sub bottom {bottom} vs bar {seek_top}"
            );
            // Lifted no more than about one percent of the height past what's needed.
            assert!(
                bottom >= seek_top - 12.0 - h * 0.011,
                "h={h}: lifted too far ({bottom})"
            );
        }
    }

    #[test]
    fn subtitles_stay_put_without_a_measured_seek_bar() {
        assert_eq!(subtitle_pos_above(900.0, 0.0), 100);
        assert_eq!(subtitle_pos_above(0.0, 500.0), 100);
        assert_eq!(subtitle_pos_above(900.0, 900.0), 100);
        // Controls far below the subtitle line need no lift.
        assert_eq!(subtitle_pos_above(900.0, 899.0), 100);
    }

    #[test]
    fn finish_estimate_accounts_for_playback_speed() {
        assert_eq!(remaining_media_seconds(30.0, 150.0, 1.5), Some(80));
        assert_eq!(remaining_media_seconds(150.0, 150.0, 1.0), None);
        assert_eq!(remaining_media_seconds(0.0, 150.0, 0.0), None);
        assert_eq!(remaining_media_seconds(f64::NAN, 150.0, 1.0), None);
    }

    #[test]
    fn fit_image_contain_preserves_aspect_without_stretching() {
        let bounds = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1920.), px(1080.)),
        };
        let exact = fit_image_contain_bounds(bounds, 1920.0, 1080.0, 1.0);
        assert_eq!(f32::from(exact.size.width), 1920.0);
        assert_eq!(f32::from(exact.size.height), 1080.0);

        let stale_windowed = fit_image_contain_bounds(bounds, 1920.0, 1042.0, 1.0);
        assert_eq!(f32::from(stale_windowed.size.width), 1920.0);
        assert_eq!(f32::from(stale_windowed.size.height), 1042.0);
        assert_eq!(f32::from(stale_windowed.origin.y), 19.0);

        // Verify 1:1 physical pixel alignment under 125% / 150% / 200% DPI scaling after GPUI rounding.
        for &(scale, lw, lh, iw, ih) in &[
            (1.25_f32, 1536.0_f32, 864.0_f32, 1920.0_f32, 1080.0_f32),
            (1.5_f32, 1706.6667_f32, 960.0_f32, 2560.0_f32, 1440.0_f32),
            (1.5_f32, 1000.0_f32, 700.0_f32, 1500.0_f32, 1000.0_f32),
            (2.0_f32, 1920.0_f32, 1080.0_f32, 3840.0_f32, 2160.0_f32),
        ] {
            let b = Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(lw), px(lh)),
            };
            let fitted = fit_image_contain_bounds(b, iw, ih, scale);
            let gpui_w = (f32::from(fitted.size.width) * scale).ceil();
            let gpui_h = (f32::from(fitted.size.height) * scale).ceil();
            assert_eq!(gpui_w, iw, "width mismatch at scale {scale}");
            assert_eq!(gpui_h, ih, "height mismatch at scale {scale}");
            assert_eq!((f32::from(fitted.origin.x) * scale).floor(), 0.0);
        }
    }

    #[test]
    fn seek_and_cache_fractions_clamp_monotonically() {
        let (pos, buf) = compute_seek_fractions(50.0, 75.0, 10.0, 100.0);
        assert!((pos - 0.5).abs() < 1e-4);
        assert!((buf - 0.75).abs() < 1e-4);

        let (pos2, buf2) = compute_seek_fractions(50.0, 0.0, 20.0, 100.0);
        assert!((pos2 - 0.5).abs() < 1e-4);
        assert!((buf2 - 0.7).abs() < 1e-4);

        let (pos3, buf3) = compute_seek_fractions(95.0, 140.0, 30.0, 100.0);
        assert!((pos3 - 0.95).abs() < 1e-4);
        assert!((buf3 - 1.0).abs() < 1e-4);
    }

    fn keystroke(key: &str, modifiers: gpui::Modifiers) -> gpui::Keystroke {
        gpui::Keystroke {
            modifiers,
            key: key.into(),
            key_char: None,
        }
    }

    #[test]
    fn playback_keys_map_like_other_players() {
        let plain = gpui::Modifiers::default();
        let shift = gpui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let of = |key: &str, mods: gpui::Modifiers| PlaybackKey::of(&keystroke(key, mods));
        assert_eq!(of("k", plain), Some(PlaybackKey::PlayPause));
        assert_eq!(of("space", plain), Some(PlaybackKey::PlayPause));
        assert_eq!(of("j", plain), Some(PlaybackKey::Seek(-10.0)));
        assert_eq!(of("left", shift), Some(PlaybackKey::Seek(-30.0)));
        assert_eq!(of("l", shift), Some(PlaybackKey::Seek(30.0)));
        assert_eq!(of("up", plain), Some(PlaybackKey::Volume(5.0)));
        assert_eq!(of("down", plain), Some(PlaybackKey::Volume(-5.0)));
        assert_eq!(of("m", plain), Some(PlaybackKey::Mute));
        assert_eq!(of("v", plain), Some(PlaybackKey::Subtitles));
        assert_eq!(of("0", plain), Some(PlaybackKey::JumpToTenth(0)));
        assert_eq!(of("7", plain), Some(PlaybackKey::JumpToTenth(7)));
        assert_eq!(of("7", shift), None);
        assert_eq!(of(".", plain), Some(PlaybackKey::Frame(true)));
        assert_eq!(of(",", plain), Some(PlaybackKey::Frame(false)));
        // Shift+, and Shift+. as Windows and Linux report them, and as macOS does.
        assert_eq!(of(",", shift), Some(PlaybackKey::Speed(false)));
        assert_eq!(of(".", shift), Some(PlaybackKey::Speed(true)));
        assert_eq!(of("<", shift), Some(PlaybackKey::Speed(false)));
        assert_eq!(of(">", shift), Some(PlaybackKey::Speed(true)));
        // Not playback keys: the player's own (I, C, ...), and anything with Ctrl, Alt or Cmd,
        // which are the app's (Ctrl+K is search).
        assert_eq!(of("i", plain), None);
        let ctrl = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        let cmd = gpui::Modifiers {
            platform: true,
            ..Default::default()
        };
        assert_eq!(of("k", ctrl), None);
        assert_eq!(of("left", cmd), None);
    }

    #[test]
    fn speed_keys_step_through_the_speed_menu() {
        assert_eq!(next_speed(1.0, true), 1.25);
        assert_eq!(next_speed(1.0, false), 0.75);
        assert_eq!(next_speed(2.0, true), 2.0);
        assert_eq!(next_speed(0.75, false), 0.75);
        // From a speed not in the menu, to the nearest one that way.
        assert_eq!(next_speed(1.1, true), 1.25);
        assert_eq!(next_speed(1.1, false), 1.0);
        assert_eq!(format!("Speed {}×", next_speed(1.0, true)), "Speed 1.25×");
        assert_eq!(format!("Speed {}×", next_speed(1.25, false)), "Speed 1×");
    }

    #[test]
    fn volume_messages_round_and_say_when_muted() {
        assert_eq!(volume_message(44.6, false), "Volume 45%");
        assert_eq!(volume_message(30.0, true), "Volume 30% (muted)");
    }

    #[test]
    fn up_and_down_scrolls_over_the_picture_turn_the_volume() {
        use gpui::ScrollDelta;
        // A mouse wheel notch is five percent either way.
        assert_eq!(video_scroll_step(ScrollDelta::Lines(point(0.0, 1.0))), 5.0);
        assert_eq!(
            video_scroll_step(ScrollDelta::Lines(point(0.0, -3.0))),
            -5.0
        );
        // A two-finger touchpad scroll turns it by how far it went, a step at a time.
        assert_eq!(
            video_scroll_step(ScrollDelta::Pixels(point(px(1.0), px(8.0)))),
            2.0
        );
        assert_eq!(
            video_scroll_step(ScrollDelta::Pixels(point(px(0.0), px(-200.0)))),
            -10.0
        );
        // A sideways swipe, or one that is as much sideways as up, changes nothing.
        assert_eq!(
            video_scroll_step(ScrollDelta::Pixels(point(px(30.0), px(4.0)))),
            0.0
        );
        assert_eq!(
            video_scroll_step(ScrollDelta::Pixels(point(px(6.0), px(-6.0)))),
            0.0
        );
        assert_eq!(video_scroll_step(ScrollDelta::Lines(point(-1.0, 0.0))), 0.0);
    }

    #[test]
    fn a_seek_key_says_how_far_it_went() {
        assert_eq!(seek_message(10.0), "+10 s");
        assert_eq!(seek_message(-30.0), "−30 s");
    }

    #[test]
    fn only_a_pointer_the_user_moves_brings_back_the_controls() {
        let window = Bounds::new(point(px(40.0), px(120.0)), size(px(1440.0), px(900.0)));
        let fullscreen = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let mut last = Some((window, point(px(300.0), px(200.0))));
        // Windows repeating a move with the pointer where it was.
        assert!(!pointer_really_moved(
            &mut last,
            window,
            point(px(300.0), px(200.0))
        ));
        // A resting mouse's jitter, a pixel or two either way, again and again.
        for (x, y) in [
            (301.0, 200.0),
            (299.0, 201.0),
            (302.0, 198.0),
            (300.0, 200.0),
        ] {
            assert!(!pointer_really_moved(
                &mut last,
                window,
                point(px(x), px(y))
            ));
        }
        // Going fullscreen under a still pointer moves it within the window.
        assert!(!pointer_really_moved(
            &mut last,
            fullscreen,
            point(px(340.0), px(320.0))
        ));
        // The user moving it.
        assert!(pointer_really_moved(
            &mut last,
            fullscreen,
            point(px(345.0), px(320.0))
        ));
        // A slow drift, two pixels at a time, counts once it adds up.
        assert!(!pointer_really_moved(
            &mut last,
            fullscreen,
            point(px(347.0), px(320.0))
        ));
        assert!(pointer_really_moved(
            &mut last,
            fullscreen,
            point(px(349.0), px(320.0))
        ));
        // Nothing to compare with yet: count it.
        let mut last = None;
        assert!(pointer_really_moved(
            &mut last,
            window,
            point(px(1.0), px(1.0))
        ));
        assert_eq!(last, Some((window, point(px(1.0), px(1.0)))));
    }

    #[test]
    fn pip_bottom_right_origin_respects_work_area_dwm_insets_and_multi_monitor() {
        // 1920x1080 with 48px bottom taskbar (rcWork = 0,0,1920,1032) and 7px DWM borders
        let (x, y) = super::pip_bottom_right_origin(
            (0, 0, 1920, 1032),
            (100, 100, 580, 378),
            (107, 100, 573, 371),
            20,
        );
        // ext_w = 466, ext_h = 271 -> target visible = (1434, 741), win origin compensates 7px inset
        assert_eq!((x, y), (1427, 741));

        // Left secondary monitor (-2560..0) with right-side taskbar removed (work_right = -64)
        let (sx, sy) = super::pip_bottom_right_origin(
            (-2560, 0, -64, 1440),
            (0, 0, 464, 261),
            (0, 0, 464, 261),
            30,
        );
        assert_eq!((sx, sy), (-64 - 464 - 30, 1440 - 261 - 30));
    }
}
