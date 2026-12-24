use crate::i18n::{tr, trf};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AppContext, Bounds, Context, CursorStyle, Entity, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MouseButton, Pixels, Resource, RetainAllImageCache,
    ScrollHandle, SharedString, SharedUri, Subscription, Window, div, image_cache, point,
    prelude::*, px,
};
use gpui_scroll::{ScrollAreaHandle, SmoothScrollConfig, scroll_area};

use crate::backend::models::{HomeSectionKind, MusicMode};
use crate::ui::app_state::{ActiveModal, CrustyFinState, SettingsTab, ToastAction, ViewCategory};
use crate::ui::components::{
    catalog_live_tv::render_live_tv_catalog,
    catalog_movies::{render_custom_collection_catalog, render_movies_catalog},
    catalog_music::render_music_catalog,
    catalog_shows::render_shows_catalog,
    catalog_youtube::render_youtube_catalog,
    context_menu::{render_context_menu, render_text_input_context_menu},
    continue_watching::{render_continue_watching, render_continue_watching_only, render_next_up},
    details_page::render_details_page,
    discover_page::{SeerrPage, render_details_dialog},
    downloads_page::render_downloads_page,
    hero_banner::{render_hero_backdrop, render_hero_banner, render_hero_foreground_sized},
    inbuilt_player_view::bounds_fraction_x,
    music_player_bar::{
        music_bar_height, render_music_expanded_art_overlay, render_music_player_bar,
        render_music_queue_overlay,
    },
    recently_added::render_recently_added_feed,
    top_nav::render_top_nav,
};
use crate::ui::icons::{IconName, app_wide_logo, icon, startup_background};
use crate::ui::modals::{
    dashboard_modal::ServerDashboardModal, edit_images_modal::EditImagesModal,
    edit_metadata_modal::EditMetadataModal, media_info_modal::MediaInfoModal,
    profile_switcher_modal::ProfileSwitcherModal, search_modal::QuickSearchModal,
    settings_modal::SettingsModal, wizard_modal::StartupWizardModal,
};
use crate::ui::theme::{
    self, AmbientPagePalette, DisplayMetrics, colors, hover_pill_layer, lerp_hsla, radii,
};
use crate::ui::transitions;
use crate::ui::widgets::media_card::render_poster_card_scaled_with_download;
use crate::ui::widgets::text_input::{self, TextInput, TextInputEvent};
use crate::ui::widgets::window_frame;

/// Base text sizes (before font scaling) of the session-long search inputs.
const SEARCH_INPUT_TEXT_PX: f32 = 12.0;
const EPISODE_SEARCH_TEXT_PX: f32 = 11.5;
const STARTUP_SPLASH_MINIMUM_MS: u64 = 900;
const STARTUP_SPLASH_FADE_MS: u64 = 500;
const STARTUP_BACKDROP_WAIT_LIMIT_MS: u64 = 10_000;

#[derive(Clone)]
enum MountedModal {
    StartupWizard(Entity<StartupWizardModal>),
    ProfileSwitcher(Entity<ProfileSwitcherModal>),
    Settings(Entity<SettingsModal>),
    QuickSearch(Entity<QuickSearchModal>),
    ServerDashboard(Entity<ServerDashboardModal>),
    EditImages(Entity<EditImagesModal>),
    EditMetadata(Entity<EditMetadataModal>),
    MediaInfo(Entity<MediaInfoModal>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartupSplashPhase {
    Visible,
    Fading,
    Hidden,
}

pub struct CrustyFinApp {
    state: Entity<CrustyFinState>,
    menu_music_active: bool,
    startup_splash_phase: StartupSplashPhase,
    startup_backdrop_ready: bool,
    discover_page: Option<Entity<SeerrPage>>,
    focus_handle: FocusHandle,
    main_image_cache: Entity<RetainAllImageCache>,
    pub(super) artwork: super::artwork::ArtworkPrefetch,
    main_scroll: ScrollAreaHandle,
    /// Whether the desktop's title bar is currently taken away for playback.
    native_title_bar_hidden: bool,
    cw_scroll: ScrollHandle,
    cw_only_scroll: ScrollHandle,
    rec_all_scroll: ScrollHandle,
    rec_mov_scroll: ScrollHandle,
    rec_shw_scroll: ScrollHandle,
    rec_nextup_scroll: ScrollHandle,
    cast_scroll: ScrollHandle,
    /// The top nav's view pills.
    nav_scroll: ScrollHandle,

    youtube_search_input: Entity<TextInput>,
    music_search_input: Entity<TextInput>,
    details_episode_search_input: Entity<TextInput>,

    mounted_modal_key: Option<ActiveModal>,
    mounted_modal: Option<MountedModal>,
    pending_modal_focus: bool,
    needs_root_focus: bool,
    last_nav_key: (String, Option<String>),
    last_content_generation: u64,
    last_season_scroll_epoch: u64,
    last_details_season_key: (Option<String>, Option<String>),
    appearance_observed: bool,
    last_applied_is_light: Option<bool>,
    music_seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    music_vol_bounds: Rc<Cell<Bounds<Pixels>>>,
    music_dragging_seek: bool,
    music_dragging_vol: bool,
    music_seek_hovered: bool,
    music_vol_hovered: bool,
    music_poll_running: bool,
    _subs: Vec<Subscription>,
}

impl CrustyFinApp {
    pub fn new(system_is_light: bool, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| {
            let mut st = CrustyFinState::new(cx);
            st.system_is_light = system_is_light;
            st.apply_active_theme();
            st
        });

        let st_ctx = state.clone();
        text_input::register_menu_broker(cx, move |req, app| {
            st_ctx.update(app, |s, cx| {
                s.context_menu = None;
                s.text_input_menu = Some(req);
                cx.notify();
            });
        });

        let youtube_search_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Search archive..."))
                .text_size(px(crate::ui::theme::ft(SEARCH_INPUT_TEXT_PX)))
        });
        let music_search_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Search music..."))
                .text_size(px(crate::ui::theme::ft(SEARCH_INPUT_TEXT_PX)))
        });
        let details_episode_search_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Find episode..."))
                .text_size(px(crate::ui::theme::ft(EPISODE_SEARCH_TEXT_PX)))
        });

        let sub_state = cx.observe(&state, |this, state_entity, cx| {
            let (
                cur_gen,
                s_epoch,
                eps_loading,
                in_details,
                ui_scale,
                d_item,
                d_season,
                ep_search_empty,
                music_active,
            ) = {
                let r = state_entity.read(cx);
                (
                    r.content_generation,
                    r.season_scroll_epoch,
                    r.details_episodes_loading,
                    r.selected_media_for_details.is_some(),
                    r.home_prefs.ui_scale.factor(1440.0),
                    r.selected_media_for_details.as_ref().map(|m| m.id.clone()),
                    r.selected_season_id.clone(),
                    r.details_episode_search.is_empty(),
                    r.music_player.is_some(),
                )
            };
            if music_active && !this.music_poll_running {
                this.start_music_poll_loop(cx);
            }
            // These inputs live for the whole session, so follow font-scale changes here.
            let search_px = px(crate::ui::theme::ft(SEARCH_INPUT_TEXT_PX));
            let episode_px = px(crate::ui::theme::ft(EPISODE_SEARCH_TEXT_PX));
            this.youtube_search_input
                .update(cx, |i, cx| i.set_text_size(search_px, cx));
            this.music_search_input
                .update(cx, |i, cx| i.set_text_size(search_px, cx));
            this.details_episode_search_input
                .update(cx, |i, cx| i.set_text_size(episode_px, cx));
            if cur_gen != this.last_content_generation {
                this.last_content_generation = cur_gen;
                this.artwork = Default::default();
                this.youtube_search_input.update(cx, |i, cx| i.clear(cx));
                this.music_search_input.update(cx, |i, cx| i.clear(cx));
                this.details_episode_search_input
                    .update(cx, |i, cx| i.clear(cx));
                this.main_scroll.jump_to(0.0);
            }
            let d_key = (d_item, d_season);
            if d_key != this.last_details_season_key {
                this.last_details_season_key = d_key;
                this.details_episode_search_input
                    .update(cx, |i, cx| i.clear(cx));
            } else if ep_search_empty && !this.details_episode_search_input.read(cx).is_empty() {
                this.details_episode_search_input
                    .update(cx, |i, cx| i.clear(cx));
            }
            if s_epoch != this.last_season_scroll_epoch && !eps_loading && in_details {
                this.last_season_scroll_epoch = s_epoch;
                this.start_season_smooth_scroll(ui_scale, cx);
            }
            this.sync_discover_page(cx);
            this.sync_modal(cx);
            cx.notify();
        });

        let st_y = state.clone();
        let sub_y = cx.subscribe(
            &youtube_search_input,
            move |_, _, ev: &TextInputEvent, cx| {
                if let TextInputEvent::Change(q) = ev {
                    let q = q.clone();
                    st_y.update(cx, |s, cx| {
                        s.youtube_search = q;
                        cx.notify();
                    });
                }
            },
        );

        let st_mu = state.clone();
        let sub_mu = cx.subscribe(&music_search_input, move |_, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Change(q) = ev {
                let q = q.clone();
                st_mu.update(cx, |s, cx| {
                    s.music_search = q;
                    cx.notify();
                });
            }
        });

        let st_ep = state.clone();
        let sub_ep = cx.subscribe(
            &details_episode_search_input,
            move |_, _, ev: &TextInputEvent, cx| {
                if let TextInputEvent::Change(q) = ev {
                    let q = q.clone();
                    st_ep.update(cx, |s, cx| {
                        s.details_episode_search = q;
                        cx.notify();
                    });
                }
            },
        );

        let main_image_cache = RetainAllImageCache::new(cx);
        let sub_hover = cx.subscribe(&state, |this, _, event: &super::artwork::CardHover, cx| {
            this.artwork.on_hover(event, cx);
        });
        let menu_music_active = state.read(cx).music_mode == MusicMode::StartupAndMenu;

        let mut app = Self {
            state,
            menu_music_active,
            startup_splash_phase: StartupSplashPhase::Visible,
            startup_backdrop_ready: false,
            discover_page: None,
            focus_handle: cx.focus_handle(),
            main_image_cache,
            artwork: Default::default(),
            main_scroll: ScrollAreaHandle::new().with_physics(
                SmoothScrollConfig::new()
                    .with_smoothing_half_life_secs(0.05)
                    .with_programmatic_duration_secs(0.2),
            ),
            cw_scroll: ScrollHandle::new(),
            cw_only_scroll: ScrollHandle::new(),
            rec_all_scroll: ScrollHandle::new(),
            rec_mov_scroll: ScrollHandle::new(),
            rec_shw_scroll: ScrollHandle::new(),
            rec_nextup_scroll: ScrollHandle::new(),
            cast_scroll: ScrollHandle::new(),
            nav_scroll: ScrollHandle::new(),
            youtube_search_input,
            music_search_input,
            details_episode_search_input,
            mounted_modal_key: None,
            mounted_modal: None,
            pending_modal_focus: false,
            needs_root_focus: true,
            last_nav_key: ("home".into(), None),
            last_content_generation: 0,
            last_season_scroll_epoch: 0,
            last_details_season_key: (None, None),
            appearance_observed: false,
            native_title_bar_hidden: false,
            last_applied_is_light: None,
            music_seek_bounds: Rc::new(Cell::new(Bounds::default())),
            music_vol_bounds: Rc::new(Cell::new(Bounds::default())),
            music_dragging_seek: false,
            music_dragging_vol: false,
            music_seek_hovered: false,
            music_vol_hovered: false,
            music_poll_running: false,
            _subs: vec![sub_state, sub_y, sub_mu, sub_ep, sub_hover],
        };
        app.sync_discover_page(cx);
        app.sync_modal(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(STARTUP_SPLASH_MINIMUM_MS))
                .await;
            let mut backdrop_waited_ms = 0;
            loop {
                let mut is_initializing = true;
                let mut backdrop_ready = false;
                if this
                    .update(cx, |this, cx| {
                        let state = this.state.read(cx);
                        is_initializing = state.is_initializing || state.is_loading_content;
                        backdrop_ready = this.startup_backdrop_ready
                            || backdrop_waited_ms >= STARTUP_BACKDROP_WAIT_LIMIT_MS;
                    })
                    .is_err()
                {
                    return;
                }
                if !is_initializing && backdrop_ready {
                    break;
                }
                if !is_initializing {
                    backdrop_waited_ms = backdrop_waited_ms.saturating_add(200);
                }
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            if this
                .update(cx, |this, cx| {
                    if this.startup_splash_phase == StartupSplashPhase::Visible {
                        this.startup_splash_phase = StartupSplashPhase::Fading;
                        cx.notify();
                    }
                })
                .is_err()
            {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(STARTUP_SPLASH_FADE_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.startup_splash_phase == StartupSplashPhase::Fading {
                    this.startup_splash_phase = StartupSplashPhase::Hidden;
                    cx.notify();
                }
            });
        })
        .detach();
        app
    }

    fn sync_discover_page(&mut self, cx: &mut Context<Self>) {
        let recommendation_seed = self
            .state
            .read(cx)
            .selected_media_for_details
            .as_ref()
            .and_then(|item| {
                let id = item.provider_id("Tmdb")?.parse::<i64>().ok()?;
                match item.media_type.as_deref() {
                    Some(kind) if kind.eq_ignore_ascii_case("movie") => {
                        Some(crate::backend::seerr::SeerrRecommendationSeed::Movie(id))
                    }
                    Some(kind)
                        if kind.eq_ignore_ascii_case("series")
                            || kind.eq_ignore_ascii_case("tv") =>
                    {
                        Some(crate::backend::seerr::SeerrRecommendationSeed::Tv(id))
                    }
                    _ => None,
                }
            });
        let should_mount = self.state.read(cx).active_view_category() == ViewCategory::Discover
            || self.state.read(cx).seerr.is_some()
            || recommendation_seed.is_some();
        if self.discover_page.is_none() && should_mount {
            let state = self.state.clone();
            let page = cx.new(|cx| SeerrPage::new(state, cx));
            let page_observer = cx.observe(&page, |_, _, cx| cx.notify());
            self._subs.push(page_observer);
            self.discover_page = Some(page);
        }
        if let (Some(page), Some(recommendation_seed)) =
            (self.discover_page.as_ref(), recommendation_seed)
        {
            page.update(cx, |page, cx| {
                page.ensure_recommendations(recommendation_seed, cx)
            });
        }
        if let Some(page) = self.discover_page.as_ref() {
            page.update(cx, |page, cx| page.ensure_authenticated(cx));
        }
    }

    fn start_music_poll_loop(&mut self, cx: &mut Context<Self>) {
        if self.music_poll_running {
            return;
        }
        self.music_poll_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                let mut keep_going = false;
                let updated = this.update(cx, |this, cx| {
                    keep_going = this.state.update(cx, |s, cx| s.poll_music_player_tick(cx));
                    if keep_going {
                        cx.notify();
                    } else {
                        this.music_poll_running = false;
                    }
                });
                if updated.is_err() || !keep_going {
                    let _ = this.update(cx, |this, _| {
                        this.music_poll_running = false;
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_music_seek_x(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some(frac) = bounds_fraction_x(self.music_seek_bounds.get(), mouse_x) else {
            return;
        };
        self.state.update(cx, |s, cx| {
            if let Some(mp) = s.music_player.as_ref() {
                let snap = mp.player.snapshot();
                let dur = if snap.duration_secs > 0.1 {
                    snap.duration_secs
                } else {
                    mp.current_item
                        .total_duration_seconds
                        .filter(|&d| d > 0)
                        .unwrap_or_else(|| {
                            mp.current_item.duration_minutes.max(0).saturating_mul(60)
                        }) as f64
                };
                if dur > 0.1 {
                    s.music_seek_absolute(frac as f64 * dur, cx);
                }
            }
        });
        cx.notify();
    }

    fn apply_music_vol_x(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some(frac) = bounds_fraction_x(self.music_vol_bounds.get(), mouse_x) else {
            return;
        };
        self.state.update(cx, |s, cx| {
            s.music_set_volume((frac as f64) * 100.0, cx);
        });
        cx.notify();
    }

    pub fn state_entity(&self) -> Entity<CrustyFinState> {
        self.state.clone()
    }

    fn start_season_smooth_scroll(&mut self, ui_scale: f32, cx: &mut Context<Self>) {
        let target =
            (self.main_scroll.offset() + 230.0 * ui_scale).min(self.main_scroll.max_offset());
        self.main_scroll.scroll_to(target);
        cx.notify();
    }

    fn sync_modal(&mut self, cx: &mut Context<Self>) {
        let desired = self.state.read(cx).active_modal.clone();
        if desired == self.mounted_modal_key {
            return;
        }
        let closing_modal = self.mounted_modal_key.is_some() && desired.is_none();
        self.mounted_modal_key = desired.clone();
        if closing_modal {
            self.needs_root_focus = true;
        }
        let seerr_page = self.discover_page.clone();
        self.mounted_modal = desired.map(|modal| {
            let st = self.state.clone();
            self.pending_modal_focus = true;
            match modal {
                ActiveModal::StartupWizard => {
                    MountedModal::StartupWizard(cx.new(|cx| StartupWizardModal::new(st, cx)))
                }
                ActiveModal::ProfileSwitcher { sign_in_to } => MountedModal::ProfileSwitcher(
                    cx.new(|cx| ProfileSwitcherModal::new(st, sign_in_to, cx)),
                ),
                ActiveModal::Settings(tab) => {
                    MountedModal::Settings(cx.new(|cx| SettingsModal::new(st, tab, cx)))
                }
                ActiveModal::QuickSearch => MountedModal::QuickSearch(
                    cx.new(|cx| QuickSearchModal::new(st, seerr_page.clone(), cx)),
                ),
                ActiveModal::ServerDashboard => {
                    MountedModal::ServerDashboard(cx.new(|cx| ServerDashboardModal::new(st, cx)))
                }
                ActiveModal::EditImages {
                    item_id,
                    item_name,
                    origin,
                    ..
                } => MountedModal::EditImages(
                    cx.new(|cx| EditImagesModal::new(st, item_id, item_name, origin, cx)),
                ),
                ActiveModal::EditMetadata {
                    item_id,
                    item_name,
                    item_type,
                    initial_identify,
                    origin,
                } => MountedModal::EditMetadata(cx.new(|cx| {
                    EditMetadataModal::new(
                        st,
                        item_id,
                        item_name,
                        item_type,
                        initial_identify,
                        origin,
                        cx,
                    )
                })),
                ActiveModal::MediaInfo(item_id, origin) => MountedModal::MediaInfo(
                    cx.new(|cx| MediaInfoModal::new(st, item_id, origin, cx)),
                ),
            }
        });
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.youtube_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            || self
                .music_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .details_episode_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .discover_page
                .as_ref()
                .is_some_and(|page| page.read(cx).is_text_input_focused(window, cx))
    }

    fn is_discover_details_open(&self, cx: &gpui::App) -> bool {
        self.discover_page
            .as_ref()
            .is_some_and(|page| page.read(cx).selected_media().is_some())
    }

    fn on_quick_search(
        &mut self,
        _: &crate::QuickSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        self.state.update(cx, |s, cx| {
            if s.active_session.is_some() && s.active_modal.is_none() {
                s.active_modal = Some(ActiveModal::QuickSearch);
                cx.notify();
            }
        });
    }

    fn on_toggle_fullscreen(
        &mut self,
        _: &crate::ToggleFullscreen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        window.toggle_fullscreen();
        cx.notify();
    }

    fn on_open_settings(
        &mut self,
        _: &crate::OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        self.state.update(cx, |s, cx| {
            if s.active_session.is_some() && s.active_modal.is_none() {
                s.active_modal = Some(ActiveModal::Settings(SettingsTab::HomeLayout));
                cx.notify();
            }
        });
    }

    fn on_refresh_view(
        &mut self,
        _: &crate::RefreshView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        self.state.update(cx, |s, cx| {
            if s.active_session.is_some() && s.active_modal.is_none() {
                s.refresh_current_view(cx);
            }
        });
    }

    fn on_go_back(&mut self, _: &crate::GoBack, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        self.state.update(cx, |s, cx| {
            if s.active_modal.is_none() {
                s.navigate_back(cx);
            }
        });
    }

    fn on_go_forward(&mut self, _: &crate::GoForward, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        self.state.update(cx, |s, cx| {
            if s.active_modal.is_none() {
                s.navigate_forward(cx);
            }
        });
    }

    /// Escape and mouse Back can dismiss a text menu above a dialog, but not the dialog itself;
    /// Escape goes on to `escape_modal` for that.
    fn dismiss_active_overlay(s: &mut CrustyFinState, cx: &mut Context<CrustyFinState>) -> bool {
        if s.text_input_menu.is_some() {
            s.text_input_menu = None;
            cx.notify();
            return true;
        }
        if s.active_modal.is_some() {
            return false;
        }
        if s.context_menu.is_some() {
            s.context_menu = None;
            cx.notify();
            return true;
        }
        if s.details_more_menu_open {
            s.details_more_menu_open = false;
            cx.notify();
            return true;
        }
        if s.details_season_dropdown_open {
            s.details_season_dropdown_open = false;
            cx.notify();
            return true;
        }
        if s.open_sort_dropdown.take().is_some() {
            cx.notify();
            return true;
        }
        if let Some(mp) = s.music_player.as_mut()
            && (mp.art_expanded || mp.queue_open)
        {
            mp.art_expanded = false;
            mp.queue_open = false;
            cx.notify();
            return true;
        }
        false
    }

    fn on_escape(&mut self, _: &crate::EscapePressed, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.read(cx).active_modal.is_none()
            && let Some(player) = self.state.read(cx).active_inbuilt_player.clone()
        {
            player.update(cx, |v, cx| v.handle_escape(window, cx));
            return;
        }
        if let Some(page) = self.discover_page.as_ref()
            && page.read(cx).selected_media().is_some()
        {
            page.update(cx, |page, cx| page.close_details(cx));
            self.needs_root_focus = true;
            return;
        }
        if self.is_any_text_input_focused(window, cx) && self.mounted_modal.is_none() {
            self.focus_handle.focus(window);
            return;
        }
        let mut closed_something = false;
        let mut over_modal = false;
        self.state.update(cx, |s, cx| {
            if Self::dismiss_active_overlay(s, cx) {
                closed_something = true;
                return;
            }
            if s.active_modal.is_some() {
                over_modal = true;
                return;
            }
            // Escape closes a details page or music drill-down; it never hops between top-level
            // tabs. Mouse Back, Alt+Left and Backspace walk the full history.
            let in_subpage =
                s.selected_media_for_details.is_some() || s.music_drill_title.is_some();
            if in_subpage && s.navigate_back(cx) {
                closed_something = true;
            }
        });
        if over_modal {
            self.escape_modal(window, cx);
            return;
        }
        if closed_something && self.state.read(cx).active_modal.is_none() {
            self.needs_root_focus = true;
        }
    }

    /// Escape over a dialog: it first backs out of whatever is open inside it (a confirmation, a
    /// prompt, a sub-page), then closes the way its X does. The first-run wizard has no X, and
    /// the profile picker has none until someone is signed in, so Escape leaves those open.
    fn escape_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let showing = self.state.read(cx).active_modal.clone();
        let Some(showing) = showing else {
            return;
        };
        if self.mounted_modal_key.as_ref() == Some(&showing) {
            let backed_out = match self.mounted_modal.clone() {
                Some(MountedModal::Settings(m)) => m.update(cx, |m, cx| m.back_out(cx)),
                Some(MountedModal::ProfileSwitcher(m)) => m.update(cx, |m, cx| m.back_out(cx)),
                Some(MountedModal::ServerDashboard(m)) => m.update(cx, |m, cx| m.back_out(cx)),
                Some(MountedModal::EditImages(m)) => m.update(cx, |m, cx| m.back_out(cx)),
                Some(MountedModal::EditMetadata(m)) => m.update(cx, |m, cx| m.back_out(cx)),
                Some(MountedModal::StartupWizard(_))
                | Some(MountedModal::QuickSearch(_))
                | Some(MountedModal::MediaInfo(_))
                | None => false,
            };
            if backed_out {
                return;
            }
        }
        // Typed edits that Esc would throw away: the first Esc only leaves the field (the dialog's
        // fields are what take focus in it).
        if matches!(showing, ActiveModal::EditMetadata { .. })
            && window
                .focused(cx)
                .is_some_and(|focused| focused != self.focus_handle)
        {
            self.focus_handle.focus(window);
            return;
        }
        self.state.update(cx, |s, cx| match showing {
            ActiveModal::StartupWizard => {}
            ActiveModal::ProfileSwitcher { .. } => {
                if s.active_session.is_some() {
                    s.active_modal = None;
                    cx.notify();
                }
            }
            ActiveModal::Settings(_) => s.dismiss_settings_modal(cx),
            ActiveModal::QuickSearch
            | ActiveModal::ServerDashboard
            | ActiveModal::EditImages { .. }
            | ActiveModal::EditMetadata { .. }
            | ActiveModal::MediaInfo(..) => {
                s.active_modal = None;
                cx.notify();
            }
        });
    }

    fn handle_root_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(player) = self.state.read(cx).active_inbuilt_player.clone() {
            // The player's keys, when its focus went elsewhere (a menu that held it closed, or the
            // window came back from picture-in-picture).
            if self.mounted_modal.is_none() && !self.is_any_text_input_focused(window, cx) {
                player.update(cx, |player, cx| player.handle_key(ev, window, cx));
            }
            return;
        }
        if self.mounted_modal.is_some()
            || self.is_any_text_input_focused(window, cx)
            || self.is_discover_details_open(cx)
        {
            return;
        }
        if self.state.read(cx).active_session.is_none() {
            return;
        }
        let mods = ev.keystroke.modifiers;
        if mods.control || mods.alt || mods.platform || mods.function {
            return;
        }

        let key = ev.keystroke.key.as_str();
        let show_details = self.state.read(cx).selected_media_for_details.is_some();
        let active_cat = self.state.read(cx).active_view_category();

        match key {
            "/" => {
                self.state.update(cx, |s, cx| {
                    s.active_modal = Some(ActiveModal::QuickSearch);
                    cx.notify();
                });
                cx.stop_propagation();
            }
            "1" | "2" | "3" | "4" | "5" | "6" => {
                let idx = key.parse::<usize>().unwrap_or(1) - 1;
                self.state.update(cx, |s, cx| {
                    if idx == 0 {
                        s.select_nav_view("home", cx);
                    } else if let Some(view) = s.library_views.get(idx - 1) {
                        let vid = view.id.clone();
                        s.select_nav_view(vid, cx);
                    }
                });
                cx.stop_propagation();
            }
            "backspace" => {
                let handled = self.state.update(cx, |s, cx| {
                    if s.active_modal.is_none() {
                        s.navigate_back(cx)
                    } else {
                        false
                    }
                });
                if handled {
                    cx.stop_propagation();
                }
            }
            "r" => {
                self.state.update(cx, |s, cx| s.refresh_current_view(cx));
                cx.stop_propagation();
            }
            "p" => {
                if let Some(it) = self.state.read(cx).current_details_or_hero_item() {
                    self.state.update(cx, |s, cx| {
                        s.play_item(it, None, None, None, true, cx);
                    });
                    cx.stop_propagation();
                }
            }
            "space" => {
                let st_read = self.state.read(cx);
                let in_hero_or_details = show_details
                    || (active_cat == ViewCategory::Home
                        && st_read.current_details_or_hero_item().is_some());
                if in_hero_or_details {
                    if let Some(it) = st_read.current_details_or_hero_item() {
                        self.state.update(cx, |s, cx| {
                            s.play_item(it, None, None, None, true, cx);
                        });
                        cx.stop_propagation();
                    }
                } else if st_read.music_player.is_some() {
                    self.state.update(cx, |s, cx| s.music_toggle_pause(cx));
                    cx.stop_propagation();
                }
            }
            "f" => {
                if let Some(it) = self.state.read(cx).current_details_or_hero_item() {
                    self.state.update(cx, |s, cx| s.toggle_favorite(it, cx));
                    cx.stop_propagation();
                }
            }
            "w" => {
                if let Some(it) = self.state.read(cx).current_details_or_hero_item() {
                    self.state.update(cx, |s, cx| s.toggle_watched(it, cx));
                    cx.stop_propagation();
                }
            }
            "i" => {
                if let Some(it) = self.state.read(cx).current_details_or_hero_item()
                    && crate::ui::components::context_menu::supports_media_info(
                        it.media_type.as_deref(),
                    )
                {
                    self.state.update(cx, |s, cx| {
                        let (origin, id) = s.admin_target(&it);
                        s.active_modal = Some(ActiveModal::MediaInfo(id, origin));
                        cx.notify();
                    });
                    cx.stop_propagation();
                }
            }
            "[" | "," => {
                if !show_details && active_cat == ViewCategory::Home {
                    self.state.update(cx, |s, cx| s.hero_prev(cx));
                    cx.stop_propagation();
                }
            }
            "]" | "." => {
                if !show_details && active_cat == ViewCategory::Home {
                    self.state.update(cx, |s, cx| s.hero_next(cx));
                    cx.stop_propagation();
                }
            }
            "left" => {
                if !show_details && active_cat == ViewCategory::Home {
                    self.state.update(cx, |s, cx| s.hero_prev(cx));
                    cx.stop_propagation();
                }
            }
            "right" => {
                if !show_details && active_cat == ViewCategory::Home {
                    self.state.update(cx, |s, cx| s.hero_next(cx));
                    cx.stop_propagation();
                }
            }
            "enter" => {
                if !show_details
                    && active_cat == ViewCategory::Home
                    && let Some(hero) = self.state.read(cx).current_details_or_hero_item()
                {
                    self.state.update(cx, |s, cx| s.open_details(hero, cx));
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    }
}

impl Focusable for CrustyFinApp {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CrustyFinApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _perf = crate::perf::span(crate::perf::Span::App);
        transitions::begin_frame();
        crate::ui::components::hero_banner::begin_frame();
        window_frame::sync_main_window(window);
        // Images that failed while the server was unreachable are cached as failures by GPUI; once
        // the server answers again, evict them from every image cache so they reload.
        let retry = crate::http::take_retryable_image_failures();
        if !retry.is_empty() {
            let resources: Vec<Resource> = retry
                .into_iter()
                .map(|u| Resource::Uri(SharedUri::from(u)))
                .collect();
            self.main_image_cache.update(cx, |c, cx| {
                for res in &resources {
                    c.remove(res, window, cx);
                }
            });
            crate::ui::widgets::cover_image::evict_cover_uris(&resources, window, cx);
            for res in &resources {
                cx.remove_asset::<gpui::ImgResourceLoader>(res);
            }
            log::info!(
                "Retrying {} image(s) that failed while the server was unreachable",
                resources.len()
            );
        }
        if !self.appearance_observed {
            self.appearance_observed = true;
            let sub = cx.observe_window_appearance(window, |this, win, cx| {
                let is_light = matches!(
                    win.appearance(),
                    gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
                );
                this.state
                    .update(cx, |s, cx| s.set_system_is_light(is_light, cx));
                crate::update_native_window_theme(win, !theme::is_light_mode());
                cx.notify();
            });
            self._subs.push(sub);
        }
        let sys_light = matches!(
            window.appearance(),
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        );
        if self.state.read(cx).system_is_light != sys_light {
            self.state
                .update(cx, |s, cx| s.set_system_is_light(sys_light, cx));
        }
        let cur_light = theme::is_light_mode();
        if self.last_applied_is_light != Some(cur_light) {
            self.last_applied_is_light = Some(cur_light);
            crate::update_native_window_theme(window, !cur_light);
        }

        if self.pending_modal_focus {
            self.pending_modal_focus = false;
            // A dialog that takes focus outranks an older request to focus the page behind it;
            // left set, that request would pull focus back out of the dialog on the next frame
            // (the first-run wizard's address field lost its caret this way).
            self.needs_root_focus = false;
            match &self.mounted_modal {
                Some(MountedModal::StartupWizard(w)) => w.read(cx).focus_initial(window, cx),
                Some(MountedModal::ProfileSwitcher(p)) => p.read(cx).focus_initial(window, cx),
                Some(MountedModal::QuickSearch(q)) => q.read(cx).focus_input(window, cx),
                _ => {}
            }
        } else if self.needs_root_focus
            || (self.mounted_modal.is_none() && window.focused(cx).is_none())
        {
            self.needs_root_focus = false;
            self.focus_handle.focus(window);
        }
        // A focused field can stop being drawn, as when a dialog goes to another page, and GPUI
        // then sends keys nowhere: Escape and the shortcuts stop working. Once this frame is
        // drawn, if focus hasn't moved since and nothing drawn holds it, the root takes it.
        let root = self.focus_handle.clone();
        let focus_at_render = window.focused(cx);
        window.on_next_frame(move |window, cx| {
            if window.focused(cx) == focus_at_render && !root.contains_focused(window, cx) {
                window.focus(&root);
            }
        });

        self.artwork
            .warm(&self.state, &self.main_image_cache, window, cx);

        let nav_key = {
            let st = self.state.read(cx);
            (
                st.active_view_id.clone(),
                st.selected_media_for_details
                    .as_ref()
                    .map(|m| m.id.clone())
                    .or_else(|| {
                        (st.active_view_category() == ViewCategory::Music)
                            .then(|| {
                                st.music_drill_title
                                    .as_ref()
                                    .map(|t| format!("music-drill:{t}"))
                            })
                            .flatten()
                    }),
            )
        };
        if nav_key != self.last_nav_key {
            self.last_nav_key = nav_key;
            crate::ui::widgets::virtual_grid::reset();
            self.main_scroll.jump_to(0.0);
            self.cast_scroll.set_offset(point(px(0.), px(0.)));
            transitions::cancel_horizontal_scroll("det-cast-scroll");
            if self.mounted_modal.is_none() {
                self.needs_root_focus = true;
                self.focus_handle.focus(window);
            }
        }

        let details_ambient_source = {
            let st = self.state.read(cx);
            let in_music_drill =
                st.active_view_category() == ViewCategory::Music && st.music_drill_title.is_some();
            if let Some(item) = st.selected_media_for_details.as_ref() {
                let primary = if !item.backdrop_url.is_empty() {
                    item.backdrop_url.clone()
                } else {
                    item.poster_url.clone()
                };
                Some((item.id.clone(), primary, item.poster_url.clone()))
            } else if in_music_drill {
                let item_opt = st
                    .music_drill_item
                    .as_ref()
                    .or_else(|| st.music_drill_items.first());
                item_opt.and_then(|item| {
                    let primary = if !item.poster_url.is_empty() {
                        item.poster_url.clone()
                    } else {
                        item.backdrop_url.clone()
                    };
                    if primary.is_empty() && item.backdrop_url.is_empty() {
                        None
                    } else {
                        Some((
                            format!("music-{}", item.id),
                            primary,
                            item.backdrop_url.clone(),
                        ))
                    }
                })
            } else {
                None
            }
        };

        let inherit_backdrop = self.state.read(cx).theme_prefs.inherit_details_backdrop;
        let details_ambient = details_ambient_source.map(|(item_id, bg_uri, fb_uri)| {
            if !inherit_backdrop {
                return AmbientPagePalette::neutral();
            }
            let raw_pal =
                resolve_backdrop_ambient(&self.main_image_cache, &bg_uri, &fb_uri, window, cx);
            let target_t = if raw_pal.is_tinted { 1.0 } else { 0.0 };
            let anim_key = format!("det-ambient-{}", item_id);
            transitions::set_target(&anim_key, target_t, 280, window, cx);
            let t = transitions::get_or_init(&anim_key, target_t);
            raw_pal.blend_from_neutral(t)
        });

        let startup_splash_visible = self.startup_splash_phase != StartupSplashPhase::Hidden;
        let startup_splash_fading = self.startup_splash_phase == StartupSplashPhase::Fading;
        let state = self.state.read(cx);
        let win_handle = window.window_handle();
        let need_win_handle = state.main_window_handle != Some(win_handle);
        if need_win_handle {
            self.state.update(cx, |s, _| {
                s.main_window_handle = Some(win_handle);
            });
        }
        if startup_splash_visible && !self.startup_backdrop_ready {
            let (is_initializing, is_loading_content, primary_uri, fallback_uri) = {
                let state = self.state.read(cx);
                let hero = if state.hero_items.is_empty() {
                    None
                } else {
                    state
                        .hero_items
                        .get(state.hero_index % state.hero_items.len())
                };
                let primary_uri = hero.and_then(|item| {
                    let uri = if item.backdrop_url.is_empty() {
                        &item.poster_url
                    } else {
                        &item.backdrop_url
                    };
                    (!uri.is_empty()).then(|| uri.clone())
                });
                let fallback_uri = hero.map(|item| item.poster_url.clone()).unwrap_or_default();
                (
                    state.is_initializing,
                    state.is_loading_content,
                    primary_uri,
                    fallback_uri,
                )
            };
            if !is_initializing && !is_loading_content {
                self.startup_backdrop_ready = primary_uri.as_ref().map_or(true, |primary| {
                    startup_hero_backdrop_ready(
                        primary,
                        &fallback_uri,
                        &self.main_image_cache,
                        window,
                        cx,
                    )
                });
            }
        }
        let state = self.state.read(cx);
        let vp = window.viewport_size();
        let metrics =
            DisplayMetrics::compute_for(vp.width.into(), vp.height.into(), &state.home_prefs);
        crate::ui::widgets::virtual_grid::begin_frame(
            -self.main_scroll.offset(),
            f32::from(vp.height),
            f32::from(vp.width),
        );
        let show_details = state.selected_media_for_details.is_some();
        let details_open = show_details || self.is_discover_details_open(cx);
        let playback_active =
            state.active_inbuilt_player.is_some() || !state.active_external_sessions.is_empty();
        let should_play_menu_music =
            state.music_mode == MusicMode::StartupAndMenu && !details_open && !playback_active;
        if should_play_menu_music != self.menu_music_active {
            self.menu_music_active = should_play_menu_music;
            let result = if should_play_menu_music {
                crate::audio::start_menu_music(state.music_volume_pct)
            } else if details_open {
                crate::audio::play_menu_music_outro()
            } else {
                crate::audio::fade_out_menu_music()
            };
            if let Err(error) = result {
                log::warn!("Could not update menu music playback: {error:#}");
            }
        }
        let active_cat = state.active_view_category();
        let page_transition_key = format!(
            "main-page-{}-{}",
            state.active_view_id,
            state
                .selected_media_for_details
                .as_ref()
                .map(|item| item.id.as_str())
                .unwrap_or("catalog")
        );
        let show_loading_indicator = match active_cat {
            ViewCategory::Home => state.is_initializing || state.is_loading_content,
            ViewCategory::Movies => state.active_movies_loading(),
            ViewCategory::TvShows => state.active_shows_loading(),
            ViewCategory::YouTube => {
                (state.is_loading_content || state.is_initializing)
                    && state.youtube_catalog.is_empty()
            }
            ViewCategory::Music => state.music_loading,
            ViewCategory::Playlists => state.playlists_loading,
            ViewCategory::LiveTv => state.live_tv_loading,
            ViewCategory::Other => state.active_custom_loading(),
            ViewCategory::Discover => false,
            ViewCategory::Downloads => false,
        };
        let in_music_drill = active_cat == ViewCategory::Music && state.music_drill_title.is_some();
        let home_prefs = state.home_prefs.normalized();
        let hero_is_top = home_prefs
            .sections
            .iter()
            .find(|s| s.enabled)
            .map(|s| s.kind == HomeSectionKind::HeroSpotlight)
            .unwrap_or(false)
            && !state.hero_items.is_empty();
        let has_top_backdrop =
            show_details || in_music_drill || (active_cat == ViewCategory::Home && hero_is_top);
        let is_scrolled = self.main_scroll.offset() > 20.0;
        let desired_nav_alpha = if !has_top_backdrop || is_scrolled {
            1.0
        } else {
            0.0
        };
        transitions::set_target("top-nav-alpha", desired_nav_alpha, 210, window, cx);
        let nav_alpha = transitions::get_or_init("top-nav-alpha", desired_nav_alpha);

        let auth_failed = state.session_auth_failed;
        let toast = state.toast.clone();
        let ctx_menu = state.context_menu.clone();
        let txt_menu = state.text_input_menu.clone();
        let inbuilt_player = state.active_inbuilt_player.clone();
        let player_covers = inbuilt_player.is_some();
        let active_music_snap = if inbuilt_player.is_none() {
            state.music_player.as_ref().map(|mp| mp.player.snapshot())
        } else {
            None
        };
        let has_music_bar = active_music_snap.is_some();
        let music_art_expanded = state
            .music_player
            .as_ref()
            .is_some_and(|mp| mp.art_expanded);
        let music_queue_open = state.music_player.as_ref().is_some_and(|mp| mp.queue_open);
        let bar_h = music_bar_height(&metrics);
        let entity = self.state.clone();
        let seerr_recommendations = self
            .discover_page
            .as_ref()
            .map(|page| page.read(cx).movie_recommendations_snapshot())
            .unwrap_or_default();
        let discover_details = (active_cat == ViewCategory::Discover || show_details)
            .then(|| {
                self.discover_page.as_ref().and_then(|page| {
                    page.read(cx)
                        .selected_media()
                        .map(|media| (page.clone(), media))
                })
            })
            .flatten();

        let root_bg = details_ambient
            .as_ref()
            .filter(|p| p.is_tinted)
            .map(|p| p.page_deep)
            .unwrap_or_else(colors::canvas);

        // Desktops that leave the title bar to the app (GNOME on Wayland) get ours. Over the
        // player it comes and goes with the player's controls.
        let player_hud = inbuilt_player.as_ref().map(|p| p.read(cx).hud_visible());
        let bar_surface = match player_hud {
            None => Some(window_frame::BarSurface::Page),
            Some(hud) => hud.then_some(window_frame::BarSurface::Video),
        };
        // Optionally the desktop's own title bar goes too while the controls are hidden (#3).
        let hide_native_bar = state.media_prefs.hide_title_bar_during_playback
            && player_hud == Some(false)
            && !window.is_fullscreen()
            && !window.is_maximized();
        if self.native_title_bar_hidden != hide_native_bar {
            self.native_title_bar_hidden = hide_native_bar;
            crate::set_native_title_bar_hidden(window, hide_native_bar);
        }
        let frame_bar = bar_surface
            .filter(|_| window_frame::title_bar_height() > 0.0)
            .map(|surface| {
                let st = self.state.clone();
                window_frame::title_bar(
                    window,
                    surface,
                    Rc::new(move |window, cx| close_main_window(&st, window, cx)),
                )
            });
        let frame_edges = window_frame::resize_edges(window);

        image_cache(self.main_image_cache.clone())
            .size_full()
            .relative()
            .child(
                div()
                    .id("crustyfin-root")
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(root_bg)
                    .font_family(theme::interface_font())
                    .text_color(colors::text_primary())
                    .track_focus(&self.focus_handle)
                    .on_action(cx.listener(Self::on_quick_search))
                    .on_action(cx.listener(Self::on_escape))
                    .on_action(cx.listener(Self::on_toggle_fullscreen))
                    .on_action(cx.listener(Self::on_open_settings))
                    .on_action(cx.listener(Self::on_refresh_view))
                    .on_action(cx.listener(Self::on_go_back))
                    .on_action(cx.listener(Self::on_go_forward))
                    .on_key_down(cx.listener(Self::handle_root_key_down))
                    .on_mouse_down(
                        MouseButton::Navigate(gpui::NavigationDirection::Back),
                        cx.listener(|this, _, window, cx| {
                            if this.state.read(cx).active_modal.is_none()
                                && let Some(player) = this.state.read(cx).active_inbuilt_player.clone()
                            {
                                player.update(cx, |v, cx| v.handle_escape(window, cx));
                                cx.stop_propagation();
                                return;
                            }
                            this.state.update(cx, |s, cx| {
                                if !Self::dismiss_active_overlay(s, cx) && s.active_modal.is_none() {
                                    s.navigate_back(cx);
                                }
                            });
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Navigate(gpui::NavigationDirection::Forward),
                        cx.listener(|this, _, _, cx| {
                            if this.state.read(cx).active_inbuilt_player.is_some() {
                                return;
                            }
                            this.state.update(cx, |s, cx| {
                                if s.active_modal.is_none()
                                    && s.context_menu.is_none()
                                    && s.text_input_menu.is_none()
                                {
                                    s.navigate_forward(cx);
                                }
                            });
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                        if this.music_dragging_seek {
                            this.apply_music_seek_x(ev.position.x, cx);
                        } else if this.music_dragging_vol {
                            this.apply_music_vol_x(ev.position.x, cx);
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if this.music_dragging_seek || this.music_dragging_vol {
                            this.music_dragging_seek = false;
                            this.music_dragging_vol = false;
                            cx.notify();
                        }
                    }))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if this.music_dragging_seek || this.music_dragging_vol {
                            this.music_dragging_seek = false;
                            this.music_dragging_vol = false;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.state.update(cx, |s, cx| {
                            let mut changed = false;
                            if s.details_more_menu_open {
                                s.details_more_menu_open = false;
                                changed = true;
                            }
                            if s.details_season_dropdown_open {
                                s.details_season_dropdown_open = false;
                                changed = true;
                            }
                            if s.open_sort_dropdown.take().is_some() {
                                changed = true;
                            }
                            if let Some(mp) = s.music_player.as_mut()
                                && mp.queue_open {
                                    mp.queue_open = false;
                                    changed = true;
                                }
                            if changed {
                                cx.notify();
                            }
                        });
                    }))
                    // The built-in player covers the whole window, so the browse UI under it is
                    // not built while it plays: otherwise every video frame would lay it out.
                    .when(!player_covers, |root| root.child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                    // Main Vertical Scroll Container
                    .child(
                        scroll_area("main-viewport-scroll", &self.main_scroll)
                            .size_full()
                            .smooth(true)
                            .direct_pixel_scroll(true)
                            .overlay_scrollbar(false)
                            .on_reach_end(500.0, {
                                let state = entity.clone();
                                let discover_page = self.discover_page.clone();
                                let modal_open = self.mounted_modal.is_some();
                                move |window, cx| {
                                    let category = state.read(cx).active_view_category();
                                    if !modal_open {
                                        match category {
                                            ViewCategory::Discover => {
                                                if let Some(page) = discover_page {
                                                    page.update(cx, |page, cx| page.load_more(cx));
                                                }
                                            }
                                            ViewCategory::Movies | ViewCategory::TvShows => {
                                                state.update(cx, |s, cx| match category {
                                                    ViewCategory::Movies
                                                        if s.movies_visible_limit
                                                            < s.active_movies_items().len() =>
                                                    {
                                                        s.movies_visible_limit += 80;
                                                        cx.notify();
                                                    }
                                                    ViewCategory::TvShows
                                                        if s.shows_visible_limit
                                                            < s.active_shows_items().len() =>
                                                    {
                                                        s.shows_visible_limit += 80;
                                                        cx.notify();
                                                    }
                                                    _ => {}
                                                });
                                            }
                                            _ => {}
                                        }
                                    }
                                    window.refresh();
                                }
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .map(|scroll_body| {
                        if show_details {
                            let pal = details_ambient.unwrap_or_else(AmbientPagePalette::neutral);
                            return scroll_body.child(render_details_page(
                                state,
                                entity.clone(),
                                &metrics,
                                &pal,
                                &self.details_episode_search_input,
                                &self.cast_scroll,
                                self.discover_page.as_ref(),
                                &seerr_recommendations,
                            ));
                        }
                        if auth_failed {
                            let st_reauth = entity.clone();
                            return scroll_body.child(
                                div()
                                    .pt(px(120.))
                                    .pb(px(80.))
                                    .px(px(32.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(16.))
                                    .child(icon(IconName::ShieldCheck, 40., colors::amber_light()))
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(22.)))
                                            .font_weight(gpui::FontWeight::BLACK)
                                            .text_color(colors::text_primary())
                                            .child(tr("Session Expired or Revoked")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .text_color(colors::text_muted())
                                            .child(tr("Re-authenticate your Jellyfin profile to resume browsing.")),
                                    )
                                    .child({
                                        let reauth_t = transitions::is_hover_animated("reauth-btn");
                                        div()
                                            .id("reauth-btn")
                                            .relative()
                                            .cursor(CursorStyle::PointingHand)
                                            .px(px(22.))
                                            .py(px(10.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                            .text_color(colors::on_accent())
                                            .on_hover(|hovered, window, cx| {
                                                transitions::set_target(
                                                    "reauth-btn",
                                                    if *hovered { 1.0 } else { 0.0 },
                                                    175,
                                                    window,
                                                    cx,
                                                );
                                            })
                                            .on_click(move |_, _, cx| {
                                                st_reauth.update(cx, |s, cx| {
                                                    s.open_profile_switcher(None, cx);
                                                });
                                            })
                                            .child(hover_pill_layer(
                                                reauth_t,
                                                2.0,
                                                radii::pill(),
                                                lerp_hsla(
                                                    colors::accent(),
                                                    colors::accent_hover(),
                                                    reauth_t,
                                                ),
                                                colors::accent(),
                                                colors::hover_glow(),
                                                0.36,
                                            ))
                                            .child(tr("Sign In Again"))
                                    }),
                            );
                        }

                        if state.active_session.is_none() && state.is_initializing {
                            return scroll_body.child(
                                crate::ui::components::loading_skeleton::render_home_loading_screen(
                                    state,
                                    &metrics,
                                ),
                            );
                        }

                        match active_cat {
                            ViewCategory::Home => {
                                if (state.is_initializing || state.is_loading_content)
                                    && state.hero_items.is_empty()
                                    && state.continue_watching.is_empty()
                                    && state.next_up_shows.is_empty()
                                    && state.recently_added.is_empty()
                                    && state.recently_added_movies.is_empty()
                                    && state.recently_added_shows.is_empty()
                                {
                                    return scroll_body.child(
                                        crate::ui::components::loading_skeleton::render_home_loading_screen(
                                            state,
                                            &metrics,
                                        ),
                                    );
                                }
                                let fg_h = (metrics.hero_height - metrics.s(28.0)).max(metrics.s(290.0));
                                let next_blend_tail = if !state.continue_watching.is_empty()
                                    || !state.next_up_shows.is_empty()
                                {
                                    metrics.cw_card_h + metrics.s(104.0)
                                } else {
                                    metrics.rec_card_h + metrics.s(90.0)
                                };
                                let backdrop_h = fg_h + next_blend_tail;

                                let mut col = scroll_body
                                    .relative()
                                    .when(!hero_is_top, |d| d.pt(px(metrics.nav_height + metrics.s(16.0))))
                                    .pb(px(metrics.s(56.)))
                                    .flex()
                                    .flex_col();

                                // Not built once scrolled well past it: it animates on each slide change.
                                if hero_is_top
                                    && !crate::ui::widgets::virtual_grid::content_is_far(0.0, backdrop_h)
                                {
                                    col = col.child(
                                        div()
                                            .id("home-hero-backdrop-layer")
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .right_0()
                                            .h(px(backdrop_h))
                                            .child(render_hero_backdrop(state, backdrop_h)),
                                    );
                                }

                                let enabled_sections: Vec<_> =
                                    home_prefs.sections.iter().filter(|s| s.enabled).collect();
                                for (sec_idx, sec) in enabled_sections.into_iter().enumerate() {
                                    let item_count = match sec.kind {
                                        HomeSectionKind::HeroSpotlight => state.hero_items.len(),
                                        HomeSectionKind::ContinueWatching => {
                                            state.continue_watching.len() + state.next_up_shows.len()
                                        }
                                        HomeSectionKind::ContinueWatchingOnly => {
                                            state.continue_watching.len()
                                        }
                                        HomeSectionKind::RecentlyAddedMovies => state.recently_added_movies.len(),
                                        HomeSectionKind::RecentlyAddedShows => state.recently_added_shows.len(),
                                        HomeSectionKind::RecentlyAddedAll => state.recently_added.len(),
                                        HomeSectionKind::NextUpEpisodes => state.next_up_shows.len(),
                                    };
                                    // Everything that sizes the section, apart from the window
                                    // size, which lazy_section checks itself.
                                    let key = gpui::SharedString::from(format!(
                                        "home-{:?}-{sec_idx}-{item_count}-{hero_is_top}-{}-{}-{}",
                                        sec.kind,
                                        metrics.scale,
                                        metrics.text_scale,
                                        metrics.hero_height
                                    ));
                                    let build = || {
                                    let sec_el = match sec.kind {
                                        HomeSectionKind::HeroSpotlight => {
                                            if hero_is_top && sec_idx == 0 {
                                                render_hero_foreground_sized(
                                                    state,
                                                    entity.clone(),
                                                    &metrics,
                                                    fg_h,
                                                )
                                                .into_any_element()
                                            } else {
                                                render_hero_banner(state, entity.clone(), &metrics)
                                                    .into_any_element()
                                            }
                                        }
                                        HomeSectionKind::ContinueWatching => {
                                            render_continue_watching(
                                                state,
                                                entity.clone(),
                                                &self.cw_scroll,
                                                &metrics,
                                            )
                                            .into_any_element()
                                        }
                                        HomeSectionKind::ContinueWatchingOnly => {
                                            render_continue_watching_only(
                                                state,
                                                entity.clone(),
                                                &self.cw_only_scroll,
                                                &metrics,
                                            )
                                            .into_any_element()
                                        }
                                        HomeSectionKind::RecentlyAddedMovies => {
                                            render_recently_added_feed(
                                                tr("Recently Added Movies"),
                                                "rec-mov",
                                                &state.recently_added_movies,
                                                state,
                                                entity.clone(),
                                                &self.rec_mov_scroll,
                                                &metrics,
                                                crate::ui::widgets::hover_info::HoverInfo::for_home(state, &metrics).as_ref(),
                                            )
                                            .into_any_element()
                                        }
                                        HomeSectionKind::RecentlyAddedShows => {
                                            render_recently_added_feed(
                                                tr("Recently Added Shows"),
                                                "rec-shw",
                                                &state.recently_added_shows,
                                                state,
                                                entity.clone(),
                                                &self.rec_shw_scroll,
                                                &metrics,
                                                crate::ui::widgets::hover_info::HoverInfo::for_home(state, &metrics).as_ref(),
                                            )
                                            .into_any_element()
                                        }
                                        HomeSectionKind::RecentlyAddedAll => {
                                            render_recently_added_feed(
                                                tr("Recently Added"),
                                                "rec-all",
                                                &state.recently_added,
                                                state,
                                                entity.clone(),
                                                &self.rec_all_scroll,
                                                &metrics,
                                                crate::ui::widgets::hover_info::HoverInfo::for_home(state, &metrics).as_ref(),
                                            )
                                            .into_any_element()
                                        }
                                        HomeSectionKind::NextUpEpisodes => render_next_up(
                                            state,
                                            entity.clone(),
                                            &self.rec_nextup_scroll,
                                            &metrics,
                                        )
                                        .into_any_element(),
                                    };
                                    let top_pad = if hero_is_top && sec_idx == 0 {
                                        0.0
                                    } else if hero_is_top && sec_idx == 1 {
                                        metrics.s(4.0)
                                    } else if sec_idx == 0 {
                                        0.0
                                    } else {
                                        metrics.section_gap
                                    };
                                    div()
                                        .w_full()
                                        .relative()
                                        .when(top_pad > 0.0, |d| d.pt(px(top_pad)))
                                        .child(sec_el)
                                        .into_any_element()
                                    };
                                    col = col.child(crate::ui::widgets::virtual_grid::lazy_section(key, build));
                                }
                                col
                            }
                            ViewCategory::Discover => scroll_body.child(
                                self.discover_page
                                    .as_ref()
                                    .map(|page| page.clone().into_any_element())
                                    .unwrap_or_else(|| div().into_any_element()),
                            ),
                            ViewCategory::Downloads => scroll_body.child(render_downloads_page(
                                state,
                                entity.clone(),
                                &metrics,
                            )),
                            ViewCategory::Movies => scroll_body.child(render_movies_catalog(
                                state,
                                entity.clone(),
                                &metrics,
                            )),
                            ViewCategory::TvShows => scroll_body.child(render_shows_catalog(
                                state,
                                entity.clone(),
                                &metrics,
                            )),
                            ViewCategory::YouTube => scroll_body.child(render_youtube_catalog(
                                state,
                                entity.clone(),
                                &self.youtube_search_input,
                                &metrics,
                            )),
                            ViewCategory::Music => {
                                let pal = details_ambient
                                    .unwrap_or_else(AmbientPagePalette::neutral);
                                scroll_body.child(render_music_catalog(
                                    state,
                                    entity.clone(),
                                    &self.music_search_input,
                                    &metrics,
                                    &pal,
                                ))
                            }
                            ViewCategory::Playlists => {
                                scroll_body.child(render_playlists_view(
                                    state,
                                    entity.clone(),
                                    &metrics,
                                ))
                            }
                            ViewCategory::LiveTv => scroll_body.child(render_live_tv_catalog(
                                state,
                                entity.clone(),
                                &metrics,
                            )),
                            ViewCategory::Other => scroll_body.child(
                                render_custom_collection_catalog(state, entity.clone(), &metrics),
                            ),
                        }
                    })
                                    .id(SharedString::from(page_transition_key.clone()))
                                    .with_animation(
                                        SharedString::from(format!("{page_transition_key}-fade")),
                                        Animation::new(Duration::from_millis(240))
                                            .with_easing(gpui::ease_out_quint()),
                                        |el, delta| el.opacity(delta),
                                    ),
                    ),
            ))
            // Sticky Overlay Top Navigation Bar (hidden behind initial setup wizard)
            .when(state.active_session.is_some() && !player_covers, |root| {
                root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .child(render_top_nav(
                            state,
                            entity.clone(),
                            &self.nav_scroll,
                            &metrics,
                            nav_alpha,
                            details_ambient.as_ref(),
                        )),
                )
            })
            .when(show_loading_indicator && !player_covers, |root| {
                root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(colors::accent())
                        .with_animation(
                            "catalog-loading-progress",
                            Animation::new(Duration::from_millis(900))
                                .repeat()
                                .with_easing(gpui::pulsating_between(0.25, 0.9)),
                            |el, delta| el.opacity(delta),
                        ),
                )
            })
            // Floating Context Menu
            .when_some(ctx_menu, |root, menu| {
                root.child(render_context_menu(
                    &menu,
                    state,
                    entity.clone(),
                    details_ambient.as_ref(),
                    window,
                ))
            })
                    )
            // Docked Bottom Music Player Bar
            .when_some(active_music_snap, |root, snap_bar| {
                let st_seek = cx.entity();
                let st_seek_h = cx.entity();
                let st_vol = cx.entity();
                let st_vol_h = cx.entity();
                root.child(render_music_player_bar(
                    state,
                    &snap_bar,
                    entity.clone(),
                    &metrics,
                    self.music_seek_bounds.clone(),
                    self.music_vol_bounds.clone(),
                    self.music_dragging_seek,
                    self.music_dragging_vol,
                    self.music_seek_hovered,
                    self.music_vol_hovered,
                    move |x, _, cx| {
                        st_seek.update(cx, |this, cx| {
                            this.music_dragging_seek = true;
                            this.apply_music_seek_x(x, cx);
                        });
                    },
                    move |hovered, _, cx| {
                        st_seek_h.update(cx, |this, cx| {
                            this.music_seek_hovered = hovered;
                            cx.notify();
                        });
                    },
                    move |x, _, cx| {
                        st_vol.update(cx, |this, cx| {
                            this.music_dragging_vol = true;
                            this.apply_music_vol_x(x, cx);
                        });
                    },
                    move |hovered, _, cx| {
                        st_vol_h.update(cx, |this, cx| {
                            this.music_vol_hovered = hovered;
                            cx.notify();
                        });
                    },
                ))
            })
            // Expanded Album Art Overlay (accessible across all pages)
            .when(has_music_bar && music_art_expanded, |root| {
                root.child(render_music_expanded_art_overlay(
                    state,
                    entity.clone(),
                    &metrics,
                ))
            })
            // Music Up-Next Queue Popover
            .when(has_music_bar && music_queue_open, |root| {
                root.child(render_music_queue_overlay(
                    state,
                    entity.clone(),
                    &metrics,
                ))
            })
            // Inbuilt MPV Player Viewport (covers main browsing UI inside the same app window)
            .when_some(inbuilt_player, |root, player_view| {
                root.child(player_view)
            })
            // Active Modal Stack
            .when_some(self.mounted_modal.as_ref(), |root, mounted| {
                root.child(match mounted {
                    MountedModal::StartupWizard(m) => m.clone().into_any_element(),
                    MountedModal::ProfileSwitcher(m) => m.clone().into_any_element(),
                    MountedModal::Settings(m) => m.clone().into_any_element(),
                    MountedModal::QuickSearch(m) => m.clone().into_any_element(),
                    MountedModal::ServerDashboard(m) => m.clone().into_any_element(),
                    MountedModal::EditImages(m) => m.clone().into_any_element(),
                    MountedModal::EditMetadata(m) => m.clone().into_any_element(),
                    MountedModal::MediaInfo(m) => m.clone().into_any_element(),
                })
            })
            .when_some(discover_details, |root, (page, media)| {
                root.child(render_details_dialog(page, media, &metrics, cx))
            })
            // TextInput Right-Click Menu (floats above modals and main canvas)
            .when_some(txt_menu, |root, req| {
                root.child(render_text_input_context_menu(&req, entity.clone(), cx, window))
            })
            // Bottom-right Toast Banner
            .when_some(toast, |root, t| {
                let action_t = transitions::is_hover_animated("toast-action");
                let st_action = entity.clone();
                root.child(
                    div()
                        .id("app-toast")
                        .occlude()
                        .absolute()
                        .bottom(px(if has_music_bar { bar_h + 18.0 } else { 24.0 }))
                        .right(px(24.))
                        .px(px(16.))
                        .py(px(11.))
                        .rounded(radii::control())
                        .bg(colors::surface())
                        .border_1()
                        .border_color(if t.is_error {
                            colors::red_border()
                        } else {
                            colors::border_medium()
                        })
                        .shadow_xl()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .font_family(theme::FONT_MONO)
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .text_color(if t.is_error {
                            colors::red_light()
                        } else {
                            colors::text_primary()
                        })
                        .child(icon(
                            if t.is_error {
                                IconName::AlertCircle
                            } else {
                                IconName::CheckCircle2
                            },
                            15.,
                            if t.is_error {
                                colors::red_light()
                            } else {
                                colors::emerald_light()
                            },
                        ))
                        .child(t.message)
                        .when_some(t.action, |el, action| {
                            el.child(
                                div()
                                    .id("toast-action")
                                    .cursor(CursorStyle::PointingHand)
                                    .ml(px(4.))
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded(radii::pill())
                                    .border_1()
                                    .border_color(lerp_hsla(
                                        colors::border_medium(),
                                        colors::accent(),
                                        action_t,
                                    ))
                                    .bg(lerp_hsla(
                                        gpui::rgba(0x00000000).into(),
                                        colors::pill_hover(),
                                        action_t,
                                    ))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .on_hover(|hovered, window, cx| {
                                        transitions::set_target(
                                            "toast-action",
                                            if *hovered { 1.0 } else { 0.0 },
                                            150,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        st_action.update(cx, |s, cx| match action {
                                            ToastAction::UndoRemoval(id) => s.undo_row_removal(id, cx),
                                        });
                                    })
                                    .child(action.label()),
                            )
                        })
                        .with_animation(
                            "toast-slide-in",
                            Animation::new(Duration::from_millis(160)).with_easing(gpui::ease_out_quint()),
                            |el, delta| el.opacity(delta),
                        ),
                )
            }),
            )
            .children(frame_bar)
            .children(frame_edges)
            .when(startup_splash_visible, |root| {
                let logo_width = (metrics.vw * 0.78).min(metrics.s(680.0));
                let logo_height = logo_width * 378.0 / 1302.0;
                let logo = app_wide_logo(logo_width, logo_height).with_animation(
                    "startup-wide-logo-pulse",
                    Animation::new(Duration::from_millis(1500))
                        .repeat()
                        .with_easing(gpui::pulsating_between(0.94, 1.0)),
                    move |logo, delta| {
                        logo.w(px(logo_width * delta))
                            .h(px(logo_height * delta))
                            .opacity(delta)
                    },
                );
                let backdrop = startup_background()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .with_animation(
                        "startup-background-fade-in",
                        Animation::new(Duration::from_millis(10000))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(delta),
                    );
                let splash = div()
                    .id("startup-splash-screen")
                    .absolute()
                    .inset_0()
                    .bg(colors::black())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(backdrop)
                    .child(logo);

                if startup_splash_fading {
                    root.child(splash.with_animation(
                        "startup-splash-fade-out",
                        Animation::new(Duration::from_millis(STARTUP_SPLASH_FADE_MS))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(1.0 - delta),
                    ))
                } else {
                    root.child(splash)
                }
            })
    }
}

/// Saves the position of whatever is playing and stops it, before the main window goes away.
pub fn finish_playback_before_close(state: &Entity<CrustyFinState>, cx: &mut gpui::App) {
    let player_view = state.read(cx).active_inbuilt_player.clone();
    let stopped_inbuilt = player_view.and_then(|pv| pv.update(cx, |v, cx| v.close_from_state(cx)));
    state.update(cx, |s, _| {
        s.flush_active_playback_on_app_close(stopped_inbuilt)
    });
}

/// What the app-drawn close button does: the same as the desktop's close button.
pub fn close_main_window(state: &Entity<CrustyFinState>, window: &mut Window, cx: &mut gpui::App) {
    finish_playback_before_close(state, cx);
    crate::audio::close_window_and_finish_menu_music(window, cx);
}

fn resolve_backdrop_ambient(
    cache: &Entity<RetainAllImageCache>,
    primary_uri: &str,
    fallback_uri: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AmbientPagePalette {
    for uri in [primary_uri, fallback_uri] {
        if uri.is_empty() {
            continue;
        }
        if let Some(hit) = theme::get_cached_ambient_palette(uri) {
            return hit;
        }
        let res = Resource::Uri(SharedUri::from(uri.to_string()));
        let loaded = cache.update(cx, |c, cx| c.load(&res, window, cx));
        match loaded {
            Some(Ok(img)) => {
                return theme::extract_and_cache_ambient_palette(uri, &img);
            }
            Some(Err(_)) => continue,
            None => return AmbientPagePalette::neutral(),
        }
    }
    AmbientPagePalette::neutral()
}

fn startup_hero_backdrop_ready(
    primary_uri: &str,
    fallback_uri: &str,
    cache: &Entity<RetainAllImageCache>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    let primary = Resource::Uri(SharedUri::from(primary_uri.to_string()));
    match cache.update(cx, |cache, cx| cache.load(&primary, window, cx)) {
        Some(Ok(_)) => true,
        Some(Err(_)) => {
            if fallback_uri.is_empty() || fallback_uri == primary_uri {
                return true;
            }
            let fallback = Resource::Uri(SharedUri::from(fallback_uri.to_string()));
            cache
                .update(cx, |cache, cx| cache.load(&fallback, window, cx))
                .is_some()
        }
        None => false,
    }
}

fn render_playlists_view(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let cols = metrics.poster_cols;
    let gap = metrics.s(18.0);
    let usable_w = (metrics.vw - metrics.page_pad_x * 2.0).max(720.0);
    let col_h = ((usable_w - (cols as f32 - 1.0) * gap) / cols as f32)
        .max(120.0)
        .round();
    let pad_x = metrics.page_pad_x;
    let top_pad = metrics.nav_height + metrics.s(16.0);
    let title_px = metrics.section_title_px + metrics.t(4.0);
    let card_title_px = metrics.card_title_px;
    let card_sub_px = metrics.card_sub_px;
    let st_ref = entity.clone();

    div()
        .w_full()
        .pt(px(top_pad))
        .pb(px(metrics.s(48.)))
        .px(px(pad_x))
        .flex()
        .flex_col()
        .gap(px(metrics.s(20.)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(metrics.s(10.)))
                        .child(
                            div()
                                .text_size(px(title_px))
                                .font_weight(gpui::FontWeight::BLACK)
                                .text_color(colors::text_primary())
                                .child(state.active_view_title(tr("Playlists"))),
                        )
                        .child(
                            div()
                                .text_size(px(metrics.t(13.)))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(colors::text_muted())
                                .child(trf("{} items", &[&state.playlists_catalog.len()])),
                        ),
                )
                .child({
                    let ref_t = transitions::is_hover_animated("playlists-refresh-btn");
                    div()
                        .id("playlists-refresh-btn")
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .size(px(metrics.s(36.)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_hover(|hovered, window, cx| {
                            transitions::set_target(
                                "playlists-refresh-btn",
                                if *hovered { 1.0 } else { 0.0 },
                                175,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st_ref.update(cx, |s, cx| s.load_playlists_catalog(cx));
                        })
                        .child(hover_pill_layer(
                            ref_t,
                            1.5 * metrics.scale,
                            radii::pill(),
                            lerp_hsla(colors::surface(), colors::pill_hover(), ref_t),
                            lerp_hsla(colors::border_subtle(), colors::border_strong(), ref_t),
                            colors::hover_glow(),
                            0.24,
                        ))
                        .child(icon(
                            IconName::RefreshCw,
                            metrics.s(14.),
                            lerp_hsla(colors::text_secondary(), colors::text_primary(), ref_t),
                        ))
                }),
        )
        .map(|col| {
            if state.playlists_loading {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.0 * metrics.scale))
                        .child(div().flex().items_center().child(
                            crate::ui::components::loading_skeleton::status_loading_pill(
                                "pl-sync-pill",
                                tr("Loading Playlists...").to_string(),
                                metrics.scale,
                            ),
                        ))
                        .child(
                            crate::ui::components::loading_skeleton::render_poster_grid_skeleton(
                                "pl-skel", metrics, 2,
                            ),
                        ),
                )
            } else if state.playlists_catalog.is_empty() {
                col.child(
                    div()
                        .py(px(72.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(icon(IconName::Layers, 32., colors::text_subtle()))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(15.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .child(tr("No playlists found on server")),
                        ),
                )
            } else {
                col.child(div().grid().grid_cols(cols).gap(px(gap)).children(
                    state.playlists_catalog.iter().map(|pl| {
                        render_poster_card_scaled_with_download(
                            pl,
                            "pl-view",
                            None,
                            col_h,
                            card_title_px,
                            card_sub_px,
                            metrics.scale,
                            state,
                            entity.clone(),
                        )
                    }),
                ))
            }
        })
}
