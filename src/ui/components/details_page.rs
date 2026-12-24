use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    Animation, AnimationExt, CursorStyle, Entity, IntoElement, MouseButton, ObjectFit,
    SharedString, SharedUri, div, img, linear_color_stop, linear_gradient, prelude::*, px,
};
use std::time::Duration;

use crate::backend::audio_ranker;
use crate::backend::metadata::{season_to_media_item, truncate_text_at_word};
use crate::backend::seerr::{SeerrMedia, SeerrRecommendationSeed};
use crate::ui::app_state::{ActiveModal, ContextMenuState, CrustyFinState};
use crate::ui::components::discover_page::{SeerrMovieRecommendations, SeerrPage};
use crate::ui::icons::{IconName, icon, spinner};
use crate::ui::theme::{
    self, AmbientPagePalette, DisplayMetrics, colors, format_duration_colon, format_end_time,
    format_runtime_hm, hover_glow, hover_pill_layer, lerp_f32, lerp_hsla, radii, with_alpha,
};
use crate::ui::transitions;
use crate::ui::widgets::breadcrumbs::{TrailSurface, breadcrumbs, episode_trail};
use crate::ui::widgets::cover_image::{circle_avatar_img, cover_img};
use crate::ui::widgets::text_input::TextInput;

const EPISODE_CHUNK_SIZE: usize = 12;
const AUTO_DROPDOWN_MAX_PILLS: usize = 7;

/// Decide automatically whether season pills would overflow the controls row and
/// should collapse into a compact season selector dropdown.
pub fn should_use_season_dropdown(
    seasons: &[crate::backend::models::SeasonItem],
    usable_w: f32,
    ui_scale: f32,
) -> bool {
    if seasons.len() <= 1 {
        return false;
    }
    if seasons.len() > AUTO_DROPDOWN_MAX_PILLS {
        return true;
    }
    let scale = ui_scale.max(0.75);
    let reserved_right_w = 400.0 * scale;
    let available_pills_w = (usable_w - reserved_right_w).max(160.0);
    let gap_w = 6.0 * scale;
    let mut total_w = 0.0f32;
    for (idx, season) in seasons.iter().enumerate() {
        if idx > 0 {
            total_w += gap_w;
        }
        let chars = season.name.chars().count().min(32) as f32;
        let count_badge_w = if season.episode_count.is_some() {
            24.0 * scale
        } else {
            0.0
        };
        let pill_w = chars * 6.3 * scale + count_badge_w + 22.0 * scale;
        total_w += pill_w;
    }
    total_w > available_pills_w
}

/// Partition `total` episodes into 1-based inclusive display ranges (e.g. `1..=12`, `13..=24`).
pub fn episode_chunk_ranges(total: usize, chunk_size: usize) -> Vec<(usize, usize)> {
    if total == 0 || chunk_size == 0 {
        return Vec::new();
    }
    let mut ranges = Vec::with_capacity(total.div_ceil(chunk_size));
    let mut start = 0usize;
    while start < total {
        let end = (start + chunk_size).min(total);
        ranges.push((start + 1, end));
        start = end;
    }
    ranges
}

/// Case-insensitive match against episode title, overview, or shorthand number (`12`, `e12`, `s01e12`).
pub fn episode_matches_query(ep: &crate::backend::models::MediaItem, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    if ep.title.to_lowercase().contains(&q) || ep.overview.to_lowercase().contains(&q) {
        return true;
    }
    if let Some(ep_num) = ep.episode_number {
        let ep_plain = ep_num.to_string();
        let ep_short = format!("e{ep_num}");
        let ep_padded = format!("e{ep_num:02}");
        if ep_plain == q || ep_short.contains(&q) || ep_padded.contains(&q) {
            return true;
        }
        if let Some(s_num) = ep.season_number {
            let full_code = format!("s{s_num:02}e{ep_num:02}");
            let full_short = format!("s{s_num}e{ep_num}");
            if full_code.contains(&q) || full_short.contains(&q) {
                return true;
            }
        }
    }
    false
}

pub fn render_details_page(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
    ambient: &AmbientPagePalette,
    episode_search_input: &Entity<TextInput>,
    cast_scroll: &gpui::ScrollHandle,
    seerr_page: Option<&Entity<SeerrPage>>,
    seerr_recommendations: &SeerrMovieRecommendations,
) -> impl IntoElement {
    let Some(item) = state.selected_media_for_details.as_ref() else {
        return div().into_any_element();
    };
    if item.is_person() {
        return crate::ui::components::person_page::render_person_page(
            state, entity, metrics, ambient,
        );
    }
    let credits = crate::backend::credits::credits(item.people.as_deref().unwrap_or(&[]));
    let credit_block = credit_lines(&credits, item, &entity, metrics);

    let item_play = item.clone();
    let item_watch = item.clone();
    let item_fav = item.clone();
    let item_meta = item.clone();
    // Admin actions and Media Info go to the server of the version picked.
    let (admin_origin, admin_id) = state.admin_target(item);
    let item_info_id = admin_id.clone();
    let item_info_origin = admin_origin.clone();

    let is_series = item
        .media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Series"))
        .unwrap_or(false);
    let is_episode = item
        .media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Episode"))
        .unwrap_or(false);
    let is_movie = item
        .media_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("Movie"));
    let show_download = is_movie || is_episode;
    let item_download = state.download_for_item(item).cloned();
    let show_media_info = !is_series
        && crate::ui::components::context_menu::supports_media_info(item.media_type.as_deref());

    let sources = item.media_sources.as_deref().unwrap_or(&[]);
    let show_server_badges = state.show_server_badges();
    let version_labels =
        crate::backend::models::federated_source_labels(sources, show_server_badges, &item.title);
    let active_source = state
        .selected_source
        .as_ref()
        .and_then(|sid| sources.iter().find(|s| s.matches(sid)))
        .or_else(|| sources.first());

    let tracks = active_source
        .map(|s| s.media_streams.as_slice())
        .or(item.media_streams.as_deref())
        .unwrap_or(&[]);

    let ranked_audio = audio_ranker::score_and_rank_audio_tracks(
        item,
        tracks,
        &state.media_prefs.preferred_audio_language,
    );
    let sub_tracks: Vec<_> = tracks
        .iter()
        .filter(|t| t.stream_type.eq_ignore_ascii_case("Subtitle"))
        .collect();

    let active_audio_idx = state
        .selected_audio_stream_index
        .or_else(|| ranked_audio.first().map(|r| r.track.index));
    let active_sub_idx: Option<i32> = match state.selected_subtitle_stream_index {
        Some(explicit) => explicit,
        None => {
            let aud_lang = active_audio_idx.and_then(|idx| {
                tracks
                    .iter()
                    .find(|t| t.index == idx)
                    .and_then(|t| t.language.as_deref())
            });
            audio_ranker::select_preferred_subtitle_track(
                tracks,
                &state.media_prefs.default_subtitle_mode,
                &state.media_prefs.preferred_subtitle_language,
                aud_lang,
            )
        }
    };

    let total_secs = item
        .total_duration_seconds
        .unwrap_or(item.duration_minutes * 60);
    let selected = item.state_for(admin_origin.as_deref(), &admin_id);
    let pos_secs = selected.progress.unwrap_or(0);
    let remaining_secs = (total_secs - pos_secs).max(0);
    let ends_at = if !is_series && remaining_secs > 60 {
        format_end_time(remaining_secs)
    } else {
        String::new()
    };

    let is_played = selected.played.unwrap_or(false);
    let is_fav = if state.federation_settings.sync_favorites {
        item.is_favorite
    } else {
        selected.favorite
    }
    .unwrap_or(false);

    let hero_h = metrics.details_hero_height;
    let det_compact_t = ((hero_h - 320.0) / (520.0 - 320.0)).clamp(0.0, 1.0);
    let fg_pt = metrics.nav_height + lerp_f32(14.0, 42.0, det_compact_t);
    let fg_pb = lerp_f32(20.0, 36.0, det_compact_t);
    let fg_gap = lerp_f32(9.0, 14.0, det_compact_t);
    let pad_x = metrics.page_pad_x;
    let gap = metrics.s(16.0);
    let usable_w = (metrics.vw - pad_x * 2.0).max(720.0);
    let cols_seasons = (metrics.poster_cols + 2).min(8);
    let cols_episodes = metrics.wide_cols;
    let season_h = ((usable_w - (cols_seasons as f32 - 1.0) * metrics.s(12.0))
        / cols_seasons as f32)
        .max(100.0)
        * 1.5;
    let season_h = season_h.round();
    let ep_h = ((usable_w - (cols_episodes as f32 - 1.0) * gap) / cols_episodes as f32).max(200.0)
        * (9.0 / 16.0);
    let ep_h = ep_h.round();
    let ui_scale = metrics.scale;
    let play_h = metrics.s(48.0);
    let play_px = metrics.s(32.0);
    let circle_sz = metrics.s(46.0);
    let sec_title_px = metrics.section_title_px;
    let card_title_px = metrics.card_title_px;
    let card_sub_px = metrics.card_sub_px;
    let play_hover_t = transitions::is_hover_animated("details-play-btn");
    let backdrop_fallback = item.poster_url.clone();
    let bg_img_uri = if !item.backdrop_url.is_empty() {
        item.backdrop_url.clone()
    } else {
        item.poster_url.clone()
    };

    let st_play = entity.clone();
    let st_watch = entity.clone();
    let st_fav = entity.clone();
    let st_download = entity.clone();
    let st_info = entity.clone();
    let st_refresh = entity.clone();
    // Metadata/image editing needs an administrator (the server answers 403 otherwise).
    let show_admin = state.is_admin_for(admin_origin.as_deref()) == Some(true);
    let st_more = entity.clone();
    let st_more_edit = entity.clone();
    let st_more_info = entity.clone();
    let st_more_ref = entity.clone();
    let st_hero_ctx = entity.clone();
    let item_hero_ctx = item.clone();
    let seerr_recommendation_seed = item.provider_id("Tmdb").and_then(|id| {
        let id = id.parse::<i64>().ok()?;
        match item.media_type.as_deref() {
            Some(kind) if kind.eq_ignore_ascii_case("movie") => {
                Some(SeerrRecommendationSeed::Movie(id))
            }
            Some(kind)
                if kind.eq_ignore_ascii_case("series") || kind.eq_ignore_ascii_case("tv") =>
            {
                Some(SeerrRecommendationSeed::Tv(id))
            }
            _ => None,
        }
    });
    let play_source_id = active_source.map(|s| s.key());
    let play_audio = active_audio_idx;
    let play_sub = Some(active_sub_idx);

    div()
        .w_full()
        .flex_shrink_0()
        .bg(ambient.page_deep)
        .flex()
        .flex_col()
        // HERO SECTION
        .child(
            div()
                .id("details-hero-section")
                .relative()
                .w_full()
                .min_h(px(hero_h))
                .flex_shrink_0()
                .overflow_hidden()
                .bg(ambient.hero_base)
                .flex()
                .flex_col()
                .justify_end()
                .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    st_hero_ctx.update(cx, |s, cx| {
                        s.context_menu = Some(ContextMenuState {
                            item: item_hero_ctx.clone(),
                            position: pos,
                        });
                        cx.notify();
                    });
                })
                // Explicit-height backdrop container + scrims bound directly to image bounds
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(hero_h))
                        .overflow_hidden()
                        .child(
                            img(SharedUri::from(bg_img_uri))
                                .id(SharedString::from(format!("det-bg-{}", item.id)))
                                .w_full()
                                .h(px(hero_h))
                                .object_fit(ObjectFit::Cover)
                                .with_fallback(move || {
                                    img(SharedUri::from(backdrop_fallback.clone()))
                                        .w_full()
                                        .h(px(hero_h))
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                }),
                        )
                        // Top scrim melting seamlessly under transparent Top Nav
                        .child({
                            let scrim_base = if crate::ui::theme::is_light_mode() {
                                colors::media_scrim(0.72)
                            } else {
                                with_alpha(ambient.hero_base, 0.68)
                            };
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(195.))
                                .bg(linear_gradient(
                                    180.0,
                                    linear_color_stop(scrim_base, 0.0),
                                    linear_color_stop(with_alpha(scrim_base, 0.0), 1.0),
                                ))
                        })
                        // Left scrim for text readability over full-bleed art
                        .child({
                            let scrim_left = if crate::ui::theme::is_light_mode() {
                                colors::media_scrim(0.84)
                            } else {
                                with_alpha(ambient.hero_base, 0.86)
                            };
                            div()
                                .absolute()
                                .inset_0()
                                .bg(linear_gradient(
                                    90.0,
                                    linear_color_stop(scrim_left, 0.0),
                                    linear_color_stop(with_alpha(scrim_left, 0.0), 0.68),
                                ))
                        })
                        // Tall bottom gradient over artwork, then feather cleanly into ambient.hero_base at hero edge
                        .child({
                            let art_fade = if crate::ui::theme::is_light_mode() {
                                colors::media_scrim(0.86)
                            } else {
                                ambient.hero_base
                            };
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px((hero_h * 0.72).clamp(hero_h.min(240.0), hero_h)))
                                .bg(linear_gradient(
                                    0.0,
                                    linear_color_stop(art_fade, 0.14),
                                    linear_color_stop(with_alpha(art_fade, 0.0), 1.0),
                                ))
                        })
                        .when(crate::ui::theme::is_light_mode(), |box_d| {
                            box_d.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(72.))
                                    .bg(linear_gradient(
                                        0.0,
                                        linear_color_stop(ambient.hero_base, 0.0),
                                        linear_color_stop(with_alpha(ambient.hero_base, 0.0), 1.0),
                                    )),
                            )
                        }),
                )
                // Foreground Hero Metadata Stack
                .child(
                    div()
                        .relative()
                        .w_full()
                        .px(px(pad_x))
                        .pt(px(fg_pt))
                        .pb(px(fg_pb))
                        .flex()
                        .flex_col()
                        .gap(px(fg_gap))
                        // Show › Season › Episode, each level above the episode a link.
                        .when(is_episode, |col| {
                            col.child(breadcrumbs(
                                "details-trail",
                                episode_trail(item, &entity),
                                crate::ui::theme::ft(12.),
                                TrailSurface::Media,
                            ))
                        })
                        // Logo PNG or Massive Title
                        .child({
                            let upper = item.title.to_uppercase();
                            let title_max_w = metrics.s(860.0);
                            let title_sz = metrics.t(54.0);
                            let title_lh = metrics.lh(58.0);
                            let logo_max_w = metrics.s(640.0);
                            let logo_box_h = metrics.s(152.0);
                            let logo_img_h = metrics.s(150.0);
                            let logo_img_w = metrics.s(620.0);
                            let title_elem = {
                                let t = upper.clone();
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
                                let loading_t = title_elem.clone();
                                let fallback_t = title_elem;
                                div()
                                    .max_w(px(logo_max_w))
                                    .h(px(logo_box_h))
                                    .flex()
                                    .items_end()
                                    .justify_start()
                                    .overflow_hidden()
                                    .child(
                                        img(SharedUri::from(logo))
                                            .id(SharedString::from(format!("det-logo-{}", item.id)))
                                            .h(px(logo_img_h))
                                            .max_w(px(logo_img_w))
                                            .object_fit(ObjectFit::Contain)
                                            .with_loading(loading_t)
                                            .with_fallback(fallback_t),
                                    )
                                    .into_any_element()
                            } else {
                                title_elem()
                            }
                        })
                        // Metadata Bar: Year • Duration • Rating badge • ★ Community • Mono Resolution • Ends at
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(12.))
                                .when(item.year > 0, |r| {
                                    r.child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(gpui::rgba(0xFFFFFFBD))
                                            .child(item.year.to_string()),
                                    )
                                })
                                .when(item.duration_minutes > 0, |r| {
                                    r.child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .text_color(gpui::rgba(0xFFFFFFBD))
                                            .child(format_runtime_hm(item.duration_minutes)),
                                    )
                                })
                                .when_some(item.official_rating.as_ref().filter(|r| !r.is_empty()), |r, off| {
                                    r.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .bg(gpui::rgba(0xFFFFFF12))
                                            .border_1()
                                            .border_color(gpui::rgba(0xFFFFFF29))
                                            .text_size(px(crate::ui::theme::ft(11.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(gpui::rgba(0xFFFFFFBD))
                                            .child(off.clone()),
                                    )
                                })
                                .when_some(item.community_rating, |r, score| {
                                    r.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::amber_light())
                                            .child(icon(IconName::StarFilled, 13., colors::amber_light()))
                                            .child(format!("{:.1}", score)),
                                    )
                                })
                                .when(!item.resolution.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .bg(gpui::rgba(0xFFFFFF12))
                                            .border_1()
                                            .border_color(gpui::rgba(0xFFFFFF1A))
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(crate::ui::theme::ft(11.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::white())
                                            .child(item.resolution.clone()),
                                    )
                                })
                                .when(!ends_at.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .text_color(gpui::rgba(0xFFFFFF85))
                                            .child(ends_at),
                                    )
                                }),
                        )
                        // Primary Action Row (fixed height + zero-layout-shift floating hover layers)
                        .child(
                            div()
                                .relative()
                                .pt(px(metrics.s(6.)))
                                .h(px(play_h.max(circle_sz) + metrics.s(6.)))
                                .flex()
                                .items_center()
                                .gap(px(metrics.s(11.)))
                                .child(
                                    div()
                                        .id("details-play-btn")
                                        .cursor(CursorStyle::PointingHand)
                                        .relative()
                                        .h(px(play_h))
                                        .px(px(play_px))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(metrics.s(10.)))
                                        .text_size(px(metrics.t(15.5)))
                                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                        .text_color(colors::on_accent())
                                        .on_hover(|hovered, window, cx| {
                                            transitions::set_target(
                                                "details-play-btn",
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .on_click(move |_, _, cx| {
                                            st_play.update(cx, |s, cx| {
                                                s.play_item(
                                                    item_play.clone(),
                                                    play_source_id.clone(),
                                                    play_audio,
                                                    play_sub,
                                                    true,
                                                    cx,
                                                );
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            play_hover_t,
                                            2.5 * ui_scale,
                                            radii::pill(),
                                            lerp_hsla(
                                                colors::accent(),
                                                colors::accent_hover(),
                                                play_hover_t,
                                            ),
                                            colors::accent(),
                                            colors::hover_glow(),
                                            1.15,
                                        ))
                                        .child(icon(IconName::PlayFilled, metrics.s(17.5), colors::on_accent()))
                                        .child(if pos_secs > 15 { tr("Resume") } else { tr("Play") }),
                                )
                                // Mark Watched circle
                                .child(circle_action_btn(
                                    "det-watched-btn",
                                    circle_sz,
                                    ui_scale,
                                    if is_played {
                                        IconName::CheckCircle2
                                    } else {
                                        IconName::Check
                                    },
                                    if is_played {
                                        colors::emerald_light()
                                    } else {
                                        colors::white()
                                    },
                                    if is_played {
                                        colors::emerald_tint()
                                    } else {
                                        gpui::rgba(0xFFFFFF12).into()
                                    },
                                    if is_played {
                                        colors::emerald_border()
                                    } else {
                                        colors::border_medium()
                                    },
                                    move |cx| {
                                        st_watch.update(cx, |s, cx| {
                                            s.toggle_watched(item_watch.clone(), cx);
                                        });
                                    },
                                ))
                                // Favorite circle
                                .child(circle_action_btn(
                                    "det-fav-btn",
                                    circle_sz,
                                    ui_scale,
                                    if is_fav {
                                        IconName::HeartFilled
                                    } else {
                                        IconName::Heart
                                    },
                                    if is_fav { colors::rose() } else { colors::white() },
                                    if is_fav {
                                        colors::rose_tint()
                                    } else {
                                        gpui::rgba(0xFFFFFF12).into()
                                    },
                                    if is_fav {
                                        colors::rose_border()
                                    } else {
                                        colors::border_medium()
                                    },
                                    move |cx| {
                                        st_fav.update(cx, |s, cx| {
                                            s.toggle_favorite(item_fav.clone(), cx);
                                        });
                                    },
                                ))
                                .when(show_download, |row| {
                                    let status = item_download.as_ref().map(|download| download.status);
                                    let download_id =
                                        item_download.as_ref().map(|download| download.id.clone());
                                    let progress = item_download
                                        .as_ref()
                                        .and_then(crate::backend::downloads::OfflineDownload::progress_pct);
                                    let color = match status {
                                        Some(crate::backend::downloads::DownloadStatus::Complete) => {
                                            colors::emerald_light()
                                        }
                                        Some(crate::backend::downloads::DownloadStatus::Failed) => {
                                            colors::rose()
                                        }
                                        Some(status) if status.is_active() => colors::accent(),
                                        _ => colors::white(),
                                    };
                                    let bg = if status
                                        == Some(crate::backend::downloads::DownloadStatus::Complete)
                                    {
                                        colors::emerald_tint()
                                    } else {
                                        gpui::rgba(0xFFFFFF12).into()
                                    };
                                    let border = match status {
                                        Some(status) if status.is_active() => colors::accent(),
                                        Some(crate::backend::downloads::DownloadStatus::Complete) => {
                                            colors::emerald_border()
                                        }
                                        _ => colors::border_medium(),
                                    };
                                    let hover_t =
                                        transitions::is_hover_animated("details-download-btn");
                                    let st = st_download.clone();
                                    let item_to_download = item.clone();
                                    row.child(
                                        div()
                                            .id("details-download-btn")
                                            .cursor(CursorStyle::PointingHand)
                                            .relative()
                                            .size(px(circle_sz))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_hover(|hovered, window, cx| {
                                                transitions::set_target(
                                                    "details-download-btn",
                                                    if *hovered { 1.0 } else { 0.0 },
                                                    175,
                                                    window,
                                                    cx,
                                                );
                                            })
                                            .on_click(move |_, _, cx| {
                                                st.update(cx, |s, cx| {
                                                    match (download_id.as_deref(), status) {
                                                        (
                                                            Some(_),
                                                            Some(crate::backend::downloads::DownloadStatus::Complete),
                                                        ) => s.select_nav_view("downloads", cx),
                                                        (Some(id), Some(status)) if status.is_active() => {
                                                            s.cancel_download(id, cx)
                                                        }
                                                        _ => s.start_download(item_to_download.clone(), cx),
                                                    }
                                                });
                                            })
                                            .child(hover_pill_layer(
                                                hover_t,
                                                2.0 * ui_scale,
                                                radii::pill(),
                                                lerp_hsla(bg, gpui::rgba(0xFFFFFF2A).into(), hover_t),
                                                lerp_hsla(border, colors::white(), hover_t),
                                                color,
                                                1.0,
                                            ))
                                            .child(
                                                if let Some(pct) = progress.filter(|_| {
                                                    status.is_some_and(
                                                        crate::backend::downloads::DownloadStatus::is_active,
                                                    )
                                                }) {
                                                    div()
                                                        .text_size(px(metrics.t(10.0)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::white())
                                                        .child(format!("{pct}%"))
                                                        .into_any_element()
                                                } else {
                                                    icon(
                                                        if status
                                                            == Some(crate::backend::downloads::DownloadStatus::Complete)
                                                        {
                                                            IconName::CheckCircle2
                                                        } else {
                                                            IconName::CloudDownload
                                                        },
                                                        (circle_sz * 0.42).clamp(17., 25.),
                                                        color,
                                                    )
                                                    .into_any_element()
                                                },
                                            ),
                                    )
                                })
                                // Media Info circle (only for playable video items like movies/episodes, not shows)
                                .when(show_media_info, |row| {
                                    row.child(circle_action_btn(
                                        "det-info-btn",
                                        circle_sz,
                                        ui_scale,
                                        IconName::Info,
                                        colors::white(),
                                        gpui::rgba(0xFFFFFF12).into(),
                                        colors::border_medium(),
                                        move |cx| {
                                            st_info.update(cx, |s, cx| {
                                                s.active_modal = Some(ActiveModal::MediaInfo(
                                                    item_info_id.clone(),
                                                    item_info_origin.clone(),
                                                ));
                                                cx.notify();
                                            });
                                        },
                                    ))
                                })
                                // Refresh Metadata circle
                                .when(show_admin, |row| row.child(circle_action_btn(
                                    "det-refresh-btn",
                                    circle_sz,
                                    ui_scale,
                                    IconName::RefreshCw,
                                    colors::white(),
                                    gpui::rgba(0xFFFFFF12).into(),
                                    colors::border_medium(),
                                    move |cx| {
                                        st_refresh.update(cx, |s, cx| {
                                            s.refresh_metadata_for(item_meta.clone(), cx);
                                        });
                                    },
                                )))
                                // 3-dots More button
                                .when(show_admin, |row| row.child(
                                    div()
                                        .relative()
                                        .when(state.details_more_menu_open, |d| {
                                            d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                        })
                                        .child(circle_action_btn(
                                            "det-more-btn",
                                            circle_sz,
                                            ui_scale,
                                            IconName::MoreVertical,
                                            colors::white(),
                                            gpui::rgba(0xFFFFFF12).into(),
                                            colors::border_medium(),
                                            move |cx| {
                                                st_more.update(cx, |s, cx| {
                                                    s.details_more_menu_open =
                                                        !s.details_more_menu_open;
                                                    cx.notify();
                                                });
                                            },
                                        ))
                                        .when(state.details_more_menu_open, |wrap| {
                                            let eid = admin_id.clone();
                                            let ename = item.title.clone();
                                            let etype = item.media_type.clone();
                                            let eid_m = admin_id.clone();
                                            let ename_m = item.title.clone();
                                            let etype_m = item.media_type.clone();
                                            let eid_i = admin_id.clone();
                                            let ename_i = item.title.clone();
                                            let etype_i = item.media_type.clone();
                                            let st_more_em = entity.clone();
                                            let st_more_id = entity.clone();
                                            let iid = admin_id.clone();
                                            let eorigin = admin_origin.clone();
                                            let eorigin_m = admin_origin.clone();
                                            let eorigin_i = admin_origin.clone();
                                            let iorigin = admin_origin.clone();
                                            let ritem = item.clone();
                                            wrap.child(
                                                gpui::deferred(
                                                    div()
                                                        .id("det-more-popover")
                                                        .occlude()
                                                        .absolute()
                                                        .top(px(circle_sz + metrics.s(6.)))
                                                        .left_0()
                                                        .w(px(214.))
                                                        .p(px(6.))
                                                        .rounded(radii::control())
                                                        .bg(ambient.popover_bg())
                                                        .border_1()
                                                        .border_color(ambient.popover_border())
                                                        .shadow_2xl()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.))
                                                        .child(more_menu_row(
                                                            "more-edit",
                                                            IconName::Image,
                                                            tr("Edit images"),
                                                            move |cx| {
                                                                st_more_edit.update(cx, |s, cx| {
                                                                    s.details_more_menu_open = false;
                                                                    s.active_modal =
                                                                        Some(ActiveModal::EditImages {
                                                                            item_id: eid.clone(),
                                                                            item_name: ename.clone(),
                                                                            item_type: etype.clone(),
                                                                            origin: eorigin.clone(),
                                                                        });
                                                                    cx.notify();
                                                                });
                                                            },
                                                        ))
                                                        .child(more_menu_row(
                                                            "more-edit-meta",
                                                            IconName::Edit3,
                                                            tr("Edit metadata"),
                                                            move |cx| {
                                                                st_more_em.update(cx, |s, cx| {
                                                                    s.details_more_menu_open = false;
                                                                    s.active_modal =
                                                                        Some(ActiveModal::EditMetadata {
                                                                            item_id: eid_m.clone(),
                                                                            item_name: ename_m.clone(),
                                                                            item_type: etype_m.clone(),
                                                                            initial_identify: false,
                                                                            origin: eorigin_m.clone(),
                                                                        });
                                                                    cx.notify();
                                                                });
                                                            },
                                                        ))
                                                        .child(more_menu_row(
                                                            "more-identify",
                                                            IconName::Search,
                                                            tr("Identify"),
                                                            move |cx| {
                                                                st_more_id.update(cx, |s, cx| {
                                                                    s.details_more_menu_open = false;
                                                                    s.active_modal =
                                                                        Some(ActiveModal::EditMetadata {
                                                                            item_id: eid_i.clone(),
                                                                            item_name: ename_i.clone(),
                                                                            item_type: etype_i.clone(),
                                                                            initial_identify: true,
                                                                            origin: eorigin_i.clone(),
                                                                        });
                                                                    cx.notify();
                                                                });
                                                            },
                                                        ))
                                                        .when(show_media_info, |menu| {
                                                            menu.child(more_menu_row(
                                                                "more-info",
                                                                IconName::Info,
                                                                tr("Media Info"),
                                                                move |cx| {
                                                                    st_more_info.update(cx, |s, cx| {
                                                                        s.details_more_menu_open =
                                                                            false;
                                                                        s.active_modal = Some(
                                                                            ActiveModal::MediaInfo(
                                                                                iid.clone(),
                                                                                iorigin.clone(),
                                                                            ),
                                                                        );
                                                                        cx.notify();
                                                                    });
                                                                },
                                                            ))
                                                        })
                                                        .child(more_menu_row(
                                                            "more-refresh",
                                                            IconName::RefreshCw,
                                                            tr("Refresh metadata"),
                                                            move |cx| {
                                                                st_more_ref.update(cx, |s, cx| {
                                                                    s.details_more_menu_open = false;
                                                                    s.refresh_metadata_for(
                                                                        ritem.clone(),
                                                                        cx,
                                                                    );
                                                                });
                                                            },
                                                        ))
                                                        .with_animation(
                                                            "det-more-fade",
                                                            Animation::new(Duration::from_millis(120))
                                                                .with_easing(gpui::ease_out_quint()),
                                                            |el, delta| el.opacity(0.15 + delta * 0.85),
                                                        ),
                                                )
                                                .with_priority(10),
                                            )
                                        }),
                                )),
                        )
                        // Tagline & Overview & Genre pills
                        .when_some(item.tagline.clone().filter(|t| !t.is_empty()), |col, tag| {
                            col.child(
                                div()
                                    .max_w(px(760.))
                                    .text_size(px(crate::ui::theme::ft(14.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::emerald_light())
                                    .child(tag),
                            )
                        })
                        .when(!item.overview.is_empty(), |col| {
                            col.child(
                                div()
                                    .max_w(px(780.))
                                    .text_size(px(metrics.t(14.)))
                                    .line_height(px(metrics.lh(22.)))
                                    .text_color(gpui::rgba(0xFFFFFFC8))
                                    .child(item.overview.clone()),
                            )
                        })
                        .when_some(credit_block, |col, block| col.child(block))
                        .when(!item.genres.is_empty(), |col| {
                            col.child(
                                div()
                                    .pt(px(2.))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .children(item.genres.iter().map(|g| {
                                        div()
                                            .px(px(12.))
                                            .py(px(4.))
                                            .rounded(radii::pill())
                                            .bg(gpui::rgba(0xFFFFFF10))
                                            .border_1()
                                            .border_color(gpui::rgba(0xFFFFFF1F))
                                            .text_size(px(crate::ui::theme::ft(11.)))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(gpui::rgba(0xFFFFFFBD))
                                            .child(g.clone())
                                    })),
                            )
                        }),
                ),
        )
        // LOWER BODY CONTAINER: starts at exact ambient.hero_base so zero seam occurs at hero edge
        .child(
            div()
                .w_full()
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(ambient.hero_base, 0.0),
                    linear_color_stop(ambient.page_deep, 1.0),
                ))
                .flex()
                .flex_col()
                .pb(px(64.))
                // VERSION / AUDIO / SUBTITLE TRACK PANEL
                .when(
            !sources.is_empty() || !ranked_audio.is_empty() || !sub_tracks.is_empty(),
            |col| {
                col.child(
                    div()
                        .px(px(pad_x))
                        .mt(px(8.))
                        .child(
                            div()
                                .p(px(22.))
                                .rounded(radii::details_card())
                                .bg(ambient.card_bg)
                                .border_1()
                                .border_color(colors::border_subtle())
                                .grid()
                                .grid_cols(3)
                                .gap(px(20.))
                                // Column 1: Video Versions
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::text_muted())
                                                .child(icon(IconName::FileVideo, 14., colors::text_muted()))
                                                .child(tr("VIDEO VERSIONS")),
                                        )
                                        .children(sources.iter().zip(version_labels).enumerate().map(|(idx, (src, label))| {
                                            let active = active_source
                                                .map(|a| std::ptr::eq(a, src))
                                                .unwrap_or(false);
                                            let sid = src.key();
                                            let st_src = entity.clone();
                                            track_select_row(
                                                SharedString::from(format!("vsrc-{idx}-{}", src.id)),
                                                label,
                                                None,
                                                active,
                                                move |cx| {
                                                    st_src.update(cx, |s, cx| {
                                                        s.selected_source = Some(sid.clone());
                                                        s.selected_audio_stream_index = None;
                                                        s.selected_subtitle_stream_index = None;
                                                        cx.notify();
                                                    });
                                                },
                                            )
                                        }))
                                        .when(sources.is_empty(), |c| {
                                            c.child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .text_color(colors::text_subtle())
                                                    .child(tr("Default Direct Stream")),
                                            )
                                        }),
                                )
                                // Column 2: Preferred Audio Track
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .text_size(px(crate::ui::theme::ft(12.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::text_muted())
                                                .child(icon(IconName::Volume2, 14., colors::text_muted()))
                                                .child(tr("PREFERRED AUDIO TRACK")),
                                        )
                                        .child(
                                            div()
                                                .id("det-aud-scroll")
                                                .max_h(px(230.))
                                                .overflow_y_scroll()
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.))
                                                .children(ranked_audio.iter().map(|rt| {
                                                    let idx = rt.track.index;
                                                    let active = active_audio_idx == Some(idx);
                                                    let st_aud = entity.clone();
                                                    let badge = if rt.is_original {
                                                        Some((tr("Native"), true))
                                                    } else if rt.is_dub {
                                                        Some((tr("Dub"), false))
                                                    } else {
                                                        None
                                                    };
                                                    let label = rt
                                                        .track
                                                        .display_title
                                                        .clone()
                                                        .filter(|s| !s.trim().is_empty())
                                                        .unwrap_or_else(|| rt.track.codec.to_uppercase());
                                                    track_select_row(
                                                        SharedString::from(format!("aud-{}", idx)),
                                                        label,
                                                        badge,
                                                        active,
                                                        move |cx| {
                                                            st_aud.update(cx, |s, cx| {
                                                                s.selected_audio_stream_index = Some(idx);
                                                                cx.notify();
                                                            });
                                                        },
                                                    )
                                                })),
                                        )
                                        .when(ranked_audio.is_empty(), |c| {
                                            c.child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .text_color(colors::text_subtle())
                                                    .child(tr("No audio track list")),
                                            )
                                        }),
                                )
                                // Column 3: Preferred Subtitles
                                .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .text_size(px(crate::ui::theme::ft(12.)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_muted())
                                            .child(icon(IconName::Subtitles, 14., colors::text_muted()))
                                            .child(tr("PREFERRED SUBTITLES")),
                                    )
                                    .child(
                                        div()
                                            .id("det-sub-scroll")
                                            .max_h(px(230.))
                                            .overflow_y_scroll()
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child({
                                                let active = active_sub_idx.is_none();
                                                let st_sub_off = entity.clone();
                                                track_select_row(
                                                    "sub-off".into(),
                                                    tr("Off / No Subtitles").to_string(),
                                                    None,
                                                    active,
                                                    move |cx| {
                                                        st_sub_off.update(cx, |s, cx| {
                                                            s.selected_subtitle_stream_index =
                                                                Some(None);
                                                            cx.notify();
                                                        });
                                                    },
                                                )
                                            })
                                            .children(sub_tracks.iter().map(|st_tr| {
                                                let idx = st_tr.index;
                                                let active = active_sub_idx == Some(idx);
                                                let st_sub = entity.clone();
                                                let badge = if st_tr.is_forced.unwrap_or(false) {
                                                    Some((tr("Forced"), false))
                                                } else {
                                                    None
                                                };
                                                let label = st_tr
                                                    .display_title
                                                    .clone()
                                                    .filter(|s| !s.trim().is_empty())
                                                    .unwrap_or_else(|| {
                                                        st_tr
                                                            .language
                                                            .clone()
                                                            .filter(|s| !s.trim().is_empty())
                                                            .unwrap_or_else(|| tr("Subtitles").into())
                                                    });
                                            track_select_row(
                                                SharedString::from(format!("sub-{}", idx)),
                                                label,
                                                badge,
                                                active,
                                                move |cx| {
                                                    st_sub.update(cx, |s, cx| {
                                                        s.selected_subtitle_stream_index =
                                                            Some(Some(idx));
                                                        cx.notify();
                                                    });
                                                },
                                            )
                                        })),
                                    ),
                                ),
                        ),
                )
            },
        )
        // OPTION C: COMPACT SEASON PILLS / AUTO DROPDOWN + EPISODE FILTER CONTROLS
        .when(
            !state.details_seasons.is_empty()
                || !state.details_episodes.is_empty()
                || state.details_episodes_loading,
            |col| {
                let ui_scale = metrics.scale;
                let use_dropdown =
                    should_use_season_dropdown(&state.details_seasons, usable_w, ui_scale);
                let active_season = state
                    .selected_season_id
                    .as_deref()
                    .and_then(|sid| state.details_seasons.iter().find(|s| s.key() == sid))
                    .or_else(|| state.details_seasons.first());
                let unwatched_total = state
                    .details_episodes
                    .iter()
                    .filter(|ep| !ep.is_played.unwrap_or(false))
                    .count();

                col.child(
                    div()
                        .px(px(pad_x))
                        .mt(px(metrics.s(26.0)))
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(metrics.s(12.0)))
                        // Left: Season Pills (default), Automatic Dropdown, or Poster Mode Heading
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(metrics.s(220.0)))
                                .flex()
                                .items_center()
                                .when(!state.details_seasons.is_empty(), |left| {
                                    if state.details_show_season_posters {
                                        let active_label = active_season
                                            .map(|s| s.name.clone())
                                            .unwrap_or_default();
                                        left.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(10.0)))
                                                .child(
                                                    div()
                                                        .text_size(px(metrics.t(13.0)))
                                                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child(trf(
                                                            "SEASONS ({})",
                                                            &[&state.details_seasons.len()],
                                                        )),
                                                )
                                                .when(!active_label.is_empty(), |b| {
                                                    b.child(
                                                        div()
                                                            .px(px(metrics.s(9.0)))
                                                            .h(px(metrics.s(22.0)))
                                                            .rounded(px(999.))
                                                            .bg(colors::ink_alpha(0.08))
                                                            .border_1()
                                                            .border_color(colors::ink_alpha(0.14))
                                                            .flex()
                                                            .items_center()
                                                            .text_size(px(metrics.t(11.0)))
                                                            .font_weight(
                                                                gpui::FontWeight::SEMIBOLD,
                                                            )
                                                            .text_color(colors::text_primary())
                                                            .child(active_label),
                                                    )
                                                }),
                                        )
                                    } else if use_dropdown {
                                        let trigger_label = active_season
                                            .map(|s| match s.episode_count {
                                                Some(c) if c > 0 => format!("{} ({c})", s.name),
                                                _ => s.name.clone(),
                                            })
                                            .unwrap_or_else(|| tr("Select Season").to_string());
                                        let st_trig = entity.clone();
                                        let dropdown_open = state.details_season_dropdown_open;
                                        left.child(
                                            div()
                                                .relative()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .id("det-season-dropdown-trigger")
                                                        .cursor_pointer()
                                                        .min_h(px(metrics.s(28.0)))
                                                        .px(px(metrics.s(12.0)))
                                                        .py(px(metrics.s(3.0)))
                                                        .rounded(px(999.))
                                                        .bg(colors::ink_alpha(
                                                            if dropdown_open { 0.14 } else { 0.08 },
                                                        ))
                                                        .border_1()
                                                        .border_color(colors::ink_alpha(
                                                            if dropdown_open { 0.32 } else { 0.14 },
                                                        ))
                                                        .hover(|st| {
                                                            st.bg(colors::ink_alpha(0.14))
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(metrics.s(8.0)))
                                                        .on_mouse_down(
                                                            gpui::MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(move |_, _, cx| {
                                                            st_trig.update(cx, |s, cx| {
                                                                s.details_season_dropdown_open =
                                                                    !s.details_season_dropdown_open;
                                                                cx.notify();
                                                            });
                                                        })
                                                        .child(
                                                            div()
                                                                .text_size(px(metrics.t(11.5)))
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .text_color(colors::text_primary())
                                                                .child(trigger_label),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(metrics.t(10.5)))
                                                                .text_color(colors::text_muted())
                                                                .child(trf(
                                                                    "· {} seasons",
                                                                    &[&state.details_seasons.len()],
                                                                )),
                                                        )
                                                        .child(crate::ui::icons::icon(
                                                            crate::ui::icons::IconName::ChevronDown,
                                                            metrics.s(12.0),
                                                            colors::text_muted(),
                                                        )),
                                                )
                                                .when(dropdown_open, |wrap| {
                                                    wrap.child(
                                                        gpui::deferred(
                                                            div()
                                                                .id("det-season-dropdown-menu")
                                                                .occlude()
                                                                .absolute()
                                                                .top(px(metrics.s(34.0)))
                                                                .left_0()
                                                                .w(px(metrics.s(264.0)))
                                                                .max_h(px(metrics.s(290.0)))
                                                                .overflow_y_scroll()
                                                                .p(px(metrics.s(6.0)))
                                                                .rounded(px(metrics.s(12.0)))
                                                                .bg(ambient.popover_bg())
                                                                .border_1()
                                                                .border_color(ambient.popover_border())
                                                                .shadow_lg()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(metrics.s(2.0)))
                                                                .on_mouse_down(
                                                                    gpui::MouseButton::Left,
                                                                    |_, _, cx| cx.stop_propagation(),
                                                                )
                                                                .children(
                                                                    state.details_seasons.iter().map(
                                                                        |season| {
                                                                            let sid = season.key();
                                                                            let is_sel = state
                                                                                .selected_season_id
                                                                                .as_deref()
                                                                                == Some(sid.as_str())
                                                                                || (state
                                                                                    .selected_season_id
                                                                                    .is_none()
                                                                                    && active_season
                                                                                        .map(|a| {
                                                                                            a.key() == season.key()
                                                                                        })
                                                                                        .unwrap_or(false));
                                                                            let st_pick =
                                                                                entity.clone();
                                                                            div()
                                                                                .id(gpui::SharedString::from(format!(
                                                                                    "det-season-opt-{}",
                                                                                    sid
                                                                                )))
                                                                                .cursor_pointer()
                                                                                .min_h(px(metrics.s(30.0)))
                                                                                .px(px(metrics.s(10.0)))
                                                                                .py(px(metrics.s(4.0)))
                                                                                .rounded(px(metrics.s(7.0)))
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_between()
                                                                                .gap(px(metrics.s(8.0)))
                                                                                .bg(if is_sel {
                                                                                    colors::ink_alpha(0.14)
                                                                                } else {
                                                                                    colors::ink_alpha(0.0)
                                                                                })
                                                                                .hover(|st| {
                                                                                    st.bg(colors::ink_alpha(0.10))
                                                                                })
                                                                                .on_click(move |_, _, cx| {
                                                                                    st_pick.update(cx, |s, cx| {
                                                                                        s.details_season_dropdown_open = false;
                                                                                        let show_id = s
                                                                                            .selected_media_for_details
                                                                                            .as_ref()
                                                                                            .map(|m| m.id.clone())
                                                                                            .unwrap_or_default();
                                                                                        s.select_season(show_id, sid.clone(), cx);
                                                                                    });
                                                                                })
                                                                                .child(
                                                                                    div()
                                                                                        .flex_1()
                                                                                        .min_w_0()
                                                                                        .truncate()
                                                                                        .text_size(px(metrics.t(11.5)))
                                                                                        .font_weight(if is_sel {
                                                                                            gpui::FontWeight::BOLD
                                                                                        } else {
                                                                                            gpui::FontWeight::MEDIUM
                                                                                        })
                                                                                        .text_color(if is_sel {
                                                                                            colors::text_primary()
                                                                                        } else {
                                                                                            colors::ink_alpha(0.85)
                                                                                        })
                                                                                        .child(ellipsis(season.name.clone())),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .gap(px(metrics.s(6.0)))
                                                                                        .when_some(season.episode_count, |r, cnt| {
                                                                                            r.child(
                                                                                                div()
                                                                                                    .text_size(px(metrics.t(10.5)))
                                                                                                    .text_color(colors::text_subtle())
                                                                                                    .child(format!("{cnt}")),
                                                                                            )
                                                                                        })
                                                                                        .when(is_sel, |r| {
                                                                                            r.child(crate::ui::icons::icon(
                                                                                                crate::ui::icons::IconName::Check,
                                                                                                metrics.s(11.5),
                                                                                                colors::text_primary(),
                                                                                            ))
                                                                                        }),
                                                                                )
                                                                        },
                                                                    ),
                                                                ),
                                                        )
                                                        .with_priority(10),
                                                    )
                                                }),
                                        )
                                    } else {
                                        left.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(metrics.s(6.0)))
                                                .children(state.details_seasons.iter().map(|season| {
                                                    let sid = season.key();
                                                    let is_sel = state.selected_season_id.as_deref()
                                                        == Some(sid.as_str())
                                                        || (state.selected_season_id.is_none()
                                                            && active_season
                                                                .map(|a| a.key() == season.key())
                                                                .unwrap_or(false));
                                                    let is_played =
                                                        season.is_played.unwrap_or(false);
                                                    let st_pill = entity.clone();

                                                    div()
                                                        .id(gpui::SharedString::from(format!(
                                                            "det-season-pill-{}",
                                                            sid
                                                        )))
                                                        .cursor_pointer()
                                                        .h(px(metrics.s(26.0)))
                                                        .px(px(metrics.s(10.0)))
                                                        .rounded(px(999.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(metrics.s(5.0)))
                                                        .bg(if is_sel {
                                                            colors::accent()
                                                        } else {
                                                            colors::ink_alpha(0.055)
                                                        })
                                                        .border_1()
                                                        .border_color(if is_sel {
                                                            colors::accent()
                                                        } else {
                                                            colors::ink_alpha(0.12)
                                                        })
                                                        .hover(|st| {
                                                            if is_sel {
                                                                st.bg(colors::accent())
                                                            } else {
                                                                st.bg(colors::ink_alpha(0.11))
                                                            }
                                                        })
                                                        .on_click(move |_, _, cx| {
                                                            st_pill.update(cx, |s, cx| {
                                                                let show_id = s
                                                                    .selected_media_for_details
                                                                    .as_ref()
                                                                    .map(|m| m.id.clone())
                                                                    .unwrap_or_default();
                                                                s.select_season(show_id, sid.clone(), cx);
                                                            });
                                                        })
                                                        .when(is_played, |p| {
                                                            p.child(crate::ui::icons::icon(
                                                                crate::ui::icons::IconName::Check,
                                                                metrics.s(10.0),
                                                                if is_sel {
                                                                    colors::on_accent()
                                                                } else {
                                                                    colors::ink_alpha(0.65)
                                                                },
                                                            ))
                                                        })
                                                        .child(
                                                            div()
                                                                .text_size(px(metrics.t(11.0)))
                                                                .font_weight(if is_sel {
                                                                    gpui::FontWeight::BOLD
                                                                } else {
                                                                    gpui::FontWeight::SEMIBOLD
                                                                })
                                                                .text_color(if is_sel {
                                                                    colors::on_accent()
                                                                } else {
                                                                    colors::ink_alpha(0.86)
                                                                })
                                                                .child(season.name.clone()),
                                                        )
                                                        .when_some(
                                                            season.episode_count.filter(|&c| c > 0),
                                                            |p, cnt| {
                                                                p.child(
                                                                    div()
                                                                        .text_size(px(metrics.t(10.0)))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(if is_sel {
                                                                            with_alpha(
                                                                                colors::on_accent(),
                                                                                0.7,
                                                                            )
                                                                        } else {
                                                                            colors::text_subtle()
                                                                        })
                                                                        .child(format!("{cnt}")),
                                                                )
                                                            },
                                                        )
                                                })),
                                        )
                                    }
                                }),
                        )
                        // Right: Find Episode Input, Unwatched Filter Pill, and Toggleable Posters Pill
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(metrics.s(8.0)))
                                .flex_shrink_0()
                                .when(!state.details_episodes.is_empty(), |right| {
                                    let has_query = !state.details_episode_search.is_empty();
                                    let ep_inp_clear = episode_search_input.clone();
                                    let st_clear = entity.clone();
                                    let unwatched_on = state.details_episodes_unwatched_only;
                                    let st_unwatched = entity.clone();
                                    let mut active_downloads = 0;
                                    let mut completed_downloads = 0;
                                    for episode in &state.details_episodes {
                                        if let Some(download) = state.download_for_item(episode) {
                                            if download.status.is_active() {
                                                active_downloads += 1;
                                            } else if download.status
                                                == crate::backend::downloads::DownloadStatus::Complete
                                            {
                                                completed_downloads += 1;
                                            }
                                        }
                                    }
                                    let total_episodes = state.details_episodes.len();
                                    let all_downloaded = completed_downloads == total_episodes;
                                    let season_items = state.details_episodes.clone();
                                    let st_season_download = entity.clone();

                                    right
                                        .child({
                                            let (label, color, background, border, download_icon) =
                                                if all_downloaded {
                                                    (
                                                        tr("Season Downloaded"),
                                                        colors::emerald_light(),
                                                        colors::emerald_tint(),
                                                        colors::emerald_border(),
                                                        IconName::CheckCircle2,
                                                    )
                                                } else if active_downloads > 0 {
                                                    (
                                                        tr("Cancel Season Download"),
                                                        colors::on_accent(),
                                                        colors::accent(),
                                                        colors::accent(),
                                                        IconName::CloudDownload,
                                                    )
                                                } else {
                                                    (
                                                        tr("Download Season"),
                                                        colors::text_primary(),
                                                        colors::ink_alpha(0.055),
                                                        colors::ink_alpha(0.12),
                                                        IconName::CloudDownload,
                                                    )
                                                };
                                            div()
                                                .id("det-season-download-toggle")
                                                .cursor_pointer()
                                                .h(px(metrics.s(28.0)))
                                                .px(px(metrics.s(10.0)))
                                                .rounded(px(999.))
                                                .bg(background)
                                                .border_1()
                                                .border_color(border)
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(5.0)))
                                                .on_click(move |_, _, cx| {
                                                    st_season_download.update(cx, |s, cx| {
                                                        s.toggle_season_downloads(&season_items, cx);
                                                    });
                                                })
                                                .child(crate::ui::icons::icon(
                                                    download_icon,
                                                    metrics.s(12.0),
                                                    color,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(metrics.t(11.0)))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(color)
                                                        .child(label),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(metrics.t(10.0)))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(color)
                                                        .child(format!(
                                                            "{completed_downloads}/{total_episodes}"
                                                        )),
                                                )
                                        })
                                        .child(
                                            div()
                                                .id("det-ep-search-box")
                                                .w(px(metrics.s(184.0)))
                                                .h(px(metrics.s(28.0)))
                                                .px(px(metrics.s(10.0)))
                                                .rounded(px(999.))
                                                .bg(colors::ink_alpha(0.055))
                                                .border_1()
                                                .border_color(colors::ink_alpha(
                                                    if has_query { 0.28 } else { 0.12 },
                                                ))
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(6.0)))
                                                .child(crate::ui::icons::icon(
                                                    crate::ui::icons::IconName::Search,
                                                    metrics.s(12.0),
                                                    colors::text_subtle(),
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .h_full()
                                                        .flex()
                                                        .items_center()
                                                        .child(episode_search_input.clone()),
                                                )
                                                .when(has_query, |box_div| {
                                                    box_div.child(
                                                        div()
                                                            .id("det-ep-search-clear")
                                                            .cursor_pointer()
                                                            .p(px(metrics.s(2.0)))
                                                            .rounded(px(999.))
                                                            .hover(|st| {
                                                                st.bg(colors::ink_alpha(0.12))
                                                            })
                                                            .on_click(move |_, _, cx| {
                                                                ep_inp_clear.update(cx, |inp, cx| {
                                                                    inp.perform_clear(cx);
                                                                });
                                                                st_clear.update(cx, |s, cx| {
                                                                    s.details_episode_search.clear();
                                                                    s.details_episode_chunk = CrustyFinState::default_episode_chunk(&s.details_episodes);
                                                                    cx.notify();
                                                                });
                                                            })
                                                            .child(crate::ui::icons::icon(
                                                                crate::ui::icons::IconName::X,
                                                                metrics.s(11.0),
                                                                colors::text_muted(),
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("det-ep-unwatched-toggle")
                                                .cursor_pointer()
                                                .h(px(metrics.s(28.0)))
                                                .px(px(metrics.s(10.0)))
                                                .rounded(px(999.))
                                                .bg(if unwatched_on {
                                                    colors::accent()
                                                } else {
                                                    colors::ink_alpha(0.055)
                                                })
                                                .border_1()
                                                .border_color(if unwatched_on {
                                                    colors::accent()
                                                } else {
                                                    colors::ink_alpha(0.12)
                                                })
                                                .hover(|st| {
                                                    if unwatched_on {
                                                        st.bg(colors::accent())
                                                    } else {
                                                        st.bg(colors::ink_alpha(0.11))
                                                    }
                                                })
                                                .flex()
                                                .items_center()
                                                .gap(px(metrics.s(5.0)))
                                                .on_click(move |_, _, cx| {
                                                    st_unwatched.update(cx, |s, cx| {
                                                        s.details_episodes_unwatched_only =
                                                            !s.details_episodes_unwatched_only;
                                                        s.details_episode_chunk = Some(0);
                                                        cx.notify();
                                                    });
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(metrics.t(11.0)))
                                                        .font_weight(if unwatched_on {
                                                            gpui::FontWeight::BOLD
                                                        } else {
                                                            gpui::FontWeight::SEMIBOLD
                                                        })
                                                        .text_color(if unwatched_on {
                                                            colors::on_accent()
                                                        } else {
                                                            colors::ink_alpha(0.85)
                                                        })
                                                        .child(if unwatched_total > 0 {
                                                            trf("Unwatched ({})", &[&unwatched_total])
                                                        } else {
                                                            tr("Unwatched").to_string()
                                                        }),
                                                ),
                                        )
                                })
                                .when(!state.details_seasons.is_empty(), |right| {
                                    let posters_on = state.details_show_season_posters;
                                    let st_posters = entity.clone();
                                    right.child(
                                        div()
                                            .id("det-season-posters-toggle")
                                            .cursor_pointer()
                                            .h(px(metrics.s(28.0)))
                                            .px(px(metrics.s(10.0)))
                                            .rounded(px(999.))
                                            .bg(if posters_on {
                                                colors::accent()
                                            } else {
                                                colors::ink_alpha(0.055)
                                            })
                                            .border_1()
                                            .border_color(if posters_on {
                                                colors::accent()
                                            } else {
                                                colors::ink_alpha(0.12)
                                            })
                                            .hover(|st| {
                                                if posters_on {
                                                    st.bg(colors::accent())
                                                } else {
                                                    st.bg(colors::ink_alpha(0.11))
                                                }
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(metrics.s(5.0)))
                                            .on_click(move |_, _, cx| {
                                                st_posters.update(cx, |s, cx| {
                                                    s.details_show_season_posters =
                                                        !s.details_show_season_posters;
                                                    s.details_season_dropdown_open = false;
                                                    cx.notify();
                                                });
                                            })
                                            .child(crate::ui::icons::icon(
                                                crate::ui::icons::IconName::Image,
                                                metrics.s(12.0),
                                                if posters_on {
                                                    colors::on_accent()
                                                } else {
                                                    colors::text_muted()
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(11.0)))
                                                    .font_weight(if posters_on {
                                                        gpui::FontWeight::BOLD
                                                    } else {
                                                        gpui::FontWeight::SEMIBOLD
                                                    })
                                                    .text_color(if posters_on {
                                                        colors::on_accent()
                                                    } else {
                                                        colors::ink_alpha(0.85)
                                                    })
                                                    .child(tr("Posters")),
                                            ),
                                    )
                                }),
                        ),
                )
            },
        )
        // TOGGLEABLE COMPACT SEASON POSTERS GRID (shown when "Posters" toggle is active)
        .when(
            state.details_show_season_posters && !state.details_seasons.is_empty(),
            |col| {
                col.child(
                    div()
                        .px(px(pad_x))
                        .mt(px(metrics.s(14.0)))
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(12.0)))
                        .child(
                            div()
                                .grid()
                                .grid_cols(cols_seasons)
                                .gap(px(metrics.s(12.0)))
                                .children(state.details_seasons.iter().map(|season| {
                                let selected = state
                                    .selected_season_id
                                    .as_deref()
                                    .map(|s| s == season.key())
                                    .unwrap_or(false);
                                let sid = season.key();
                                let ser_id = item.id.clone();
                                let sname = season.name.clone();
                                let is_s_played = season.is_played.unwrap_or(false);
                                let st_sel = entity.clone();
                                let st_ctx_s = entity.clone();
                                let st_edit_s = entity.clone();
                                let st_em_s = entity.clone();
                                let st_id_s = entity.clone();
                                let season_ctx_item = season_to_media_item(season, item);

                                let season_card_id = format!("season-card-{}", sid);
                                let season_hover_key = season_card_id.clone();
                                let season_hover_t = transitions::is_hover_animated(&season_card_id);
                                let season_grow = lerp_f32(0.0, 3.5 * ui_scale, season_hover_t);
                                let border_col = lerp_hsla(
                                    if selected {
                                        colors::accent()
                                    } else {
                                        colors::border_faint()
                                    },
                                    colors::accent(),
                                    season_hover_t,
                                );

                                div()
                                    .id(SharedString::from(season_card_id))
                                    .cursor(CursorStyle::PointingHand)
                                    .flex()
                                    .flex_col()
                                    .gap(px(10. * ui_scale))
                                    .on_hover(move |hovered, window, cx| {
                                        transitions::set_target(
                                            &season_hover_key,
                                            if *hovered { 1.0 } else { 0.0 },
                                            175,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(move |_, _, cx| {
                                        st_sel.update(cx, |s, cx| {
                                            s.select_season_and_scroll(ser_id.clone(), sid.clone(), cx);
                                        });
                                    })
                                    .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                        cx.stop_propagation();
                                        let pos = ev.position;
                                        st_ctx_s.update(cx, |s, cx| {
                                            s.context_menu = Some(ContextMenuState {
                                                item: season_ctx_item.clone(),
                                                position: pos,
                                            });
                                            cx.notify();
                                        });
                                    })
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(season_h))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top(px(-season_grow))
                                                    .bottom(px(-season_grow))
                                                    .left(px(-season_grow))
                                                    .right(px(-season_grow))
                                                    .rounded(radii::media_card())
                                                    .bg(ambient.card_placeholder)
                                                    .shadow(hover_glow(
                                                        colors::hover_glow(),
                                                        season_hover_t,
                                                        1.0,
                                                    ))
                                                    .child(
                                                        div()
                                                            .relative()
                                                            .size_full()
                                                            .rounded(radii::media_card())
                                                            .overflow_hidden()
                                                            .child(
                                                                cover_img(
                                                                    SharedString::from(format!("season-img-{}", season.key())),
                                                                    season.poster_url.clone().unwrap_or_default(),
                                                                )
                                                                .rounded(radii::media_card()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .inset_0()
                                                                    .rounded(radii::media_card())
                                                                    .when(selected, |d| {
                                                                        d.border_2().border_color(colors::accent())
                                                                    })
                                                                    .when(!selected, |d| {
                                                                        d.border_1().border_color(border_col)
                                                                    }),
                                                            )
                                                            .when(selected, |d| {
                                                                d.child(
                                                                    div()
                                                                        .absolute()
                                                                        .top(px(10.))
                                                                        .left(px(10.))
                                                                        .px(px(9.))
                                                                        .py(px(3.))
                                                                        .rounded(radii::pill())
                                                                        .bg(colors::accent())
                                                                        .text_size(px(crate::ui::theme::ft(10.)))
                                                                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                                        .text_color(colors::on_accent())
                                                                        .child(tr("Selected")),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(10.))
                                                                    .right(px(10.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.))
                                                                    .when(state.is_admin_for(season.origin_server_id.as_deref()) == Some(true), |d| d.child({
                                                                        let sid2 = season.id.clone();
                                                                        let sid2_origin = season.origin_server_id.clone();
                                                                        let sname2 = sname.clone();
                                                                        mini_badge_btn(
                                                                            format!("s-ed-{}", sid2),
                                                                            26.0 * ui_scale,
                                                                            IconName::Image,
                                                                            11.0 * ui_scale,
                                                                            colors::white(),
                                                                            gpui::rgba(0x00000090).into(),
                                                                            colors::border_medium(),
                                                                            colors::white(),
                                                                            move |cx| {
                                                                                st_edit_s.update(cx, |s, cx| {
                                                                                    s.active_modal = Some(
                                                                                        ActiveModal::EditImages {
                                                                                            item_id: sid2.clone(),
                                                                                            item_name: sname2.clone(),
                                                                                            item_type: Some("Season".into()),
                                                                                            origin: sid2_origin.clone(),
                                                                                        },
                                                                                    );
                                                                                    cx.notify();
                                                                                });
                                                                            },
                                                                        )
                                                                    }))
                                                                    .when(state.is_admin_for(season.origin_server_id.as_deref()) == Some(true), |d| d.child({
                                                                        let sid_m = season.id.clone();
                                                                        let sid_m_origin = season.origin_server_id.clone();
                                                                        let sname_m = sname.clone();
                                                                        mini_badge_btn(
                                                                            format!("s-em-{}", sid_m),
                                                                            26.0 * ui_scale,
                                                                            IconName::Edit3,
                                                                            11.0 * ui_scale,
                                                                            colors::white(),
                                                                            gpui::rgba(0x00000090).into(),
                                                                            colors::border_medium(),
                                                                            colors::white(),
                                                                            move |cx| {
                                                                                st_em_s.update(cx, |s, cx| {
                                                                                    s.active_modal = Some(
                                                                                        ActiveModal::EditMetadata {
                                                                                            item_id: sid_m.clone(),
                                                                                            item_name: sname_m.clone(),
                                                                                            item_type: Some("Season".into()),
                                                                                            initial_identify: false,
                                                                                            origin: sid_m_origin.clone(),
                                                                                        },
                                                                                    );
                                                                                    cx.notify();
                                                                                });
                                                                            },
                                                                        )
                                                                    }))
                                                                    .when(state.is_admin_for(season.origin_server_id.as_deref()) == Some(true), |d| d.child({
                                                                        let sid_i = season.id.clone();
                                                                        let sid_i_origin = season.origin_server_id.clone();
                                                                        let sname_i = sname.clone();
                                                                        mini_badge_btn(
                                                                            format!("s-id-{}", sid_i),
                                                                            26.0 * ui_scale,
                                                                            IconName::Search,
                                                                            11.0 * ui_scale,
                                                                            colors::white(),
                                                                            gpui::rgba(0x00000090).into(),
                                                                            colors::border_medium(),
                                                                            colors::white(),
                                                                            move |cx| {
                                                                                st_id_s.update(cx, |s, cx| {
                                                                                    s.active_modal = Some(
                                                                                        ActiveModal::EditMetadata {
                                                                                            item_id: sid_i.clone(),
                                                                                            item_name: sname_i.clone(),
                                                                                            item_type: Some("Season".into()),
                                                                                            initial_identify: true,
                                                                                            origin: sid_i_origin.clone(),
                                                                                        },
                                                                                    );
                                                                                    cx.notify();
                                                                                });
                                                                            },
                                                                        )
                                                                    }))
                                                                    .when(is_s_played, |d| {
                                                                        d.child(
                                                                            div()
                                                                                .size(px(26. * ui_scale))
                                                                                .rounded(radii::pill())
                                                                                .bg(colors::emerald_tint())
                                                                                .border_1()
                                                                                .border_color(colors::emerald_border())
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(icon(IconName::Check, 12. * ui_scale, colors::emerald_light())),
                                                                        )
                                                                    }),
                                                            ),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(card_title_px))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(lerp_hsla(
                                                colors::text_secondary(),
                                                colors::text_primary(),
                                                if selected { 1.0 } else { season_hover_t },
                                            ))
                                            .truncate()
                                            .child(ellipsis(sname)),
                                    )
                            })),
                    ),
            )
        })
        // EPISODES GRID (with Jump List 1-12, 13-24, ... + Search & Unwatched Filter)
        .when(!state.details_episodes.is_empty() || state.details_episodes_loading, |col| {
            let total_episodes = state.details_episodes.len();
            let filtered_episodes: Vec<&crate::backend::models::MediaItem> = state
                .details_episodes
                .iter()
                .filter(|ep| {
                    (!state.details_episodes_unwatched_only || !ep.is_played.unwrap_or(false))
                        && episode_matches_query(ep, &state.details_episode_search)
                })
                .collect();
            let search_active = !state.details_episode_search.trim().is_empty();
            let chunk_ranges = if !search_active && filtered_episodes.len() > EPISODE_CHUNK_SIZE {
                episode_chunk_ranges(filtered_episodes.len(), EPISODE_CHUNK_SIZE)
            } else {
                Vec::new()
            };
            let effective_chunk = if chunk_ranges.is_empty() {
                None
            } else {
                state
                    .details_episode_chunk
                    .filter(|&idx| idx < chunk_ranges.len())
            };
            let visible_episodes: Vec<&crate::backend::models::MediaItem> =
                if let Some(chunk_idx) = effective_chunk {
                    let start = chunk_idx * EPISODE_CHUNK_SIZE;
                    let end = (start + EPISODE_CHUNK_SIZE).min(filtered_episodes.len());
                    filtered_episodes[start..end].to_vec()
                } else {
                    filtered_episodes.clone()
                };
            let next_up_ep: Option<&crate::backend::models::MediaItem> = state
                .details_episodes
                .iter()
                .find(|ep| {
                    ep.playback_position_seconds.unwrap_or(0) > 0 && !ep.is_played.unwrap_or(false)
                })
                .or_else(|| {
                    state
                        .details_episodes
                        .iter()
                        .find(|ep| !ep.is_played.unwrap_or(false))
                });
            let active_season_name = state
                .selected_season_id
                .as_deref()
                .and_then(|sid| state.details_seasons.iter().find(|s| s.key() == sid))
                .or_else(|| state.details_seasons.first())
                .map(|s| s.name.clone());
            let show_filtered_empty =
                !state.details_episodes.is_empty() && visible_episodes.is_empty();
            let has_episodes = !visible_episodes.is_empty();
            let ep_inp_reset = episode_search_input.clone();
            let st_reset = entity.clone();

            col.child(
                div()
                    .px(px(pad_x))
                    .mt(px(metrics.s(22.0)))
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(12.0)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(metrics.s(10.0)))
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(metrics.s(10.0)))
                                    .child(
                                        div()
                                            .text_size(px(sec_title_px))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_primary())
                                            .child(tr("Episodes")),
                                    )
                                    .when_some(active_season_name, |row, sname| {
                                        row.child(
                                            div()
                                                .text_size(px(metrics.t(12.5)))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(colors::text_muted())
                                                .child(if filtered_episodes.len() != total_episodes {
                                                    trf(
                                                        "{} · {} of {}",
                                                        &[&sname, &filtered_episodes.len(), &total_episodes],
                                                    )
                                                } else if total_episodes > 0 {
                                                    format!("{sname} · {total_episodes}")
                                                } else {
                                                    sname
                                                }),
                                        )
                                    }),
                            )
                            .when_some(next_up_ep.cloned(), |row, ep| {
                                let in_progress = ep.playback_position_seconds.unwrap_or(0) > 0;
                                let label = match ep.episode_number {
                                    Some(n) if in_progress => trf("Continue E{}", &[&format!("{n:02}")]),
                                    Some(n) => trf("Next Up: E{}", &[&format!("{n:02}")]),
                                    None if in_progress => tr("Continue Episode").to_string(),
                                    None => tr("Next Episode").to_string(),
                                };
                                let st_next = entity.clone();
                                row.child(
                                    div()
                                        .id("det-ep-next-up")
                                        .cursor_pointer()
                                        .h(px(metrics.s(26.0)))
                                        .px(px(metrics.s(11.0)))
                                        .rounded(px(999.))
                                        .bg(colors::pill_surface())
                                        .border_1()
                                        .border_color(colors::border_subtle())
                                        .hover(|st| st.bg(colors::pill_hover()))
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(6.0)))
                                        .on_click(move |_, _, cx| {
                                            st_next.update(cx, |s, cx| {
                                                s.play_item(
                                                    ep.clone(),
                                                    None,
                                                    None,
                                                    None,
                                                    true,
                                                    cx,
                                                );
                                            });
                                        })
                                        .child(crate::ui::icons::icon(
                                            crate::ui::icons::IconName::PlayFilled,
                                            metrics.s(10.0),
                                            colors::text_primary(),
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(metrics.t(11.0)))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(colors::text_primary())
                                                .child(label),
                                        ),
                                )
                            }),
                    )
                    // Jump List (1-12, 13-24, ...) when season/filtered list exceeds 12 episodes
                    .when(!chunk_ranges.is_empty(), |wrap| {
                        let st_all = entity.clone();
                        let all_active = effective_chunk.is_none();
                        wrap.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(metrics.s(6.0)))
                                .child(
                                    div()
                                        .text_size(px(metrics.t(10.0)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::text_subtle())
                                        .mr(px(metrics.s(2.0)))
                                        .child(tr("JUMP")),
                                )
                                .child(
                                    div()
                                        .id("det-ep-chunk-all")
                                        .cursor_pointer()
                                        .h(px(metrics.s(22.0)))
                                        .px(px(metrics.s(9.0)))
                                        .rounded(px(999.))
                                        .bg(if all_active {
                                            colors::accent()
                                        } else {
                                            colors::ink_alpha(0.055)
                                        })
                                        .border_1()
                                        .border_color(if all_active {
                                            colors::accent()
                                        } else {
                                            colors::ink_alpha(0.12)
                                        })
                                        .hover(|st| {
                                            if all_active {
                                                st.bg(colors::accent())
                                            } else {
                                                st.bg(colors::ink_alpha(0.11))
                                            }
                                        })
                                        .flex()
                                        .items_center()
                                        .on_click(move |_, _, cx| {
                                            st_all.update(cx, |s, cx| {
                                                s.details_episode_chunk = None;
                                                cx.notify();
                                            });
                                        })
                                        .child(
                                            div()
                                                .text_size(px(metrics.t(10.5)))
                                                .font_weight(if all_active {
                                                    gpui::FontWeight::BOLD
                                                } else {
                                                    gpui::FontWeight::MEDIUM
                                                })
                                                .text_color(if all_active {
                                                    colors::on_accent()
                                                } else {
                                                    colors::ink_alpha(0.8)
                                                })
                                                .child(tr("All")),
                                        ),
                                )
                                .children(chunk_ranges.iter().enumerate().map(
                                    |(idx, (start_ep, end_ep))| {
                                        let is_active = effective_chunk == Some(idx);
                                        let st_chunk = entity.clone();
                                        div()
                                            .id(gpui::SharedString::from(format!(
                                                "det-ep-chunk-{idx}"
                                            )))
                                            .cursor_pointer()
                                            .h(px(metrics.s(22.0)))
                                            .px(px(metrics.s(9.0)))
                                            .rounded(px(999.))
                                            .bg(if is_active {
                                                colors::accent()
                                            } else {
                                                colors::ink_alpha(0.055)
                                            })
                                            .border_1()
                                            .border_color(if is_active {
                                                colors::accent()
                                            } else {
                                                colors::ink_alpha(0.12)
                                            })
                                            .hover(|st| {
                                                if is_active {
                                                    st.bg(colors::accent())
                                                } else {
                                                    st.bg(colors::ink_alpha(0.11))
                                                }
                                            })
                                            .flex()
                                            .items_center()
                                            .on_click(move |_, _, cx| {
                                                st_chunk.update(cx, |s, cx| {
                                                    s.details_episode_chunk = Some(idx);
                                                    cx.notify();
                                                });
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(metrics.t(10.5)))
                                                    .font_weight(if is_active {
                                                        gpui::FontWeight::BOLD
                                                    } else {
                                                        gpui::FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_active {
                                                        colors::on_accent()
                                                    } else {
                                                        colors::ink_alpha(0.8)
                                                    })
                                                    .child(format!("{start_ep}–{end_ep}")),
                                            )
                                    },
                                )),
                        )
                    })
                    .when(
                        state.details_episodes_loading && state.details_episodes.is_empty(),
                        |wrap| {
                            wrap.child(
                                crate::ui::components::loading_skeleton::render_wide_grid_skeleton(
                                    "det-ep-skel",
                                    metrics,
                                    1,
                                ),
                            )
                        },
                    )
                    .when(show_filtered_empty, |wrap| {
                        wrap.child(
                            div()
                                .py(px(metrics.s(24.0)))
                                .px(px(metrics.s(18.0)))
                                .rounded(px(metrics.s(12.0)))
                                .bg(colors::ink_alpha(0.04))
                                .border_1()
                                .border_color(colors::ink_alpha(0.08))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(metrics.s(12.0)))
                                .child(
                                    div()
                                        .text_size(px(metrics.t(12.5)))
                                        .text_color(colors::text_muted())
                                        .child(tr("No episodes match your current search or unwatched filter.")),
                                )
                                .child(
                                    div()
                                        .id("det-ep-reset-filter")
                                        .cursor_pointer()
                                        .h(px(metrics.s(28.0)))
                                        .px(px(metrics.s(12.0)))
                                        .rounded(px(999.))
                                        .bg(colors::ink_alpha(0.10))
                                        .border_1()
                                        .border_color(colors::ink_alpha(0.16))
                                        .hover(|st| st.bg(colors::ink_alpha(0.16)))
                                        .flex()
                                        .items_center()
                                        .text_size(px(metrics.t(11.0)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::text_primary())
                                        .on_click(move |_, _, cx| {
                                            ep_inp_reset.update(cx, |inp, cx| {
                                                inp.perform_clear(cx);
                                            });
                                            st_reset.update(cx, |s, cx| {
                                                s.details_episode_search.clear();
                                                s.details_episodes_unwatched_only = false;
                                                s.details_episode_chunk =
                                                    CrustyFinState::default_episode_chunk(
                                                        &s.details_episodes,
                                                    );
                                                cx.notify();
                                            });
                                        })
                                        .child(tr("Reset filter")),
                                ),
                        )
                    })
                    .when(has_episodes, |ep_wrap| {
                        ep_wrap.child(
                            div()
                                .grid()
                                .grid_cols(cols_episodes)
                                .gap(px(gap))
                                .children(visible_episodes.into_iter().map(|ep| {
                                let ep_play = ep.clone();
                                let ep_watch = ep.clone();
                                let ep_ctx = ep.clone();
                                let st_ep_play = entity.clone();
                                let st_ep_watch = entity.clone();
                                let st_ep_edit = entity.clone();
                                let st_ep_ctx = entity.clone();
                                let thumb = ep
                                    .thumb_url
                                    .clone()
                                    .filter(|u| !u.is_empty())
                                    .unwrap_or_else(|| ep.backdrop_url.clone());
                                let ep_badge = trf("EP {}", &[&ep.episode_number.unwrap_or(1)]);
                                let version_count = ep.media_sources.as_ref().map_or(0, Vec::len);
                                let ep_versions = ep.clone();
                                let st_ep_versions = entity.clone();
                                let dur = format_duration_colon(
                                    ep.total_duration_seconds
                                        .unwrap_or(ep.duration_minutes * 60),
                                );
                                let is_ep_played = ep.is_played.unwrap_or(false);
                                let ep_download = state.download_for_item(ep).cloned();
                                let ep_id = ep.id.clone();
                                let ep_origin = ep.origin_server_id.clone();
                                let ep_name = ep.title.clone();
                                let ep_card_id = format!("ep-card-{}", ep.ui_key());
                                let ep_hover_key = ep_card_id.clone();
                                let ep_hover_t = transitions::is_hover_animated(&ep_card_id);
                                let ep_grow = lerp_f32(0.0, 3.5 * ui_scale, ep_hover_t);
                                let ep_border = lerp_hsla(
                                    colors::border_faint(),
                                    colors::accent(),
                                    ep_hover_t,
                                );

                                div()
                                    .id(SharedString::from(format!("ep-wrap-{}", ep.ui_key())))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10. * ui_scale))
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(ep_h))
                                            .child(
                                                div()
                                                    .id(SharedString::from(ep_card_id))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .absolute()
                                                    .top(px(-ep_grow))
                                                    .bottom(px(-ep_grow))
                                                    .left(px(-ep_grow))
                                                    .right(px(-ep_grow))
                                                    .rounded(radii::media_card())
                                                    .bg(ambient.card_placeholder)
                                                    .shadow(hover_glow(
                                                        colors::hover_glow(),
                                                        ep_hover_t,
                                                        1.0,
                                                    ))
                                                    .on_hover(move |hovered, window, cx| {
                                                        transitions::set_target(
                                                            &ep_hover_key,
                                                            if *hovered { 1.0 } else { 0.0 },
                                                            175,
                                                            window,
                                                            cx,
                                                        );
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        st_ep_play.update(cx, |s, cx| {
                                                            s.play_item(ep_play.clone(), None, None, None, true, cx);
                                                        });
                                                    })
                                                    .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                                        cx.stop_propagation();
                                                        let pos = ev.position;
                                                        st_ep_ctx.update(cx, |s, cx| {
                                                            s.context_menu = Some(ContextMenuState {
                                                                item: ep_ctx.clone(),
                                                                position: pos,
                                                            });
                                                            cx.notify();
                                                        });
                                                    })
                                                    .child(
                                                        div()
                                                            .relative()
                                                            .size_full()
                                                            .rounded(radii::media_card())
                                                            .overflow_hidden()
                                                            .child(
                                                                cover_img(
                                                                    SharedString::from(format!("ep-img-{}", ep.ui_key())),
                                                                    thumb,
                                                                )
                                                                .rounded(radii::media_card()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .inset_0()
                                                                    .rounded(radii::media_card())
                                                                    .border_1()
                                                                    .border_color(ep_border),
                                                            )
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(10.))
                                                                    .left(px(10.))
                                                                    .px(px(8.))
                                                                    .py(px(3.))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::cream_badge())
                                                                    .font_family(theme::FONT_MONO)
                                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                                    .text_color(colors::black())
                                                                    .child(ep_badge),
                                                            )
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(10.))
                                                                    .right(px(10.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.))
                                                                    .when(state.is_admin_for(ep.origin_server_id.as_deref()) == Some(true), |buttons| buttons
                                                                    .child({
                                                                        let status = ep_download
                                                                            .as_ref()
                                                                            .map(|download| download.status);
                                                                        let download_id = ep_download
                                                                            .as_ref()
                                                                            .map(|download| download.id.clone());
                                                                        let st_download = entity.clone();
                                                                        let item_download = ep.clone();
                                                                        mini_badge_btn(
                                                                            format!("ep-dl-{}", ep.ui_key()),
                                                                            26.0 * ui_scale,
                                                                            if status == Some(crate::backend::downloads::DownloadStatus::Complete) {
                                                                                IconName::CheckCircle2
                                                                            } else {
                                                                                IconName::CloudDownload
                                                                            },
                                                                            11.0 * ui_scale,
                                                                            if status == Some(crate::backend::downloads::DownloadStatus::Complete) {
                                                                                colors::emerald_light()
                                                                            } else if status.is_some_and(crate::backend::downloads::DownloadStatus::is_active) {
                                                                                colors::accent()
                                                                            } else {
                                                                                colors::white()
                                                                            },
                                                                            if status == Some(crate::backend::downloads::DownloadStatus::Complete) {
                                                                                colors::emerald_tint()
                                                                            } else {
                                                                                gpui::rgba(0x00000090).into()
                                                                            },
                                                                            if status == Some(crate::backend::downloads::DownloadStatus::Complete) {
                                                                                colors::emerald_border()
                                                                            } else {
                                                                                colors::border_medium()
                                                                            },
                                                                            colors::white(),
                                                                            move |cx| {
                                                                                st_download.update(cx, |s, cx| {
                                                                                    match (download_id.as_deref(), status) {
                                                                                        (Some(_), Some(crate::backend::downloads::DownloadStatus::Complete)) => {
                                                                                            s.select_nav_view("downloads", cx)
                                                                                        }
                                                                                        (Some(id), Some(status)) if status.is_active() => {
                                                                                            s.cancel_download(id, cx)
                                                                                        }
                                                                                        _ => s.start_download(item_download.clone(), cx),
                                                                                    }
                                                                                });
                                                                            },
                                                                        )
                                                                    })
                                                                    .child(mini_badge_btn(
                                                                        format!("ep-ed-{}", ep.ui_key()),
                                                                        26.0 * ui_scale,
                                                                        IconName::Image,
                                                                        11.0 * ui_scale,
                                                                        colors::white(),
                                                                        gpui::rgba(0x00000090).into(),
                                                                        colors::border_medium(),
                                                                        colors::white(),
                                                                        move |cx| {
                                                                            st_ep_edit.update(cx, |s, cx| {
                                                                                s.active_modal = Some(
                                                                                    ActiveModal::EditImages {
                                                                                        item_id: ep_id.clone(),
                                                                                        item_name: ep_name.clone(),
                                                                                        item_type: Some("Episode".into()),
                                                                                        origin: ep_origin.clone(),
                                                                                    },
                                                                                );
                                                                                cx.notify();
                                                                            });
                                                                        },
                                                                    ))
                                                                    .child({
                                                                        let st_ep_em = entity.clone();
                                                                        let eid_m = ep.id.clone();
                                                                        let eorigin_m = ep.origin_server_id.clone();
                                                                        let ename_m = ep.title.clone();
                                                                        mini_badge_btn(
                                                                            format!("ep-em-{}", ep.ui_key()),
                                                                            26.0 * ui_scale,
                                                                            IconName::Edit3,
                                                                            11.0 * ui_scale,
                                                                            colors::white(),
                                                                            gpui::rgba(0x00000090).into(),
                                                                            colors::border_medium(),
                                                                            colors::white(),
                                                                            move |cx| {
                                                                                st_ep_em.update(cx, |s, cx| {
                                                                                    s.active_modal = Some(
                                                                                        ActiveModal::EditMetadata {
                                                                                            item_id: eid_m.clone(),
                                                                                            item_name: ename_m.clone(),
                                                                                            item_type: Some("Episode".into()),
                                                                                            initial_identify: false,
                                                                                            origin: eorigin_m.clone(),
                                                                                        },
                                                                                    );
                                                                                    cx.notify();
                                                                                });
                                                                            },
                                                                        )
                                                                    })
                                                                    .child({
                                                                        let st_ep_id = entity.clone();
                                                                        let eid_i = ep.id.clone();
                                                                        let eorigin_i = ep.origin_server_id.clone();
                                                                        let ename_i = ep.title.clone();
                                                                        mini_badge_btn(
                                                                            format!("ep-id-{}", ep.ui_key()),
                                                                            26.0 * ui_scale,
                                                                            IconName::Search,
                                                                            11.0 * ui_scale,
                                                                            colors::white(),
                                                                            gpui::rgba(0x00000090).into(),
                                                                            colors::border_medium(),
                                                                            colors::white(),
                                                                            move |cx| {
                                                                                st_ep_id.update(cx, |s, cx| {
                                                                                    s.active_modal = Some(
                                                                                        ActiveModal::EditMetadata {
                                                                                            item_id: eid_i.clone(),
                                                                                            item_name: ename_i.clone(),
                                                                                            item_type: Some("Episode".into()),
                                                                                            initial_identify: true,
                                                                                            origin: eorigin_i.clone(),
                                                                                        },
                                                                                    );
                                                                                    cx.notify();
                                                                                });
                                                                            },
                                                                        )
                                                                    }))
                                                                    .child(mini_badge_btn(
                                                                        format!("ep-watch-{}", ep.ui_key()),
                                                                        26.0 * ui_scale,
                                                                        IconName::Check,
                                                                        12.0 * ui_scale,
                                                                        if is_ep_played {
                                                                            colors::emerald_light()
                                                                        } else {
                                                                            colors::white()
                                                                        },
                                                                        if is_ep_played {
                                                                            colors::emerald_tint()
                                                                        } else {
                                                                            gpui::rgba(0x00000090).into()
                                                                        },
                                                                        if is_ep_played {
                                                                            colors::emerald_border()
                                                                        } else {
                                                                            colors::border_medium()
                                                                        },
                                                                        if is_ep_played {
                                                                            colors::emerald_light()
                                                                        } else {
                                                                            colors::white()
                                                                        },
                                                                        move |cx| {
                                                                            st_ep_watch.update(cx, |s, cx| {
                                                                                s.toggle_watched(ep_watch.clone(), cx);
                                                                            });
                                                                        },
                                                                    )),
                                                            )
                                                            .when(version_count > 1, |d| {
                                                                // Several files for this episode: pick which one to play.
                                                                let key = format!("ep-versions-{}", ep.ui_key());
                                                                let t = transitions::is_hover_animated(&key);
                                                                let hover_key = key.clone();
                                                                d.child(
                                                                    div()
                                                                        .id(SharedString::from(key))
                                                                        .absolute()
                                                                        .bottom(px(10.))
                                                                        .left(px(10.))
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(4.))
                                                                        .px(px(7.))
                                                                        .py(px(2.))
                                                                        .rounded(px(5.))
                                                                        .bg(lerp_hsla(
                                                                            gpui::rgba(0x000000B8).into(),
                                                                            colors::white(),
                                                                            t,
                                                                        ))
                                                                        .border_1()
                                                                        .border_color(colors::border_medium())
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .text_size(px(crate::ui::theme::ft(10.)))
                                                                        .font_weight(gpui::FontWeight::BOLD)
                                                                        .text_color(lerp_hsla(colors::white(), colors::black(), t))
                                                                        .on_hover(move |h, window, cx| {
                                                                            transitions::set_target(
                                                                                &hover_key,
                                                                                if *h { 1.0 } else { 0.0 },
                                                                                150,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        })
                                                                        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                                                                            cx.stop_propagation();
                                                                            let pos = ev.position;
                                                                            st_ep_versions.update(cx, |s, cx| {
                                                                                s.context_menu = Some(ContextMenuState {
                                                                                    item: ep_versions.clone(),
                                                                                    position: pos,
                                                                                });
                                                                                cx.notify();
                                                                            });
                                                                        })
                                                                        .child(icon(
                                                                            IconName::FileVideo,
                                                                            11.,
                                                                            lerp_hsla(colors::white(), colors::black(), t),
                                                                        ))
                                                                        .child(trf("{} VERSIONS", &[&version_count])),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .bottom(px(10.))
                                                                    .right(px(10.))
                                                                    .px(px(7.))
                                                                    .py(px(2.))
                                                                    .rounded(px(5.))
                                                                    .bg(gpui::rgba(0x000000B8))
                                                                    .font_family(theme::FONT_MONO)
                                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                                    .text_color(colors::white())
                                                                    .child(dur),
                                                            )
                                                            .child({
                                                                let play_alpha = ep_hover_t * 0.96;
                                                                let play_base = 42.0 * ui_scale;
                                                                let play_grow = lerp_f32(0.0, 3.0 * ui_scale, ep_hover_t);
                                                                div()
                                                                    .absolute()
                                                                    .inset_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .opacity(play_alpha)
                                                                    .child(
                                                                        div()
                                                                            .relative()
                                                                            .size(px(play_base))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .child(hover_pill_layer(
                                                                                ep_hover_t,
                                                                                play_grow,
                                                                                radii::pill(),
                                                                                colors::white(),
                                                                                colors::white(),
                                                                                colors::white(),
                                                                                1.1,
                                                                            ))
                                                                            .child(icon(IconName::PlayFilled, 16. * ui_scale, colors::black())),
                                                                    )
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .px(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(card_title_px))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(colors::text_primary())
                                                    .truncate()
                                                    .child(ellipsis(ep.title.clone())),
                                            )
                                            .when(!ep.overview.is_empty(), |d| {
                                                let ep_line_h = (card_sub_px * 1.42).round();
                                                let est_card_w = ((metrics.vw - metrics.page_pad_x * 2.0)
                                                    .max(720.0)
                                                    / (metrics.wide_cols as f32).max(1.0))
                                                    .max(240.0);
                                                let max_chars =
                                                    ((est_card_w / (card_sub_px * 0.48)) * 2.45)
                                                        .round()
                                                        .clamp(95.0, 260.0) as usize;
                                                let summary =
                                                    truncate_text_at_word(&ep.overview, max_chars);
                                                d.child(
                                                    div()
                                                        .text_size(px(card_sub_px))
                                                        .line_height(px(ep_line_h))
                                                        .max_h(px(ep_line_h * 3.0))
                                                        .overflow_hidden()
                                                        .text_color(colors::text_muted())
                                                        .child(summary),
                                                )
                                            }),
                                    )
                            })),
                        )
                    }),
            )
        })
        // CAST HORIZONTAL SCROLLER (the crew is named under the overview)
        .when(!credits.cast.is_empty(), |col| {
            let people = &credits.cast;
            let cast_from = std::rc::Rc::new(item.clone());
            let cast_track = cast_scroll.clone();
            col.child(
                div()
                    .px(px(pad_x))
                    .mt(px(32.))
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
                                    .text_size(px(sec_title_px))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(tr("Cast")),
                            )
                            .child(
                                crate::ui::widgets::scroll_controls::horizontal_scroll_arrows(
                                    "det-cast-scroll".into(),
                                    "det-cast-prev".into(),
                                    "det-cast-next".into(),
                                    cast_scroll.clone(),
                                    (150.0 + 14.0) * 3.0,
                                    metrics.s(30.0),
                                    metrics.s(14.0),
                                    ui_scale,
                                ),
                            ),
                    )
                    .child(
                        {
                            let sc = div()
                                .id("det-cast-scroll")
                                .w_full()
                                .map(|row| transitions::horizontal_strip(row, &cast_track, "det-cast-scroll"))
                                .pb(px(6.))
                                .flex()
                                .flex_row()
                                .gap(px(14.));
                            sc.children(people.iter().take(40).enumerate().map(|(i, person)| {
                                let st_person = entity.clone();
                                let open_from = cast_from.clone();
                                let open_who = person.clone();
                                let primary = person.image_url.clone().unwrap_or_default();
                                let fallback = person.fallback_image_url.clone().unwrap_or_default();
                                let initials = person
                                    .name
                                    .split_whitespace()
                                    .filter_map(|w| w.chars().next())
                                    .take(2)
                                    .collect::<String>()
                                    .to_uppercase();
                                let role = person
                                    .role
                                    .clone()
                                    .filter(|r| !r.trim().is_empty())
                                    .or_else(|| {
                                        person
                                            .member_type
                                            .as_deref()
                                            .filter(|t| t.eq_ignore_ascii_case("GuestStar"))
                                            .map(|_| tr("Guest star").to_string())
                                    })
                                    .unwrap_or_default();

                                div()
                                    .id(SharedString::from(format!("cast-card-{i}")))
                                    .w(px(150.))
                                    .flex_shrink_0()
                                    .p(px(14.))
                                    .rounded(radii::details_card())
                                    .bg(ambient.card_bg)
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|st| st.border_color(colors::border_strong()))
                                    .on_click(move |_, _, cx| {
                                        st_person.update(cx, |s, cx| {
                                            s.open_person(&open_who, &open_from, cx)
                                        });
                                    })
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .size(px(96.))
                                            .rounded(radii::pill())
                                            .bg(ambient.card_placeholder)
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .overflow_hidden()
                                            .child(
                                                circle_avatar_img(
                                                    SharedString::from(format!("cast-av-{}-{}", person.id, person.name)),
                                                    primary,
                                                )
                                                .with_fallback_uri(fallback)
                                                .with_fallback(move || {
                                                    div()
                                                        .size_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(crate::ui::theme::ft(22.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child(initials.clone())
                                                        .into_any_element()
                                                }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w(px(122.))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .max_w(px(122.))
                                                    .text_size(px(crate::ui::theme::ft(13.)))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(colors::text_primary())
                                                    .truncate()
                                                    .child(ellipsis(person.name.clone())),
                                            )
                                            .when(!role.is_empty(), |d| {
                                                d.child(
                                                    div()
                                                        .max_w(px(122.))
                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                        .text_color(colors::text_muted())
                                                        .truncate()
                                                        .child(ellipsis(role)),
                                                )
                                            }),
                                    )
                            }))
                        },
                    ),
            )
        })
        .when_some(
            seerr_page.filter(|_| seerr_recommendation_seed.is_some()),
            |col, page| {
                let mut titles = seerr_recommendations
                    .recommendations
                    .iter()
                    .chain(seerr_recommendations.similar.iter())
                    .cloned()
                    .collect::<Vec<_>>();
                let mut seen = std::collections::HashSet::new();
                titles.retain(|media| seen.insert(media.id));
                titles.sort_by_key(|media| {
                    if state.library_item_for_tmdb_id(media.id).is_some()
                        || media.request_status() == Some("In library")
                    {
                        0
                    } else {
                        1
                    }
                });
                let more_like_this = titles.iter().take(8).cloned().collect::<Vec<_>>();
                let recommended = titles.iter().skip(8).take(8).cloned().collect::<Vec<_>>();
                let similar = titles.iter().skip(16).take(8).cloned().collect::<Vec<_>>();
                col.child(
                    div()
                        .w_full()
                        .mt(px(metrics.s(28.)))
                        .p(px(metrics.s(22.)))
                        .rounded(radii::details_card())
                        .bg(colors::details_card_bg())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(10.)))
                        .child(render_seerr_section(
                            "MORE LIKE THIS",
                            if is_series {
                                "Because you watched this series"
                            } else {
                                "Because you watched this movie"
                            },
                            IconName::Sparkles,
                            &more_like_this,
                            page.clone(),
                            entity.clone(),
                            state,
                            metrics,
                            "seerr-more-like-this",
                            seerr_recommendations.loading,
                            &seerr_recommendations.requested_ids,
                        ))
                        .child(render_seerr_section(
                            "RECOMMENDED",
                            "Picked from Seerr’s recommendation engine",
                            IconName::Film,
                            &recommended,
                            page.clone(),
                            entity.clone(),
                            state,
                            metrics,
                            "seerr-recommended",
                            seerr_recommendations.loading,
                            &seerr_recommendations.requested_ids,
                        ))
                        .child(render_seerr_section(
                            "SIMILAR",
                            if is_series {
                                "More series with a similar feel"
                            } else {
                                "More movies with a similar feel"
                            },
                            IconName::Layers,
                            &similar,
                            page.clone(),
                            entity.clone(),
                            state,
                            metrics,
                            "seerr-similar",
                            seerr_recommendations.loading,
                            &seerr_recommendations.requested_ids,
                        )),
                )
            },
        )
        )
        .with_animation(
            SharedString::from(format!("details-fade-{}", item.id)),
            Animation::new(Duration::from_millis(200)).with_easing(gpui::ease_out_quint()),
            |this, delta| this.opacity(0.2 + delta * 0.8),
        )
        .into_any_element()
}

/// The "Directed by", "Written by" and "Cinematography" lines under the overview, for the
/// credits the title has. Each name opens that person's page.
fn credit_lines(
    credits: &crate::backend::credits::Credits,
    item: &crate::backend::models::MediaItem,
    entity: &Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> Option<gpui::AnyElement> {
    const MAX_NAMES: usize = 8;
    let rows: Vec<(
        &'static str,
        &'static str,
        &[crate::backend::models::CastMember],
    )> = [
        (tr("Directed by"), "dir", credits.directors.as_slice()),
        (tr("Written by"), "wri", credits.writers.as_slice()),
        (
            tr("Cinematography"),
            "cin",
            credits.cinematographers.as_slice(),
        ),
    ]
    .into_iter()
    .filter(|(_, _, people)| !people.is_empty())
    .collect();
    if rows.is_empty() {
        return None;
    }
    let from = std::rc::Rc::new(item.clone());
    let text_px = metrics.t(13.5);
    let line_h = metrics.lh(21.);
    Some(
        div()
            .pt(px(2.))
            .max_w(px(780.))
            .flex()
            .flex_col()
            .gap(px(metrics.s(5.)))
            .children(rows.into_iter().map(|(label, key, people)| {
                let shown = people.len().min(MAX_NAMES);
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(metrics.s(14.)))
                    .child(
                        div()
                            .w(px(metrics.s(112.)))
                            .flex_shrink_0()
                            .text_size(px(text_px))
                            .line_height(px(line_h))
                            .text_color(gpui::rgba(0xFFFFFF8C))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .children(people.iter().take(shown).enumerate().map(|(i, person)| {
                                let st = entity.clone();
                                let open_from = from.clone();
                                let open_who = person.clone();
                                let hover_key = format!("credit-{key}-{i}");
                                let hover_t = transitions::is_hover_animated(&hover_key);
                                div()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .id(SharedString::from(hover_key.clone()))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_size(px(text_px))
                                            .line_height(px(line_h))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            // Text colour is fixed before hover is known, so the
                                            // hover fades through the transitions instead.
                                            .text_color(lerp_hsla(
                                                gpui::rgba(0xFFFFFFE6).into(),
                                                colors::emerald_light(),
                                                hover_t,
                                            ))
                                            .on_hover(move |hovered, window, cx| {
                                                transitions::set_target(
                                                    &hover_key,
                                                    if *hovered { 1.0 } else { 0.0 },
                                                    140,
                                                    window,
                                                    cx,
                                                );
                                            })
                                            .on_click(move |_, _, cx| {
                                                st.update(cx, |s, cx| {
                                                    s.open_person(&open_who, &open_from, cx)
                                                });
                                            })
                                            .child(person.name.clone()),
                                    )
                                    .when(i + 1 < shown, |d| {
                                        d.child(
                                            div()
                                                .mr(px(6.))
                                                .text_size(px(text_px))
                                                .line_height(px(line_h))
                                                .text_color(gpui::rgba(0xFFFFFF8C))
                                                .child(","),
                                        )
                                    })
                            })),
                    )
            }))
            .into_any_element(),
    )
}

fn circle_action_btn(
    id: &'static str,
    size_px: f32,
    ui_scale: f32,
    ic: IconName,
    icon_color: gpui::Hsla,
    bg: gpui::Hsla,
    border: gpui::Hsla,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let hover_t = transitions::is_hover_animated(id);
    let eff_bg = lerp_hsla(bg, gpui::rgba(0xFFFFFF2A).into(), hover_t);
    let eff_border = lerp_hsla(border, colors::white(), hover_t);
    let glow_col = if icon_color == colors::emerald_light() || icon_color == colors::rose() {
        icon_color
    } else {
        colors::white()
    };

    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .relative()
        .size(px(size_px))
        .flex()
        .items_center()
        .justify_center()
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(id, if *hovered { 1.0 } else { 0.0 }, 175, window, cx);
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(hover_pill_layer(
            hover_t,
            2.0 * ui_scale,
            radii::pill(),
            eff_bg,
            eff_border,
            glow_col,
            1.0,
        ))
        .child(icon(ic, (size_px * 0.42).clamp(17., 25.), icon_color))
}

fn mini_badge_btn(
    id: String,
    size_px: f32,
    ic: IconName,
    icon_px: f32,
    icon_color: gpui::Hsla,
    bg: gpui::Hsla,
    border: gpui::Hsla,
    glow_color: gpui::Hsla,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let hover_t = transitions::is_hover_animated(&id);
    let key_hover = id.clone();
    let eff_bg = lerp_hsla(bg, gpui::rgba(0xFFFFFF2E).into(), hover_t);
    let eff_border = lerp_hsla(border, colors::white(), hover_t);

    div()
        .id(SharedString::from(id))
        .cursor(CursorStyle::PointingHand)
        .relative()
        .size(px(size_px))
        .flex()
        .items_center()
        .justify_center()
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(
                &key_hover,
                if *hovered { 1.0 } else { 0.0 },
                165,
                window,
                cx,
            );
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(cx);
        })
        .child(hover_pill_layer(
            hover_t,
            1.5,
            radii::pill(),
            eff_bg,
            eff_border,
            glow_color,
            0.9,
        ))
        .child(icon(ic, icon_px, icon_color))
}

fn more_menu_row(
    id: &'static str,
    ic: IconName,
    label: &'static str,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let hover_t = transitions::is_hover_animated(id);
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .relative()
        .px(px(10.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(9.))
        .text_size(px(crate::ui::theme::ft(13.)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(lerp_hsla(
            colors::text_secondary(),
            colors::text_primary(),
            hover_t,
        ))
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(id, if *hovered { 1.0 } else { 0.0 }, 160, window, cx);
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(hover_pill_layer(
            hover_t,
            1.0,
            px(8.),
            lerp_hsla(gpui::rgba(0xFFFFFF00).into(), colors::pill_hover(), hover_t),
            lerp_hsla(
                gpui::rgba(0xFFFFFF00).into(),
                colors::border_subtle(),
                hover_t,
            ),
            colors::hover_glow(),
            0.55,
        ))
        .child(icon(
            ic,
            14.,
            lerp_hsla(colors::text_muted(), colors::text_primary(), hover_t),
        ))
        .child(label)
}

fn track_select_row(
    id: SharedString,
    label: String,
    badge: Option<(&'static str, bool)>,
    active: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let key = format!("det-track-{}", id);
    let hover_t = transitions::is_hover_animated(&key);
    let key_hover = key.clone();
    let eff_bg = lerp_hsla(
        if active {
            colors::ink_alpha(0.095)
        } else {
            colors::ink_alpha(0.03)
        },
        if active {
            colors::ink_alpha(0.14)
        } else {
            colors::ink_alpha(0.08)
        },
        hover_t,
    );
    let eff_border = lerp_hsla(
        if active {
            colors::border_strong()
        } else {
            colors::border_faint()
        },
        colors::accent(),
        hover_t * 0.75,
    );

    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .relative()
        .px(px(12.))
        .py(px(9.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(
                &key_hover,
                if *hovered { 1.0 } else { 0.0 },
                165,
                window,
                cx,
            );
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(hover_pill_layer(
            hover_t,
            1.5,
            radii::control(),
            eff_bg,
            eff_border,
            colors::hover_glow(),
            0.7,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(crate::ui::theme::ft(12.)))
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .text_color(if active {
                    colors::text_primary()
                } else {
                    colors::text_secondary()
                })
                .truncate()
                .child(ellipsis(label)),
        )
        .when_some(badge, |r, (btxt, is_emerald)| {
            r.child(
                div()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(radii::pill())
                    .bg(if is_emerald {
                        colors::emerald_tint()
                    } else {
                        colors::amber_tint()
                    })
                    .border_1()
                    .border_color(if is_emerald {
                        colors::emerald_border()
                    } else {
                        colors::amber_border()
                    })
                    .text_size(px(crate::ui::theme::ft(10.)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(if is_emerald {
                        colors::emerald_light()
                    } else {
                        colors::amber_light()
                    })
                    .child(btxt),
            )
        })
}

fn render_seerr_section(
    title: &'static str,
    subtitle: &'static str,
    section_icon: IconName,
    items: &[SeerrMedia],
    page: Entity<SeerrPage>,
    app_state: Entity<CrustyFinState>,
    state: &CrustyFinState,
    metrics: &DisplayMetrics,
    id: &'static str,
    loading: bool,
    requested_ids: &std::collections::HashSet<i64>,
) -> impl IntoElement {
    let visible = items.iter().take(8).cloned().collect::<Vec<_>>();
    div()
        .id(id)
        .w_full()
        .mt(px(metrics.s(20.)))
        .flex()
        .flex_col()
        .gap(px(metrics.s(16.)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(metrics.s(10.)))
                .child(
                    div()
                        .size(px(metrics.s(38.)))
                        .rounded(radii::control())
                        .bg(colors::accent_tint())
                        .border_1()
                        .border_color(colors::accent_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(section_icon, metrics.s(18.), colors::accent())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(2.)))
                        .child(
                            div()
                                .text_size(px(metrics.section_title_px))
                                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                .text_color(colors::text_primary())
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(metrics.t(11.)))
                                .text_color(colors::text_muted())
                                .child(subtitle),
                        ),
                ),
        )
        .when(visible.is_empty(), |section| {
            section.child(
                div()
                    .px(px(metrics.s(18.)))
                    .py(px(metrics.s(16.)))
                    .rounded(radii::control())
                    .bg(colors::details_card_bg())
                    .border_1()
                    .border_color(colors::border_faint())
                    .flex()
                    .items_center()
                    .gap(px(metrics.s(10.)))
                    .text_size(px(metrics.t(12.)))
                    .text_color(colors::text_muted())
                    .when(loading, |state| {
                        state.child(spinner(
                            SharedString::from(format!("{id}-loading")),
                            13.,
                            colors::accent(),
                        ))
                    })
                    .when(!loading, |state| {
                        state.child(icon(IconName::Film, 14., colors::text_subtle()))
                    })
                    .child(if loading {
                        "Loading Seerr titles..."
                    } else {
                        "No titles available yet"
                    }),
            )
        })
        .when(!visible.is_empty(), |section| {
            section.child(
                div()
                    .id(SharedString::from(format!("{id}-scroll")))
                    .w_full()
                    .overflow_x_scroll()
                    .flex()
                    .gap(px(metrics.s(18.)))
                    .children(visible.into_iter().map(|media| {
                        let poster = media
                            .poster_path
                            .as_deref()
                            .filter(|path| path.starts_with('/'))
                            .map(|path| format!("https://image.tmdb.org/t/p/w342{path}"));
                        let has_poster = poster.is_some();
                        let title = media.display_title().to_string();
                        let year = media.year().unwrap_or("").to_string();
                        let open_media = media.clone();
                        let request_media = media.clone();
                        let page_open = page.clone();
                        let page_title = page.clone();
                        let page_request = page.clone();
                        let title_media = media.clone();
                        let in_library = state.library_item_for_tmdb_id(media.id).is_some();
                        let library_status =
                            in_library || media.request_status() == Some("In library");
                        let library_id = media.id;
                        let st_library_poster = app_state.clone();
                        let st_library_title = app_state.clone();
                        let st_library_button = app_state.clone();
                        let requested =
                            media.request_status().is_some() || requested_ids.contains(&media.id);
                        let hover_key = format!("{id}-card-hover-{}", media.id);
                        let hover_key_handler = hover_key.clone();
                        let hover_t = transitions::is_hover_animated(&hover_key);
                        let grow = 3.0 * hover_t;
                        div()
                            .w(px(metrics.s(208.)))
                            .p(px(metrics.s(12.)))
                            .rounded(radii::control())
                            .bg(colors::details_card_bg())
                            .border_1()
                            .border_color(colors::border_faint())
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap(px(metrics.s(11.)))
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id}-poster-{}", media.id)))
                                    .relative()
                                    .h(px(metrics.s(278.)))
                                    .w_full()
                                    .rounded(radii::media_card())
                                    .cursor(CursorStyle::PointingHand)
                                    .on_hover(move |hovered, window, cx| {
                                        transitions::set_target(
                                            &hover_key_handler,
                                            if *hovered { 1.0 } else { 0.0 },
                                            175,
                                            window,
                                            cx,
                                        );
                                    })
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(-grow))
                                            .bottom(px(-grow))
                                            .left(px(-grow))
                                            .right(px(-grow))
                                            .rounded(radii::media_card())
                                            .shadow(hover_glow(colors::hover_glow(), hover_t, 0.34))
                                            .child(
                                                div()
                                                    .relative()
                                                    .size_full()
                                                    .rounded(radii::media_card())
                                                    .overflow_hidden()
                                                    .bg(colors::card_placeholder())
                                                    .border_1()
                                                    .border_color(lerp_hsla(
                                                        colors::border_faint(),
                                                        colors::accent(),
                                                        hover_t,
                                                    ))
                                                    .when_some(poster, |card, uri| {
                                                        card.child(
                                                            img(SharedUri::from(uri))
                                                                .size_full()
                                                                .rounded(radii::media_card())
                                                                .object_fit(ObjectFit::Cover),
                                                        )
                                                    })
                                                    .when(!has_poster, |card| {
                                                        card.flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(icon(
                                                                IconName::Film,
                                                                28.,
                                                                colors::text_subtle(),
                                                            ))
                                                    })
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .bottom_0()
                                                            .left_0()
                                                            .right_0()
                                                            .h(px(metrics.s(76.)))
                                                            .rounded_b(radii::media_card())
                                                            .bg(linear_gradient(
                                                                0.0,
                                                                linear_color_stop(
                                                                    colors::media_scrim(0.90),
                                                                    0.0,
                                                                ),
                                                                linear_color_stop(
                                                                    colors::media_scrim(0.0),
                                                                    1.0,
                                                                ),
                                                            )),
                                                    )
                                                    .when_some(
                                                        media
                                                            .vote_average
                                                            .filter(|score| *score > 0.0),
                                                        |card, score| {
                                                            card.child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(8.))
                                                                    .left(px(8.))
                                                                    .px(px(metrics.s(7.)))
                                                                    .py(px(metrics.s(4.)))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::overlay_backdrop())
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(metrics.s(4.)))
                                                                    .text_size(px(metrics.t(10.)))
                                                                    .font_weight(
                                                                        gpui::FontWeight::BOLD,
                                                                    )
                                                                    .text_color(
                                                                        colors::amber_light(),
                                                                    )
                                                                    .child(icon(
                                                                        IconName::Star,
                                                                        metrics.s(10.),
                                                                        colors::amber_light(),
                                                                    ))
                                                                    .child(format!("{score:.1}")),
                                                            )
                                                        },
                                                    )
                                                    .when(hover_t > 0.02, |card| {
                                                        card.child(
                                                            div()
                                                                .absolute()
                                                                .inset_0()
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .opacity(hover_t)
                                                                .child(
                                                                    div()
                                                                        .size(px(metrics.s(44.)))
                                                                        .rounded(radii::pill())
                                                                        .bg(colors::overlay_heavy())
                                                                        .border_1()
                                                                        .border_color(
                                                                            colors::border_medium(),
                                                                        )
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .child(icon(
                                                                            IconName::Info,
                                                                            metrics.s(18.),
                                                                            colors::white(),
                                                                        )),
                                                                ),
                                                        )
                                                    })
                                                    .when(library_status, |card| {
                                                        card.child(
                                                            div()
                                                                .absolute()
                                                                .top(px(8.))
                                                                .right(px(8.))
                                                                .px(px(metrics.s(7.)))
                                                                .py(px(metrics.s(4.)))
                                                                .rounded(radii::pill())
                                                                .bg(colors::emerald_tint())
                                                                .border_1()
                                                                .border_color(
                                                                    colors::emerald_border(),
                                                                )
                                                                .text_size(px(metrics.t(9.)))
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(colors::emerald_light())
                                                                .child("In library"),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .on_click(move |_, _, cx| {
                                        if in_library {
                                            st_library_poster.update(cx, |state, cx| {
                                                state.open_library_item_by_tmdb_id(library_id, cx);
                                            });
                                        } else {
                                            page_open.update(cx, |page, cx| {
                                                page.open_media(open_media.clone(), cx)
                                            });
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id}-title-{}", media.id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .min_w_0()
                                    .text_size(px(metrics.card_title_px))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(lerp_hsla(
                                        colors::text_secondary(),
                                        colors::text_primary(),
                                        hover_t,
                                    ))
                                    .truncate()
                                    .on_click(move |_, _, cx| {
                                        if in_library {
                                            st_library_title.update(cx, |state, cx| {
                                                state.open_library_item_by_tmdb_id(library_id, cx);
                                            });
                                        } else {
                                            page_title.update(cx, |page, cx| {
                                                page.open_media(title_media.clone(), cx)
                                            });
                                        }
                                    })
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(metrics.t(11.)))
                                    .text_color(colors::text_muted())
                                    .child(format!("Movie  ·  {year}")),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id}-request-{}", media.id)))
                                    .h(px(metrics.s(32.)))
                                    .rounded(radii::pill())
                                    .cursor(if in_library {
                                        CursorStyle::PointingHand
                                    } else if requested {
                                        CursorStyle::Arrow
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .bg(if library_status {
                                        colors::emerald_tint()
                                    } else {
                                        colors::accent()
                                    })
                                    .border_1()
                                    .border_color(if library_status {
                                        colors::emerald_border()
                                    } else {
                                        colors::accent_border()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(metrics.s(6.)))
                                    .text_size(px(metrics.t(10.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(if library_status {
                                        colors::emerald_light()
                                    } else {
                                        colors::on_accent()
                                    })
                                    .when(in_library, |button| {
                                        button.on_click(move |_, _, cx| {
                                            st_library_button.update(cx, |state, cx| {
                                                state.open_library_item_by_tmdb_id(library_id, cx);
                                            });
                                        })
                                    })
                                    .when(!requested && !in_library, |button| {
                                        button.on_click(move |_, _, cx| {
                                            page_request.update(cx, |page, cx| {
                                                page.request_media(request_media.clone(), cx)
                                            });
                                        })
                                    })
                                    .child(icon(
                                        if library_status {
                                            IconName::Check
                                        } else {
                                            IconName::CloudDownload
                                        },
                                        metrics.s(13.),
                                        if library_status {
                                            colors::emerald_light()
                                        } else {
                                            colors::on_accent()
                                        },
                                    ))
                                    .child(if in_library {
                                        "Open in library"
                                    } else if requested {
                                        "Requested"
                                    } else {
                                        "Request"
                                    }),
                            )
                    })),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::models::{MediaItem, SeasonItem};

    fn make_season(id: &str, name: &str, count: Option<i32>) -> SeasonItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": name,
            "seriesId": "series-1",
            "seriesName": "Example Show",
            "seasonNumber": 1,
            "overview": "",
            "posterUrl": "",
            "backdropUrl": "",
            "isPlayed": false,
            "episodeCount": count,
            "primaryImageTag": null
        }))
        .expect("valid SeasonItem test fixture")
    }

    fn make_episode(id: &str, title: &str, overview: &str, s_num: i32, e_num: i32) -> MediaItem {
        MediaItem {
            origin_user_id: None,
            id: id.to_string(),
            title: title.to_string(),
            series_title: Some("Example Show".to_string()),
            series_id: Some("series-1".to_string()),
            season_id: Some("season-1".to_string()),
            season_number: Some(s_num),
            episode_number: Some(e_num),
            album_artist: None,
            year: 2024,
            rating: String::new(),
            resolution: String::new(),
            audio_codec: String::new(),
            duration_minutes: 42,
            playback_position_seconds: None,
            total_duration_seconds: Some(2520),
            overview: overview.to_string(),
            tagline: None,
            original_title: None,
            genres: Vec::new(),
            backdrop_url: String::new(),
            poster_url: String::new(),
            thumb_url: None,
            logo_url: None,
            parent_thumb_item_id: None,
            parent_thumb_image_tag: None,
            is_played: Some(false),
            is_favorite: Some(false),
            direct_play_supported: true,
            media_type: Some("Episode".to_string()),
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
    fn episode_chunk_ranges_splits_into_12_episode_pages() {
        assert_eq!(episode_chunk_ranges(0, 12), Vec::<(usize, usize)>::new());
        assert_eq!(episode_chunk_ranges(6, 12), vec![(1, 6)]);
        assert_eq!(episode_chunk_ranges(12, 12), vec![(1, 12)]);
        assert_eq!(
            episode_chunk_ranges(25, 12),
            vec![(1, 12), (13, 24), (25, 25)]
        );
        assert_eq!(
            episode_chunk_ranges(36, 12),
            vec![(1, 12), (13, 24), (25, 36)]
        );
    }

    #[test]
    fn should_use_season_dropdown_adapts_to_count_and_width() {
        let single = vec![make_season("s1", "Limited Series", Some(6))];
        assert!(!should_use_season_dropdown(&single, 720.0, 1.0));

        let few = (1..=4)
            .map(|i| make_season(&format!("s{i}"), &format!("Season {i}"), Some(10)))
            .collect::<Vec<_>>();
        assert!(!should_use_season_dropdown(&few, 1168.0, 1.0));

        let long_names = (1..=5)
            .map(|i| {
                make_season(
                    &format!("s{i}"),
                    &format!("Season {i}: Extended Chronicle Part {i}"),
                    Some(24),
                )
            })
            .collect::<Vec<_>>();
        assert!(should_use_season_dropdown(&long_names, 720.0, 1.0));

        let many = (1..=8)
            .map(|i| make_season(&format!("s{i}"), &format!("S{i}"), Some(12)))
            .collect::<Vec<_>>();
        assert!(should_use_season_dropdown(&many, 1800.0, 1.0));
    }

    #[test]
    fn episode_matches_query_checks_title_overview_and_numbers() {
        let ep = make_episode(
            "ep-5",
            "The Train Job",
            "Serenity crew takes a suspicious heist in Paradiso.",
            2,
            5,
        );
        assert!(episode_matches_query(&ep, ""));
        assert!(episode_matches_query(&ep, "   "));
        assert!(episode_matches_query(&ep, "train"));
        assert!(episode_matches_query(&ep, "PARADISO"));
        assert!(episode_matches_query(&ep, "5"));
        assert!(episode_matches_query(&ep, "e05"));
        assert!(episode_matches_query(&ep, "s02e05"));
        assert!(!episode_matches_query(&ep, "season finale"));
    }
}
