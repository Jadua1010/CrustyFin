use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, CursorStyle, Entity, IntoElement, ObjectFit, SharedString,
    SharedUri, div, img, linear_color_stop, linear_gradient, prelude::*, px, relative,
};

use crate::backend::metadata::truncate_text_at_word;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    DisplayMetrics, colors, format_runtime_hm, hover_pill_layer, lerp_f32, lerp_hsla, radii,
};
use crate::ui::transitions;

const HERO_ROTATE_MS: u64 = 6500;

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
                .map(|el| {
                    if epoch > 0 {
                        el.with_animation(
                            SharedString::from(format!("hero-bg-fade-{}", epoch)),
                            Animation::new(Duration::from_millis(580))
                                .with_easing(gpui::ease_out_quint()),
                            |animated, delta| animated.opacity(delta),
                        )
                        .into_any_element()
                    } else {
                        el.into_any_element()
                    }
                })
        })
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
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(gpui::rgba(0x0D0D0FA6), 0.0),
                    linear_color_stop(gpui::rgba(0x0D0D0F00), 0.56),
                )),
        )
        // Smooth atmospheric mid-fade down across Continue Watching into page canvas
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px((canvas_height * 0.62).clamp(canvas_height.min(220.0), 680.0).min(canvas_height)))
                .bg(linear_gradient(
                    0.0,
                    linear_color_stop(
                        crate::ui::theme::with_alpha(colors::canvas(), 0.84),
                        0.0,
                    ),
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
                .h(px((canvas_height * 0.36).clamp(canvas_height.min(140.0), 400.0).min(canvas_height)))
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
                    .child("No spotlight titles available"),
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

    let episode_eyebrow = if is_episode {
        let sn = item.season_number.unwrap_or(1);
        let en = item.episode_number.unwrap_or(1);
        let series = item.series_title.as_deref().unwrap_or("SERIES");
        Some(format!("{} • S{:02} E{:02}", series.to_uppercase(), sn, en))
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
        format!("{} left", format_runtime_hm(rem_mins))
    } else {
        format_runtime_hm(item.duration_minutes)
    };

    let genre_label = item
        .genres
        .first()
        .cloned()
        .unwrap_or_else(|| if is_series || is_episode { "Series" } else { "Movie" }.to_string());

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
    let resume_epoch = state.hero_resume_epoch;
    let anim_active = !state.hero_hovered
        && state.active_modal.is_none()
        && state.selected_media_for_details.is_none()
        && state.context_menu.is_none()
        && state.active_view_id == "home"
        && total_slides > 1;
    let (start_frac, rem_ms) = hero_anim_window(
        anim_active,
        state.hero_anim_start_ms,
        state.hero_elapsed_ms,
        HERO_ROTATE_MS,
    );

    let play_t = transitions::is_hover_animated("hero-play-btn");
    let details_t = transitions::is_hover_animated("hero-details-btn");
    let watch_t = transitions::is_hover_animated("hero-watched-btn");
    let fav_t = transitions::is_hover_animated("hero-fav-btn");
    let prev_t = transitions::is_hover_animated("hero-prev-btn");
    let next_t = transitions::is_hover_animated("hero-next-btn");

    let btn_h = metrics.btn_h;
    let pad_x = metrics.page_pad_x;

    div()
        .id("hero-spotlight")
        .relative()
        .w_full()
        .h(px(hero_h))
        .flex_shrink_0()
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
                                .when_some(episode_eyebrow, |col, txt| {
                                    col.child(
                                        div()
                                            .font_family(crate::ui::theme::FONT_MONO)
                                            .text_size(px(metrics.t(11.5)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(gpui::rgba(0xFFFFFFBD))
                                            .child(txt),
                                    )
                                })
                                // Left-aligned ClearLogo or bold uppercase Title
                                .child({
                                    let title_upper = item.title.to_uppercase();
                                    let title_sz = lerp_f32(metrics.t(28.0), metrics.t(42.0), compact_t);
                                    let title_lh = title_sz + metrics.lh(2.0);
                                    let logo_max_w = lerp_f32(metrics.s(420.0), metrics.s(560.0), compact_t);
                                    let logo_box_h = lerp_f32(metrics.s(72.0), metrics.s(116.0), compact_t);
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
                                    if let Some(logo) = item.logo_url.clone().filter(|u| !u.is_empty()) {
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
                                                    .id(SharedString::from(format!("hero-logo-{}", item.id)))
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
                                                    .child(icon(IconName::StarFilled, metrics.s(12.5), colors::amber_light()))
                                                    .child(format!("{:.1}", score)),
                                            )
                                        })
                                        .when(item.year > 0, |row| {
                                            row.when(item.community_rating.is_some(), |r| r.child("•"))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(metrics.s(4.)))
                                                        .child(icon(IconName::Calendar, metrics.s(11.5), gpui::rgba(0xFFFFFF85).into()))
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
                                .map(|el| {
                                    if epoch > 0 {
                                        el.with_animation(
                                            SharedString::from(format!("hero-meta-fade-{}", epoch)),
                                            Animation::new(Duration::from_millis(420))
                                                .with_easing(gpui::ease_out_quint()),
                                            |animated, delta| animated.opacity(0.08 + delta * 0.92),
                                        )
                                        .into_any_element()
                                    } else {
                                        el.into_any_element()
                                    }
                                }),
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
                                        s.set_hero_control_hovered(4, *hovered, cx);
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
                                                s.play_item(item_clone_play.clone(), None, None, None, true, cx);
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
                                        .child(if is_resuming { "Resume" } else { "Play" })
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
                                        .child("Details")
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
                        .filter(|_| epoch > 0)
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
                                    s.set_hero_control_hovered(8, *hovered, cx);
                                });
                            })
                            .children((0..total_slides).map(|i| {
                                let active = i == idx;
                                let visited = i < idx;
                                let was_active = prev_slide_idx == Some(i);
                                let st_dot = entity.clone();

                                if active {
                                    let bar = div()
                                        .id(SharedString::from(format!(
                                            "hero-pill-fill-{}-{}-{}",
                                            i, epoch, resume_epoch
                                        )))
                                        .h_full()
                                        .rounded(radii::pill())
                                        .bg(colors::accent());

                                    let fill_el = if anim_active {
                                        bar.with_animation(
                                            SharedString::from(format!(
                                                "hero-pill-prog-{}-{}-{}",
                                                i, epoch, resume_epoch
                                            )),
                                            Animation::new(Duration::from_millis(rem_ms)),
                                            move |el, delta| {
                                                let frac = start_frac + (1.0 - start_frac) * delta;
                                                el.w(relative(frac))
                                            },
                                        )
                                        .into_any_element()
                                    } else {
                                        bar.w(relative(start_frac)).into_any_element()
                                    };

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
                                        .child(fill_el);

                                    if epoch > 0 {
                                        pill.with_animation(
                                            SharedString::from(format!(
                                                "hero-pill-exp-{}-{}",
                                                i, epoch
                                            )),
                                            Animation::new(Duration::from_millis(260))
                                                .with_easing(gpui::ease_out_quint()),
                                            move |el, delta| {
                                                el.w(px(lerp_f32(dot_w, active_pill_w, delta)))
                                            },
                                        )
                                        .into_any_element()
                                    } else {
                                        pill.w(px(active_pill_w)).into_any_element()
                                    }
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
                                        dot.with_animation(
                                            SharedString::from(format!(
                                                "hero-pill-col-{}-{}",
                                                i, epoch
                                            )),
                                            Animation::new(Duration::from_millis(260))
                                                .with_easing(gpui::ease_out_quint()),
                                            move |el, delta| {
                                                el.w(px(lerp_f32(active_pill_w, dot_w, delta)))
                                                    .bg(lerp_hsla(colors::white(), target_bg, delta))
                                            },
                                        )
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
                        st_hover_prev.update(cx, |s, cx| s.set_hero_control_hovered(1, *hovered, cx));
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
                        st_hover_next.update(cx, |s, cx| s.set_hero_control_hovered(2, *hovered, cx));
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
                    .child(icon(IconName::ChevronRight, metrics.s(17.), colors::white())),
            )
        })
        .into_any_element()
}

/// Computes `(start_frac, remaining_ms)` for the active hero progress pill.
///
/// While animating, `start_ms` stays anchored to the moment the current slide or resume segment
/// began so unrelated mid-slide re-renders never shrink `remaining_ms` under an existing GPUI
/// animation ID. When paused, renders the frozen elapsed position.
pub fn hero_anim_window(
    anim_active: bool,
    hero_anim_start_ms: u64,
    hero_elapsed_ms: u64,
    rotate_ms: u64,
) -> (f32, u64) {
    let anchor_ms = if anim_active {
        hero_anim_start_ms.min(rotate_ms)
    } else {
        hero_elapsed_ms.min(rotate_ms)
    };
    let start_frac = (anchor_ms as f32 / rotate_ms as f32).clamp(0.0, 1.0);
    let rem_ms = rotate_ms.saturating_sub(anchor_ms).max(16);
    (start_frac, rem_ms)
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
    use super::*;

    #[test]
    fn hero_anim_window_keeps_stable_duration_during_active_segment_and_pauses_at_elapsed() {
        assert_eq!(hero_anim_window(true, 0, 0, HERO_ROTATE_MS), (0.0, 6500));
        assert_eq!(hero_anim_window(true, 0, 2250, HERO_ROTATE_MS), (0.0, 6500));

        let (paused_frac, paused_rem) = hero_anim_window(false, 0, 3250, HERO_ROTATE_MS);
        assert!((paused_frac - 0.5).abs() < 1e-4);
        assert_eq!(paused_rem, 3250);

        let (resumed_frac, resumed_rem) = hero_anim_window(true, 3250, 3500, HERO_ROTATE_MS);
        assert!((resumed_frac - 0.5).abs() < 1e-4);
        assert_eq!(resumed_rem, 3250);
    }
}
