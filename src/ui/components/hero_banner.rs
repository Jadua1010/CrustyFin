use std::cell::Cell;
use crate::i18n::{tr, trf};
use std::time::Instant;

use gpui::{
    AnyElement, CursorStyle, Entity, IntoElement, ObjectFit, SharedString, SharedUri, canvas, div,
    img, linear_color_stop, linear_gradient, prelude::*, px, relative,
};

use crate::backend::metadata::truncate_text_at_word;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    DisplayMetrics, colors, format_runtime_hm, hover_pill_layer, lerp_f32, lerp_hsla, radii,
};
use crate::ui::transitions;

/// How long each hero slide shows before the carousel advances.
pub const HERO_ROTATE_MS: u64 = 6500;
/// How often the progress pill is redrawn while it fills: about one pixel of its width.
pub const HERO_PILL_STEP_MS: u64 = 150;

/// Slide-change animations: the backdrop crossfade, the title and text fading in, and the
/// progress pill moving to the new slide's dot.
const BACKDROP_FADE_MS: u64 = 580;
const META_FADE_MS: u64 = 420;
const PILL_MOVE_MS: u64 = 260;

/// Hover bits of the hero's controls, kept in `CrustyFinState::hero_hover_mask`.
pub const HOVER_PREV: u8 = 1;
pub const HOVER_NEXT: u8 = 2;
pub const HOVER_ACTIONS: u8 = 4;
pub const HOVER_DOTS: u8 = 8;
const HOVER_ALL: u8 = HOVER_PREV | HOVER_NEXT | HOVER_ACTIONS | HOVER_DOTS;

thread_local! {
    /// The controls built by the frame being built or, between frames, by the last one.
    static BUILT: Cell<u8> = const { Cell::new(0) };
    /// Controls an earlier frame did not build since the hero tick last asked.
    static UNBUILT: Cell<u8> = const { Cell::new(0) };
    /// Whether the last frame laid the progress pill out on screen.
    static PILL_ON_SCREEN: Cell<bool> = const { Cell::new(false) };
}

/// Call once at the start of each main-window frame, before Home is built.
pub fn begin_frame() {
    UNBUILT.set(UNBUILT.get() | (HOVER_ALL & !BUILT.get()));
    BUILT.set(0);
    PILL_ON_SCREEN.set(false);
}

/// The controls some frame did not build since the last call. GPUI tells a control its hover
/// ended only while it is built, so a hover these held is over. A frame can drop a control and
/// the next rebuild it between two calls, so this remembers every frame, not just the last.
pub fn take_unbuilt_controls() -> u8 {
    let unbuilt = UNBUILT.get() | (HOVER_ALL & !BUILT.get());
    UNBUILT.set(0);
    unbuilt
}

/// A hover arriving for `controls` means they are built again.
pub fn note_hovered(controls: u8) {
    UNBUILT.set(UNBUILT.get() & !controls);
}

/// Whether the last frame showed the progress pill, which then needs redrawing as it fills.
pub fn pill_on_screen() -> bool {
    PILL_ON_SCREEN.get()
}

/// How far (0 to 1, eased) a slide-change animation lasting `duration_ms` has run; 1 once done
/// and before any change. They run from the time of the change rather than through GPUI's
/// `with_animation`, which restarts whenever a frame did not build its element: a hero rebuilt
/// after the player or after scrolling back up Home replayed its last change. Their elements
/// also stay the same when they finish, so a click or hover inside them is not lost.
fn change_progress(state: &CrustyFinState, duration_ms: u64) -> f32 {
    let changed_at = state
        .hero_changed_at
        .filter(|_| state.hero_transition_epoch > 0);
    progress_at(changed_at, Instant::now(), duration_ms)
}

fn progress_at(changed_at: Option<Instant>, now: Instant, duration_ms: u64) -> f32 {
    let Some(at) = changed_at else {
        return 1.0;
    };
    let t = now.saturating_duration_since(at).as_secs_f32() * 1000.0 / duration_ms as f32;
    if t >= 1.0 {
        1.0
    } else {
        gpui::ease_out_quint()(t)
    }
}

/// Asks for the next frame while `running` and the element it fills is visible, from prepaint.
/// The hero is built while within half a window of the screen; off screen its animations just
/// keep time, so it shows the right point if scrolled back mid-change.
fn change_animation_driver(running: bool) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            if running && !window.content_mask().bounds.intersect(&bounds).is_empty() {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Full-bleed hero backdrop canvas with smooth edge scrims melting down into the page canvas
/// behind Continue Watching. Shared by both Home top-blended mode and standalone `render_hero_banner`.
pub fn render_hero_backdrop(state: &CrustyFinState, canvas_height: f32) -> AnyElement {
    let items = &state.hero_items;
    if items.is_empty() {
        return div().into_any_element();
    }
    let total_slides = items.len();
    let idx = state.hero_index % total_slides;
    let item = &items[idx];
    let epoch = state.hero_transition_epoch;
    let fade = change_progress(state, BACKDROP_FADE_MS);
    let prev_item = state
        .prev_hero_index
        .filter(|_| epoch > 0)
        .and_then(|p| items.get(p % total_slides));

    div()
        .id("hero-backdrop-canvas")
        .relative()
        .w_full()
        .h(px(canvas_height))
        .overflow_hidden()
        // Outgoing backdrop image (stays beneath incoming image during crossfade to prevent dark flash)
        .when_some(prev_item, |d, prev| {
            let prev_bg = if !prev.backdrop_url.is_empty() {
                prev.backdrop_url.clone()
            } else {
                prev.poster_url.clone()
            };
            if prev_bg.is_empty() {
                return d;
            }
            let prev_fallback = prev.poster_url.clone();
            d.child(
                div()
                    .id(SharedString::from(format!("hero-bg-out-wrap-{}", epoch)))
                    .absolute()
                    .inset_0()
                    .child(
                        img(SharedUri::from(prev_bg))
                            .id(SharedString::from(format!("hero-bg-out-{}", prev.id)))
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .with_fallback(move || {
                                if prev_fallback.is_empty() {
                                    div().size_full().bg(colors::canvas()).into_any_element()
                                } else {
                                    img(SharedUri::from(prev_fallback.clone()))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                }
                            }),
                    ),
            )
        })
        // Incoming full-bleed backdrop image (smooth crossfade)
        .child({
            let bg_uri = if !item.backdrop_url.is_empty() {
                item.backdrop_url.clone()
            } else {
                item.poster_url.clone()
            };
            let bg_fallback = item.poster_url.clone();
            div()
                .id(SharedString::from(format!("hero-bg-in-wrap-{}", epoch)))
                .absolute()
                .inset_0()
                .child(if bg_uri.is_empty() {
                    div().size_full().bg(colors::canvas()).into_any_element()
                } else {
                    img(SharedUri::from(bg_uri))
                        .id(SharedString::from(format!("hero-bg-{}", item.id)))
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(move || {
                            if bg_fallback.is_empty() {
                                div().size_full().bg(colors::canvas()).into_any_element()
                            } else {
                                img(SharedUri::from(bg_fallback.clone()))
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element()
                            }
                        })
                        .into_any_element()
                })
                .opacity(fade)
        })
        .child(change_animation_driver(fade < 1.0))
        // Warm cache for next slide backdrop to prevent black flash when rotating
        .when(total_slides > 1, |d| {
            let next_item = &items[(state.hero_index + 1) % total_slides];
            let next_bg = if !next_item.backdrop_url.is_empty() {
                next_item.backdrop_url.clone()
            } else {
                next_item.poster_url.clone()
            };
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(1.))
                    .opacity(0.01)
                    .overflow_hidden()
                    .child(img(SharedUri::from(next_bg)).size_full()),
            )
        })
        // Soft top gradient so transparent top bar pills sit cleanly without harsh cutout
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(150.))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(gpui::rgba(0x0D0D0F7A), 0.0),
                    linear_color_stop(gpui::rgba(0x0D0D0F00), 1.0),
                )),
        )
        // Left-side radial/linear readability scrim behind featured title, synopsis & buttons
        .child(div().absolute().inset_0().bg(linear_gradient(
            90.0,
            linear_color_stop(gpui::rgba(0x0D0D0FA6), 0.0),
            linear_color_stop(gpui::rgba(0x0D0D0F00), 0.56),
        )))
        // Smooth atmospheric mid-fade down across Continue Watching into page canvas
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px((canvas_height * 0.62)
                    .clamp(canvas_height.min(220.0), 680.0)
                    .min(canvas_height)))
                .bg(linear_gradient(
                    0.0,
                    linear_color_stop(crate::ui::theme::with_alpha(colors::canvas(), 0.84), 0.0),
                    linear_color_stop(crate::ui::theme::with_alpha(colors::canvas(), 0.0), 1.0),
                )),
        )
        // Seamless feather to solid page canvas at the bottom edge behind Continue Watching cards
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px((canvas_height * 0.36)
                    .clamp(canvas_height.min(140.0), 400.0)
                    .min(canvas_height)))
                .bg(linear_gradient(
                    0.0,
                    linear_color_stop(colors::canvas(), 0.06),
                    linear_color_stop(crate::ui::theme::with_alpha(colors::canvas(), 0.0), 1.0),
                )),
        )
        .into_any_element()
}

pub fn render_hero_foreground_sized(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
    hero_h: f32,
) -> AnyElement {
    let items = &state.hero_items;
    if items.is_empty() {
        if state.is_loading_content || state.is_initializing {
            return crate::ui::components::loading_skeleton::render_hero_loading_skeleton(
                state, metrics, hero_h,
            );
        }
        if state.active_session.is_none() {
            return div().into_any_element();
        }
        return div()
            .w_full()
            .h(px(260.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .rounded(radii::pill())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .text_size(px(crate::ui::theme::ft(12.5)))
                    .text_color(colors::text_muted())
                    .child(tr("No spotlight titles available")),
            )
            .into_any_element();
    }

    let total_slides = items.len();
    let idx = state.hero_index % total_slides;
    let item = &items[idx];
    let item_clone_play = item.clone();
    let item_clone_details = item.clone();
    let item_clone_watch = item.clone();
    let item_clone_fav = item.clone();

    let is_episode = item
        .media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Episode"))
        .unwrap_or(false);
    let is_series = item
        .media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Series"))
        .unwrap_or(false);

    let episode_trail = if is_episode {
        Some(crate::ui::widgets::breadcrumbs::episode_trail(
            item, &entity,
        ))
        .filter(|crumbs| !crumbs.is_empty())
    } else {
        None
    };

    let pos_secs = item.playback_position_seconds.unwrap_or(0);
    let tot_secs = item
        .total_duration_seconds
        .unwrap_or_else(|| item.duration_minutes.saturating_mul(60));
    let is_resuming = pos_secs > 15;
    let time_label = if is_resuming && tot_secs > pos_secs {
        let rem_mins = ((tot_secs - pos_secs) / 60).max(1);
        trf("{} left", &[&format_runtime_hm(rem_mins)])
    } else {
        format_runtime_hm(item.duration_minutes)
    };

    let genre_label = item
        .genres
        .first()
        .cloned()
        .unwrap_or_else(|| if is_series || is_episode { tr("Series") } else { tr("Movie") }.to_string());

    let compact_t = ((hero_h - 320.0) / (460.0 - 320.0)).clamp(0.0, 1.0);
    let overview_snippet = if hero_h < 335.0 {
        None
    } else {
        let trimmed = item.overview.trim();
        if trimmed.is_empty() {
            None
        } else {
            let max_chars = if hero_h < 420.0 { 110 } else { 175 };
            Some(truncate_text_at_word(trimmed, max_chars))
        }
    };

    let is_played = item.is_played.unwrap_or(false);
    let is_fav = item.is_favorite.unwrap_or(false);
    let st_hover_prev = entity.clone();
    let st_hover_next = entity.clone();
    let st_hover_actions = entity.clone();
    let st_hover_dots = entity.clone();
    let st_prev = entity.clone();
    let st_next = entity.clone();
    let st_play = entity.clone();
    let st_details = entity.clone();
    let st_watch = entity.clone();
    let st_fav = entity.clone();

    let arrow_sz = metrics.s(38.0);
    let arrow_idle_opacity = 0.45;
    let arrow_top = ((hero_h - arrow_sz) * 0.5)
        .max(metrics.nav_height + metrics.s(12.0))
        .round();
    let epoch = state.hero_transition_epoch;
    // The pill fills from the elapsed time; the state's hero tick redraws it every
    // HERO_PILL_STEP_MS (about a pixel), so an idle Home is not redrawn on every frame.
    let pill_frac =
        (state.hero_elapsed_ms.min(HERO_ROTATE_MS) as f32 / HERO_ROTATE_MS as f32).clamp(0.0, 1.0);
    let meta_t = change_progress(state, META_FADE_MS);
    let pill_t = change_progress(state, PILL_MOVE_MS);
    // The arrows and dots exist only with more than one slide.
    let multi = total_slides > 1;
    BUILT.set(
        BUILT.get()
            | HOVER_ACTIONS
            | if multi {
                HOVER_PREV | HOVER_NEXT | HOVER_DOTS
            } else {
                0
            },
    );

    let play_t = transitions::is_hover_animated("hero-play-btn");
    let details_t = transitions::is_hover_animated("hero-details-btn");
    let watch_t = transitions::is_hover_animated("hero-watched-btn");
    let fav_t = transitions::is_hover_animated("hero-fav-btn");
    // Read only while the arrows exist, so their hover transitions are dropped with them.
    let (prev_t, next_t) = if multi {
        (
            transitions::is_hover_animated("hero-prev-btn"),
            transitions::is_hover_animated("hero-next-btn"),
        )
    } else {
        (0.0, 0.0)
    };

    let btn_h = metrics.btn_h;
    let pad_x = metrics.page_pad_x;

    div()
        .id("hero-spotlight")
        .relative()
        .w_full()
        .h(px(hero_h))
        .flex_shrink_0()
        .child(change_animation_driver(meta_t < 1.0 || pill_t < 1.0))
        // Bottom Bar: Featured info on bottom-left + Filling progress pill on bottom-right
        .child(
            div()
                .absolute()
                .bottom(px(lerp_f32(metrics.s(12.), metrics.s(20.), compact_t)))
                .left(px(pad_x))
                .right(px(pad_x))
                .flex()
                .flex_wrap()
                .items_end()
                .justify_between()
                .gap(px(metrics.s(28.)))
                // Left Featured Content Stack
                .child(
                    div()
                        .max_w(px(metrics.s(580.)))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(lerp_f32(metrics.s(6.), metrics.s(10.), compact_t)))
                        // Title / Logo + Metadata + Overview (animated cleanly on slide transition)
                        .child(
                            div()
                                .id(SharedString::from(format!("hero-meta-{}", epoch)))
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap(px(lerp_f32(metrics.s(5.), metrics.s(8.), compact_t)))
                                // Show › Season › Episode, each level above the episode a link.
                                .when_some(episode_trail, |col, crumbs| {
                                    col.child(crate::ui::widgets::breadcrumbs::breadcrumbs(
                                        "hero-trail",
                                        crumbs,
                                        metrics.t(11.5),
                                        crate::ui::widgets::breadcrumbs::TrailSurface::Media,
                                    ))
                                })
                                // Left-aligned ClearLogo or bold uppercase Title
                                .child({
                                    let title_upper = item.title.to_uppercase();
                                    let title_sz =
                                        lerp_f32(metrics.t(28.0), metrics.t(42.0), compact_t);
                                    let title_lh = title_sz + metrics.lh(2.0);
                                    let logo_max_w =
                                        lerp_f32(metrics.s(420.0), metrics.s(560.0), compact_t);
                                    let logo_box_h =
                                        lerp_f32(metrics.s(72.0), metrics.s(116.0), compact_t);
                                    let logo_img_h = (logo_box_h - 2.0).max(40.0);
                                    let title_max_w = metrics.s(580.0);
                                    let title_elem = {
                                        let t = title_upper.clone();
                                        move || {
                                            div()
                                                .max_w(px(title_max_w))
                                                .text_size(px(title_sz))
                                                .line_height(px(title_lh))
                                                .font_weight(gpui::FontWeight::BLACK)
                                                .text_color(colors::white())
                                                .child(t.clone())
                                                .into_any_element()
                                        }
                                    };
                                    if let Some(logo) =
                                        item.logo_url.clone().filter(|u| !u.is_empty())
                                    {
                                        let loading_title = title_elem.clone();
                                        let fallback_title = title_elem;
                                        div()
                                            .max_w(px(logo_max_w))
                                            .h(px(logo_box_h))
                                            .flex()
                                            .items_end()
                                            .justify_start()
                                            .overflow_hidden()
                                            .child(
                                                img(SharedUri::from(logo))
                                                    .id(SharedString::from(format!(
                                                        "hero-logo-{}",
                                                        item.id
                                                    )))
                                                    .h(px(logo_img_h))
                                                    .max_w(px(logo_max_w))
                                                    .object_fit(ObjectFit::Contain)
                                                    .with_loading(loading_title)
                                                    .with_fallback(fallback_title),
                                            )
                                            .into_any_element()
                                    } else {
                                        title_elem()
                                    }
                                })
                                // Single clean inline metadata line (matches Apple TV / reference layout)
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(metrics.s(8.)))
                                        .text_size(px(metrics.t(13.)))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(gpui::rgba(0xFFFFFFBD))
                                        .when_some(item.community_rating, |row, score| {
                                            row.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(metrics.s(4.)))
                                                    .text_color(colors::white())
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(icon(
                                                        IconName::StarFilled,
                                                        metrics.s(12.5),
                                                        colors::amber_light(),
                                                    ))
                                                    .child(format!("{:.1}", score)),
                                            )
                                        })
                                        .when(item.year > 0, |row| {
                                            row.when(item.community_rating.is_some(), |r| {
                                                r.child("•")
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(metrics.s(4.)))
                                                    .child(icon(
                                                        IconName::Calendar,
                                                        metrics.s(11.5),
                                                        gpui::rgba(0xFFFFFF85).into(),
                                                    ))
                                                    .child(item.year.to_string()),
                                            )
                                        })
                                        .child("•")
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(4.)))
                                                .child(icon(
                                                    if is_series || is_episode {
                                                        IconName::Tv
                                                    } else {
                                                        IconName::Film
                                                    },
                                                    metrics.s(11.5),
                                                    gpui::rgba(0xFFFFFF85).into(),
                                                ))
                                                .child(genre_label),
                                        )
                                        .when(!time_label.is_empty(), |row| {
                                            row.child("•").child(time_label)
                                        })
                                        .when(!item.resolution.is_empty(), |row| {
                                            row.child("•").child(
                                                div()
                                                    .font_family(crate::ui::theme::FONT_MONO)
                                                    .text_size(px(metrics.t(11.5)))
                                                    .text_color(gpui::rgba(0xFFFFFFBD))
                                                    .child(item.resolution.clone()),
                                            )
                                        }),
                                )
                                // Overview / Synopsis paragraph
                                .when_some(overview_snippet, |col, ov| {
                                    col.child(
                                        div()
                                            .max_w(px(metrics.s(530.)))
                                            .text_size(px(metrics.t(13.)))
                                            .line_height(px(metrics.lh(19.)))
                                            .text_color(gpui::rgba(0xFFFFFFBD))
                                            .child(ov),
                                    )
                                })
                                .opacity(0.08 + meta_t * 0.92),
                        )
                        // Fixed-Height Action Buttons Row (hover ONLY changes bg/border/tint — ZERO layout shift!)
                        .child(
                            div()
                                .id("hero-actions-row")
                                .pt(px(metrics.s(4.)))
                                .h(px(btn_h + metrics.s(4.)))
                                .flex()
                                .items_center()
                                .gap(px(metrics.s(9.)))
                                .on_hover(move |hovered, _, cx| {
                                    st_hover_actions.update(cx, |s, cx| {
                                        s.set_hero_control_hovered(HOVER_ACTIONS, *hovered, cx);
                                    });
                                })
                                // Play / Resume white pill
                                .child({
                                    div()
                                        .id("hero-play-btn")
                                        .relative()
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(btn_h))
                                        .px(px(metrics.s(22.)))
                                        .on_hover(|hovered, window, cx| {
                                            transitions::set_target(
                                                "hero-play-btn",
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(8.)))
                                        .text_size(px(metrics.t(13.5)))
                                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                        .text_color(colors::on_accent())
                                        .on_click(move |_, _, cx| {
                                            st_play.update(cx, |s, cx| {
                                                s.play_item(
                                                    item_clone_play.clone(),
                                                    None,
                                                    None,
                                                    None,
                                                    true,
                                                    cx,
                                                );
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            play_t,
                                            2.5 * metrics.scale,
                                            radii::pill(),
                                            lerp_hsla(
                                                colors::accent(),
                                                colors::accent_hover(),
                                                play_t,
                                            ),
                                            colors::accent(),
                                            colors::hover_glow(),
                                            0.40,
                                        ))
                                        .child(icon(
                                            IconName::PlayFilled,
                                            metrics.s(13.5),
                                            colors::on_accent(),
                                        ))
                                        .child(if is_resuming { tr("Resume") } else { tr("Play") })
                                })
                                // Mark Watched circle glass button (fixed btn_h x btn_h)
                                .child({
                                    div()
                                        .id("hero-watched-btn")
                                        .relative()
                                        .cursor(CursorStyle::PointingHand)
                                        .size(px(btn_h))
                                        .on_hover(|hovered, window, cx| {
                                            transitions::set_target(
                                                "hero-watched-btn",
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(move |_, _, cx| {
                                            st_watch.update(cx, |s, cx| {
                                                s.toggle_watched(item_clone_watch.clone(), cx);
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            watch_t,
                                            2.0 * metrics.scale,
                                            radii::pill(),
                                            if is_played {
                                                lerp_hsla(
                                                    colors::emerald_tint(),
                                                    gpui::rgba(0x10B9813A).into(),
                                                    watch_t,
                                                )
                                            } else {
                                                lerp_hsla(
                                                    gpui::rgba(0x16161BB8).into(),
                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                    watch_t,
                                                )
                                            },
                                            if is_played {
                                                colors::emerald_border()
                                            } else {
                                                lerp_hsla(
                                                    colors::border_medium(),
                                                    colors::white(),
                                                    watch_t,
                                                )
                                            },
                                            if is_played {
                                                colors::emerald_light()
                                            } else {
                                                colors::white()
                                            },
                                            if is_played { 0.36 } else { 0.28 },
                                        ))
                                        .child(icon(
                                            if is_played {
                                                IconName::CheckCircle2
                                            } else {
                                                IconName::Check
                                            },
                                            metrics.s(16.),
                                            if is_played {
                                                colors::emerald_light()
                                            } else {
                                                colors::white()
                                            },
                                        ))
                                })
                                // Favorite circle glass button (fixed btn_h x btn_h)
                                .child({
                                    div()
                                        .id("hero-fav-btn")
                                        .relative()
                                        .cursor(CursorStyle::PointingHand)
                                        .size(px(btn_h))
                                        .on_hover(|hovered, window, cx| {
                                            transitions::set_target(
                                                "hero-fav-btn",
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(move |_, _, cx| {
                                            st_fav.update(cx, |s, cx| {
                                                s.toggle_favorite(item_clone_fav.clone(), cx);
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            fav_t,
                                            2.0 * metrics.scale,
                                            radii::pill(),
                                            if is_fav {
                                                lerp_hsla(
                                                    colors::rose_tint(),
                                                    gpui::rgba(0xF43F5E3A).into(),
                                                    fav_t,
                                                )
                                            } else {
                                                lerp_hsla(
                                                    gpui::rgba(0x16161BB8).into(),
                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                    fav_t,
                                                )
                                            },
                                            if is_fav {
                                                colors::rose_border()
                                            } else {
                                                lerp_hsla(
                                                    colors::border_medium(),
                                                    colors::white(),
                                                    fav_t,
                                                )
                                            },
                                            if is_fav {
                                                colors::rose()
                                            } else {
                                                colors::white()
                                            },
                                            if is_fav { 0.36 } else { 0.28 },
                                        ))
                                        .child(icon(
                                            if is_fav {
                                                IconName::HeartFilled
                                            } else {
                                                IconName::Heart
                                            },
                                            metrics.s(16.),
                                            if is_fav {
                                                colors::rose()
                                            } else {
                                                colors::white()
                                            },
                                        ))
                                })
                                // Details pill button (fixed height + fixed horizontal padding)
                                .child({
                                    div()
                                        .id("hero-details-btn")
                                        .relative()
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(btn_h))
                                        .px(px(metrics.s(16.)))
                                        .on_hover(|hovered, window, cx| {
                                            transitions::set_target(
                                                "hero-details-btn",
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(7.)))
                                        .text_size(px(metrics.t(13.)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::white())
                                        .on_click(move |_, _, cx| {
                                            st_details.update(cx, |s, cx| {
                                                s.open_details(item_clone_details.clone(), cx);
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            details_t,
                                            2.0 * metrics.scale,
                                            radii::pill(),
                                            lerp_hsla(
                                                gpui::rgba(0x16161BB8).into(),
                                                gpui::rgba(0xFFFFFF2A).into(),
                                                details_t,
                                            ),
                                            lerp_hsla(
                                                colors::border_medium(),
                                                colors::white(),
                                                details_t,
                                            ),
                                            colors::white(),
                                            0.28,
                                        ))
                                        .child(icon(
                                            IconName::Info,
                                            metrics.s(15.),
                                            lerp_hsla(
                                                gpui::rgba(0xFFFFFFBD).into(),
                                                colors::white(),
                                                details_t,
                                            ),
                                        ))
                                        .child(tr("Details"))
                                }),
                        ),
                )
                // Bottom-Right Smooth Filling Pill Carousel Indicator
                .when(total_slides > 1, |row| {
                    let active_pill_w = metrics.s(46.0);
                    let dot_w = metrics.s(7.0);
                    let pill_h = metrics.s(6.5);
                    let prev_slide_idx = state
                        .prev_hero_index
                        .filter(|_| pill_t < 1.0)
                        .map(|p| p % total_slides);
                    row.child(
                        div()
                            .id("hero-dots-row")
                            .pb(px(metrics.s(10.)))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(7.)))
                            .on_hover(move |hovered, _, cx| {
                                st_hover_dots.update(cx, |s, cx| {
                                    s.set_hero_control_hovered(HOVER_DOTS, *hovered, cx);
                                });
                            })
                            .children((0..total_slides).map(|i| {
                                let active = i == idx;
                                let visited = i < idx;
                                let was_active = prev_slide_idx == Some(i);
                                let st_dot = entity.clone();

                                if active {
                                    let fill_el = div()
                                        .h_full()
                                        .w(relative(pill_frac))
                                        .rounded(radii::pill())
                                        .bg(colors::accent());

                                    let pill = div()
                                        .id(SharedString::from(format!("hero-dot-{}", i)))
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(pill_h))
                                        .rounded(radii::pill())
                                        .bg(gpui::rgba(0xFFFFFF45))
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .on_click(move |_, _, cx| {
                                            st_dot.update(cx, |s, cx| {
                                                s.set_hero_index(i);
                                                cx.notify();
                                            });
                                        })
                                        .child(fill_el)
                                        .child(pill_on_screen_probe());

                                    pill.w(px(lerp_f32(dot_w, active_pill_w, pill_t)))
                                        .into_any_element()
                                } else {
                                    let target_bg: gpui::Hsla = if visited {
                                        gpui::rgba(0xFFFFFFD9).into()
                                    } else {
                                        gpui::rgba(0xFFFFFF4D).into()
                                    };
                                    let dot = div()
                                        .id(SharedString::from(format!("hero-dot-{}", i)))
                                        .cursor(CursorStyle::PointingHand)
                                        .h(px(pill_h))
                                        .rounded(radii::pill())
                                        .hover(|s| s.bg(colors::white()))
                                        .on_click(move |_, _, cx| {
                                            st_dot.update(cx, |s, cx| {
                                                s.set_hero_index(i);
                                                cx.notify();
                                            });
                                        });

                                    if was_active {
                                        dot.w(px(lerp_f32(active_pill_w, dot_w, pill_t)))
                                            .bg(lerp_hsla(colors::white(), target_bg, pill_t))
                                            .into_any_element()
                                    } else {
                                        dot.w(px(dot_w)).bg(target_bg).into_any_element()
                                    }
                                }
                            })),
                    )
                }),
        )
        // Left & Right carousel arrows placed after Bottom Bar so they remain on top & clickable
        .when(total_slides > 1, |d| {
            d.child(
                div()
                    .id("hero-prev-btn")
                    .cursor(CursorStyle::PointingHand)
                    .absolute()
                    .left(px((pad_x * 0.35).max(8.)))
                    .top(px(arrow_top))
                    .size(px(arrow_sz))
                    .opacity(lerp_f32(arrow_idle_opacity, 1.0, prev_t))
                    .on_hover(move |hovered, window, cx| {
                        transitions::set_target(
                            "hero-prev-btn",
                            if *hovered { 1.0 } else { 0.0 },
                            175,
                            window,
                            cx,
                        );
                        st_hover_prev.update(cx, |s, cx| {
                            s.set_hero_control_hovered(HOVER_PREV, *hovered, cx)
                        });
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, _, cx| {
                        st_prev.update(cx, |s, cx| s.hero_prev(cx));
                    })
                    .child(hover_pill_layer(
                        prev_t,
                        2.0 * metrics.scale,
                        radii::pill(),
                        lerp_hsla(
                            gpui::rgba(0x00000066).into(),
                            gpui::rgba(0xFFFFFF2A).into(),
                            prev_t,
                        ),
                        lerp_hsla(
                            gpui::rgba(0xFFFFFF22).into(),
                            colors::border_strong(),
                            prev_t,
                        ),
                        colors::white(),
                        0.28,
                    ))
                    .child(icon(IconName::ChevronLeft, metrics.s(17.), colors::white())),
            )
            .child(
                div()
                    .id("hero-next-btn")
                    .cursor(CursorStyle::PointingHand)
                    .absolute()
                    .right(px((pad_x * 0.35).max(8.)))
                    .top(px(arrow_top))
                    .size(px(arrow_sz))
                    .opacity(lerp_f32(arrow_idle_opacity, 1.0, next_t))
                    .on_hover(move |hovered, window, cx| {
                        transitions::set_target(
                            "hero-next-btn",
                            if *hovered { 1.0 } else { 0.0 },
                            175,
                            window,
                            cx,
                        );
                        st_hover_next.update(cx, |s, cx| {
                            s.set_hero_control_hovered(HOVER_NEXT, *hovered, cx)
                        });
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, _, cx| {
                        st_next.update(cx, |s, cx| s.hero_next(cx));
                    })
                    .child(hover_pill_layer(
                        next_t,
                        2.0 * metrics.scale,
                        radii::pill(),
                        lerp_hsla(
                            gpui::rgba(0x00000066).into(),
                            gpui::rgba(0xFFFFFF2A).into(),
                            next_t,
                        ),
                        lerp_hsla(
                            gpui::rgba(0xFFFFFF22).into(),
                            colors::border_strong(),
                            next_t,
                        ),
                        colors::white(),
                        0.28,
                    ))
                    .child(icon(
                        IconName::ChevronRight,
                        metrics.s(17.),
                        colors::white(),
                    )),
            )
        })
        .into_any_element()
}

/// Notes in prepaint whether any of the element it fills is visible. The hero is built while it
/// is within half a window of the screen, where its progress pill may still be out of sight.
fn pill_on_screen_probe() -> impl IntoElement {
    canvas(
        |bounds, window, _| {
            // The content mask is what the page's scroll area (above a docked music bar, for
            // one) leaves visible, within the window.
            if !window.content_mask().bounds.intersect(&bounds).is_empty() {
                PILL_ON_SCREEN.set(true);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub fn render_hero_banner(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let hero_h = metrics.hero_height;
    div()
        .relative()
        .w_full()
        .h(px(hero_h))
        .flex_shrink_0()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .inset_0()
                .child(render_hero_backdrop(state, hero_h)),
        )
        .child(render_hero_foreground_sized(state, entity, metrics, hero_h))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        BUILT, HOVER_ACTIONS, HOVER_ALL, HOVER_DOTS, HOVER_NEXT, HOVER_PREV, begin_frame,
        note_hovered, progress_at, take_unbuilt_controls,
    };

    #[test]
    fn change_animations_run_from_the_change_and_then_stay_done() {
        let at = Instant::now();
        let after = |ms| at + Duration::from_millis(ms);
        assert_eq!(progress_at(None, after(10), 260), 1.0);
        assert_eq!(progress_at(Some(at), at, 260), 0.0);
        let mid = progress_at(Some(at), after(130), 260);
        assert!(mid > 0.5 && mid < 1.0, "{mid}");
        assert!(progress_at(Some(at), after(200), 260) > mid);
        // A hero built again later shows the finished state instead of replaying the change.
        assert_eq!(progress_at(Some(at), after(260), 260), 1.0);
        assert_eq!(progress_at(Some(at), after(60_000), 260), 1.0);
    }

    /// One main-window frame that builds `controls`.
    fn frame(controls: u8) {
        begin_frame();
        BUILT.set(controls);
    }

    #[test]
    fn controls_a_frame_dropped_count_as_unbuilt_after_they_come_back() {
        frame(HOVER_ALL);
        take_unbuilt_controls();
        assert_eq!(take_unbuilt_controls(), 0);
        // The hero is scrolled away for a frame, then built again, between two ticks.
        frame(0);
        frame(HOVER_ALL);
        assert_eq!(take_unbuilt_controls(), HOVER_ALL);
        assert_eq!(take_unbuilt_controls(), 0);
    }

    #[test]
    fn arrows_and_dots_are_unbuilt_with_one_slide() {
        frame(HOVER_ALL);
        take_unbuilt_controls();
        frame(HOVER_ACTIONS);
        assert_eq!(
            take_unbuilt_controls(),
            HOVER_PREV | HOVER_NEXT | HOVER_DOTS
        );
    }

    #[test]
    fn a_hover_after_the_rebuild_keeps_its_control() {
        frame(HOVER_ALL);
        take_unbuilt_controls();
        frame(0);
        frame(HOVER_ALL);
        note_hovered(HOVER_PREV);
        assert_eq!(
            take_unbuilt_controls(),
            HOVER_NEXT | HOVER_ACTIONS | HOVER_DOTS
        );
    }
}
