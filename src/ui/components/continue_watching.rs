use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    CursorStyle, Entity, IntoElement, MouseButton, ScrollHandle, SharedString, div,
    linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::backend::models::MediaItem;
use crate::ui::app_state::{ContextMenuState, CrustyFinState, HomeRow};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    DisplayMetrics, colors, hover_glow, hover_pill_layer, lerp_f32, lerp_hsla, radii,
};
use crate::ui::transitions;
use crate::ui::widgets::cover_image::cover_img;
use crate::ui::widgets::hover_info::{self, HoverInfo};
use crate::ui::widgets::scroll_controls::horizontal_scroll_arrows;

/// Choose a 16:9 landscape thumbnail URI and fallback URI for horizontal card strips.
///
/// Episodes without their own `Thumb` or `Primary` still may receive `thumb_url = Some(poster_url)`
/// (the series vertical poster) from normalization; prefer `backdrop_url` when available so
/// landscape cards avoid cropping a vertical series poster.
pub(crate) fn landscape_thumbnail_urls(item: &MediaItem) -> (String, String) {
    let primary_thumb = item.thumb_url.as_deref().map(str::trim).filter(|u| {
        !u.is_empty() && (*u != item.poster_url.trim() || item.backdrop_url.trim().is_empty())
    });
    let primary = primary_thumb
        .or_else(|| {
            let bd = item.backdrop_url.trim();
            (!bd.is_empty()).then_some(bd)
        })
        .unwrap_or_else(|| item.poster_url.trim())
        .to_string();
    let fallback = if !item.poster_url.trim().is_empty() {
        item.poster_url.clone()
    } else {
        item.backdrop_url.clone()
    };
    (primary, fallback)
}

pub fn render_continue_watching(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    scroll_handle: &ScrollHandle,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let (items, rows) = combined_home_items(&state.continue_watching, &state.next_up_shows);
    render_thumbnail_feed_with_rows(
        tr("Continue Watching & Next Up"),
        "cw-nextup",
        &items,
        Some(&rows),
        HomeRow::ContinueWatching,
        entity,
        scroll_handle,
        metrics,
        HoverInfo::for_home(state, metrics).as_ref(),
    )
}

pub fn render_continue_watching_only(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    scroll_handle: &ScrollHandle,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    render_thumbnail_feed(
        HomeRow::ContinueWatching,
        "cw-only",
        &state.continue_watching,
        entity,
        scroll_handle,
        metrics,
        HoverInfo::for_home(state, metrics).as_ref(),
    )
}

pub fn render_next_up(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    scroll_handle: &ScrollHandle,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    render_thumbnail_feed(
        HomeRow::NextUp,
        "nextup",
        &state.next_up_shows,
        entity,
        scroll_handle,
        metrics,
        HoverInfo::for_home(state, metrics).as_ref(),
    )
}

/// The hover-only × that takes a card off its Home row (Continue Watching or Next Up).
#[allow(clippy::too_many_arguments)]
pub(crate) fn remove_from_row_button(
    id: String,
    row: HomeRow,
    item: MediaItem,
    entity: Entity<CrustyFinState>,
    size: f32,
    icon_size: f32,
    glow_scale: f32,
    shown: f32,
) -> impl IntoElement {
    let hover_t = transitions::is_hover_animated(&id);
    let hover_key = id.clone();
    div()
        .id(SharedString::from(id))
        .cursor(CursorStyle::PointingHand)
        .relative()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .opacity(shown)
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(
                &hover_key,
                if *hovered { 1.0 } else { 0.0 },
                165,
                window,
                cx,
            );
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            entity.update(cx, |s, cx| match row {
                HomeRow::ContinueWatching => s.remove_from_continue_watching(&item, cx),
                HomeRow::NextUp => s.remove_from_next_up(&item, cx),
            });
        })
        .child(hover_pill_layer(
            hover_t,
            glow_scale,
            radii::pill(),
            lerp_hsla(
                gpui::rgba(0x0000008A).into(),
                gpui::rgba(0xFFFFFF2A).into(),
                hover_t,
            ),
            lerp_hsla(colors::border_medium(), colors::white(), hover_t),
            colors::white(),
            0.9,
        ))
        .child(icon(IconName::X, icon_size, colors::white()))
}

pub fn render_thumbnail_feed(
    row: HomeRow,
    id_prefix: &str,
    items: &[MediaItem],
    entity: Entity<CrustyFinState>,
    scroll_handle: &ScrollHandle,
    metrics: &DisplayMetrics,
    info: Option<&HoverInfo>,
) -> gpui::AnyElement {
    render_thumbnail_feed_with_rows(
        row.name(),
        id_prefix,
        items,
        None,
        row,
        entity,
        scroll_handle,
        metrics,
        info,
    )
}

fn combined_home_items(
    continue_watching: &[MediaItem],
    next_up: &[MediaItem],
) -> (Vec<MediaItem>, Vec<HomeRow>) {
    let mut items = continue_watching.to_vec();
    let mut rows = vec![HomeRow::ContinueWatching; items.len()];
    for item in next_up {
        if continue_watching
            .iter()
            .any(|continue_watching| continue_watching.same_card(item))
        {
            continue;
        }
        items.push(item.clone());
        rows.push(HomeRow::NextUp);
    }
    (items, rows)
}

#[allow(clippy::too_many_arguments)]
fn render_thumbnail_feed_with_rows(
    title: &'static str,
    id_prefix: &str,
    items: &[MediaItem],
    rows: Option<&[HomeRow]>,
    default_row: HomeRow,
    entity: Entity<CrustyFinState>,
    scroll_handle: &ScrollHandle,
    metrics: &DisplayMetrics,
    info: Option<&HoverInfo>,
) -> gpui::AnyElement {
    if items.is_empty() {
        return div().into_any_element();
    }

    let sh_track = scroll_handle.clone();
    let card_w = metrics.cw_card_w;
    let card_h = metrics.cw_card_h;
    let pad_x = metrics.page_pad_x;
    let gap = metrics.s(18.0);
    let step = (card_w + gap) * 2.0;
    let arrow_sz = metrics.s(30.0);
    let arrow_icon_sz = metrics.s(14.0);
    let circle_sz = metrics.s(28.0);
    let circle_icon_sz = metrics.s(12.0);
    let base_play = metrics.s(48.0);
    let play_icon_sz = metrics.s(17.0);
    let track_pad = metrics.s(8.0);
    let outer_pad_x = (pad_x - track_pad).max(12.0);
    let header_pad_x = pad_x - outer_pad_x;
    let scroll_anim_key = SharedString::from(format!("{}-scroll", id_prefix));
    let scroll_anim_wheel = scroll_anim_key.clone();
    let prev_id = SharedString::from(format!("{}-scroll-prev", id_prefix));
    let next_id = SharedString::from(format!("{}-scroll-next", id_prefix));

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(outer_pad_x))
        .flex()
        .flex_col()
        .gap(px((metrics.s(14.) - metrics.s(8.)).max(4.0)))
        // Header row
        .child(
            div()
                .px(px(header_pad_x))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(metrics.section_title_px))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(title),
                )
                .child(horizontal_scroll_arrows(
                    scroll_anim_key,
                    prev_id,
                    next_id,
                    scroll_handle.clone(),
                    step,
                    arrow_sz,
                    arrow_icon_sz,
                    metrics.scale,
                )),
        )
        // Horizontal 16:9 card strip (extra pt/pb/px prevents card grow & glow clipping)
        .child(
            div()
                .id(SharedString::from(format!("{}-scroll-row", id_prefix)))
                .w_full()
                .map(|row| transitions::horizontal_strip(row, &sh_track, scroll_anim_wheel))
                .pt(px(metrics.s(8.)))
                .pb(px(metrics.s(14.)))
                .px(px(header_pad_x))
                .flex()
                .flex_row()
                .gap(px(gap))
                .children(crate::ui::widgets::virtual_grid::strip_items(
                    scroll_handle,
                    items.len(),
                    header_pad_x,
                    card_w,
                    gap,
                    |i| {
                    let item = &items[i];
                    let st_open = entity.clone();
                    let st_play = entity.clone();
                    let st_fav = entity.clone();
                    let st_watch = entity.clone();
                    let st_ctx = entity.clone();
                    let st_remove = entity.clone();
                    let hover_item = std::rc::Rc::new(item.clone());
                    let hover_state = entity.clone();
                    let item_open = hover_item.clone();
                    let item_play = hover_item.clone();
                    let item_fav = hover_item.clone();
                    let item_watch = hover_item.clone();
                    let item_ctx = hover_item.clone();

                    let (thumb, fb_poster) = landscape_thumbnail_urls(item);

                    let pos = item.playback_position_seconds.unwrap_or(0).max(0);
                    let total_raw = item
                        .total_duration_seconds
                        .filter(|&s| s > 0)
                        .unwrap_or_else(|| item.duration_minutes.max(0).saturating_mul(60));
                    let total = total_raw.max(1);
                    let show_progress = total_raw > 0 && pos > 0;
                    let pct = if show_progress {
                        ((pos as f32 / total as f32) * 100.0).clamp(1.0, 99.0)
                    } else {
                        0.0
                    };
                    let rem_mins = if show_progress {
                        ((total_raw - pos).max(0) / 60).max(1)
                    } else {
                        0
                    };
                    let is_fav = item.is_favorite.unwrap_or(false);
                    let is_played = item.is_played.unwrap_or(false);

                    let subtitle = if let Some(series) = &item.series_title {
                        let sn = item.season_number.unwrap_or(1);
                        let en = item.episode_number.unwrap_or(1);
                        format!("{} • S{:02}E{:02}", series, sn, en)
                    } else if item.year > 0 && !item.resolution.trim().is_empty() {
                        format!("{} • {}", item.year, item.resolution)
                    } else if item.year > 0 {
                        item.year.to_string()
                    } else {
                        item.resolution.clone()
                    };
                    // With several servers, say which one this is on.
                    let subtitle = match crate::ui::widgets::media_card::server_badge(item) {
                        Some(server) if subtitle.is_empty() => server,
                        Some(server) => format!("{subtitle} • {server}"),
                        None => subtitle,
                    };

                    let key = item.ui_key();
                    let card_key = format!("{}-card-{}", id_prefix, key);
                    let img_id = SharedString::from(format!("{}-img-{}", id_prefix, key));
                    let wrap_id = SharedString::from(format!("{}-wrap-{}", id_prefix, key));
                    let fav_key = format!("{}-fav-{}", id_prefix, key);
                    let watch_key = format!("{}-watch-{}", id_prefix, key);
                    let play_key = format!("{}-play-{}", id_prefix, key);
                    let remove_key = format!("{}-remove-{}", id_prefix, key);
                    let row = rows.map(|rows| rows[i]).unwrap_or(default_row);
                    let card_t = transitions::is_hover_animated(&card_key);
                    let fav_t = transitions::is_hover_animated(&fav_key);
                    let watch_t = transitions::is_hover_animated(&watch_key);
                    let play_t = transitions::is_hover_animated(&play_key);
                    let emphasis = card_t;
                    let card_grow = lerp_f32(0.0, 4.0 * metrics.scale, card_t);

                    div()
                        .id(wrap_id)
                        .w(px(card_w))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(10.)))
                        .child({
                            let c_key_hover = card_key.clone();
                            let info_on = info.is_some();
                            let info_children = hover_info::attach(&card_key, item, info);
                            let c_id = SharedString::from(card_key);
                            div()
                                .relative()
                                .w_full()
                                .h(px(card_h))
                                .children(info_children)
                                .child(
                                    div()
                                        .id(c_id)
                                        .cursor(CursorStyle::PointingHand)
                                        .absolute()
                                        .top(px(-card_grow))
                                        .bottom(px(-card_grow))
                                        .left(px(-card_grow))
                                        .right(px(-card_grow))
                                        .rounded(radii::media_card())
                                        .bg(colors::card_placeholder())
                                        .shadow(hover_glow(colors::hover_glow(), card_t, 1.0))
                                        .on_hover(move |hovered, window, cx| {
                                            crate::ui::artwork::card_hover(&hover_state, &hover_item, *hovered, cx);
                                            if info_on {
                                                hover_info::card_hovered(&c_key_hover, *hovered, window, cx);
                                            }
                                            transitions::set_target(
                                                &c_key_hover,
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .on_click(move |_, _, cx| {
                                            st_open.update(cx, |s, cx| s.open_details((*item_open).clone(), cx));
                                        })
                                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                            cx.stop_propagation();
                                            let pos = ev.position;
                                            st_ctx.update(cx, |s, cx| {
                                                s.context_menu = Some(ContextMenuState {
                                                    item: (*item_ctx).clone(),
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
                                                        img_id,
                                                        thumb,
                                                    )
                                                    .rounded(radii::media_card())
                                                    .with_fallback_uri(fb_poster),
                                                )
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .inset_0()
                                                        .rounded(radii::media_card())
                                                        .bg(gpui::rgba(0x00000038))
                                                        .opacity(emphasis),
                                                )
                                                // Bottom vignette
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .bottom_0()
                                                        .left_0()
                                                        .right_0()
                                                        .h(px(76.))
                                                        .rounded_b(radii::media_card())
                                                        .bg(linear_gradient(
                                                            0.0,
                                                            linear_color_stop(gpui::rgba(0x0D0D0FF2), 0.0),
                                                            linear_color_stop(gpui::rgba(0x0D0D0F00), 1.0),
                                                        )),
                                                )
                                                // Top-right Heart & Check circles (fixed size + floating glow/grow)
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .top(px(10.))
                                                        .right(px(10.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        // Take it off this row; shown on hover.
                                                        .when(emphasis > 0.02, |d| {
                                                            d.child(remove_from_row_button(
                                                                remove_key,
                                                                row,
                                                                item.clone(),
                                                                st_remove,
                                                                circle_sz,
                                                                circle_icon_sz,
                                                                1.5 * metrics.scale,
                                                                emphasis,
                                                            ))
                                                        })
                                                        .child({
                                                            let fk = fav_key.clone();
                                                            div()
                                                                .id(SharedString::from(fav_key))
                                                                .cursor(CursorStyle::PointingHand)
                                                                .relative()
                                                                .size(px(circle_sz))
                                                                .on_hover(move |hovered, window, cx| {
                                                                    transitions::set_target(
                                                                        &fk,
                                                                        if *hovered { 1.0 } else { 0.0 },
                                                                        165,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .on_click(move |_, _, cx| {
                                                                    cx.stop_propagation();
                                                                    st_fav.update(cx, |s, cx| {
                                                                        s.toggle_favorite((*item_fav).clone(), cx);
                                                                    });
                                                                })
                                                                .child(hover_pill_layer(
                                                                    fav_t,
                                                                    1.5 * metrics.scale,
                                                                    radii::pill(),
                                                                    if is_fav {
                                                                        lerp_hsla(colors::rose_tint(), gpui::rgba(0xF43F5E44).into(), fav_t)
                                                                    } else {
                                                                        lerp_hsla(gpui::rgba(0x0000008A).into(), gpui::rgba(0xFFFFFF2A).into(), fav_t)
                                                                    },
                                                                    if is_fav {
                                                                        colors::rose_border()
                                                                    } else {
                                                                        lerp_hsla(colors::border_medium(), colors::white(), fav_t)
                                                                    },
                                                                    if is_fav { colors::rose() } else { colors::white() },
                                                                    0.9,
                                                                ))
                                                                .child(icon(
                                                                    if is_fav {
                                                                        IconName::HeartFilled
                                                                    } else {
                                                                        IconName::Heart
                                                                    },
                                                                    circle_icon_sz,
                                                                    if is_fav {
                                                                        colors::rose()
                                                                    } else {
                                                                        colors::white()
                                                                    },
                                                                ))
                                                        })
                                                        .child({
                                                            let wk = watch_key.clone();
                                                            div()
                                                                .id(SharedString::from(watch_key))
                                                                .cursor(CursorStyle::PointingHand)
                                                                .relative()
                                                                .size(px(circle_sz))
                                                                .on_hover(move |hovered, window, cx| {
                                                                    transitions::set_target(
                                                                        &wk,
                                                                        if *hovered { 1.0 } else { 0.0 },
                                                                        165,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .on_click(move |_, _, cx| {
                                                                    cx.stop_propagation();
                                                                    st_watch.update(cx, |s, cx| {
                                                                        s.toggle_watched((*item_watch).clone(), cx);
                                                                    });
                                                                })
                                                                .child(hover_pill_layer(
                                                                    watch_t,
                                                                    1.5 * metrics.scale,
                                                                    radii::pill(),
                                                                    if is_played {
                                                                        lerp_hsla(colors::emerald_tint(), gpui::rgba(0x10B98144).into(), watch_t)
                                                                    } else {
                                                                        lerp_hsla(gpui::rgba(0x0000008A).into(), gpui::rgba(0xFFFFFF2A).into(), watch_t)
                                                                    },
                                                                    if is_played {
                                                                        colors::emerald_border()
                                                                    } else {
                                                                        lerp_hsla(colors::border_medium(), colors::white(), watch_t)
                                                                    },
                                                                    if is_played { colors::emerald_light() } else { colors::white() },
                                                                    0.9,
                                                                ))
                                                                .child(icon(
                                                                    IconName::Check,
                                                                    circle_icon_sz,
                                                                    if is_played {
                                                                        colors::emerald_light()
                                                                    } else {
                                                                        colors::white()
                                                                    },
                                                                ))
                                                        }),
                                                )
                                                // Hover Play button
                                                .when(emphasis > 0.02, |d| {
                                                    let pk = play_key.clone();
                                                    d.child(
                                                        div()
                                                            .absolute()
                                                            .inset_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .opacity(emphasis)
                                                            .child(
                                                                div()
                                                                    .id(SharedString::from(play_key))
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .relative()
                                                                    .size(px(base_play))
                                                                    .on_hover(move |hovered, window, cx| {
                                                                        transitions::set_target(
                                                                            &pk,
                                                                            if *hovered { 1.0 } else { 0.0 },
                                                                            165,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    })
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .on_click(move |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                        st_play.update(cx, |s, cx| {
                                                                            s.play_item((*item_play).clone(), None, None, None, true, cx);
                                                                        });
                                                                    })
                                                                    .child(hover_pill_layer(
                                                                        play_t.max(emphasis * 0.45),
                                                                        2.5 * metrics.scale,
                                                                        radii::pill(),
                                                                        lerp_hsla(colors::white(), gpui::rgb(0xF6F6FB).into(), play_t),
                                                                        colors::white(),
                                                                        colors::white(),
                                                                        1.1,
                                                                    ))
                                                                    .child(icon(
                                                                        IconName::PlayFilled,
                                                                        play_icon_sz,
                                                                        colors::black(),
                                                                    )),
                                                            ),
                                                    )
                                                })
                                                // Bottom progress track & remaining minutes
                                                .when(show_progress, |d| {
                                                    d.child(
                                                        div()
                                                            .absolute()
                                                            .bottom(px(metrics.s(10.)))
                                                            .left(px(metrics.s(12.)))
                                                            .right(px(metrics.s(12.)))
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(metrics.s(5.)))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .text_size(px(metrics.t(11.)))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(gpui::rgba(0xFFFFFFD6))
                                                                    .child(trf("{}m left", &[&rem_mins]))
                                                                    .child(format!("{:.0}%", pct)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .h(px(metrics.s(3.5)))
                                                                    .rounded(radii::pill())
                                                                    .bg(gpui::rgba(0xFFFFFF38))
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(gpui::relative(pct / 100.0))
                                                                            .rounded(radii::pill())
                                                                            .bg(if colors::accent() == colors::white() {
                                                                                colors::white()
                                                                            } else {
                                                                                colors::accent()
                                                                            }),
                                                                    ),
                                                            ),
                                                    )
                                                })
                                                // Outer border overlay
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .inset_0()
                                                        .rounded(radii::media_card())
                                                        .border_1()
                                                        .border_color(lerp_hsla(
                                                            colors::border_faint(),
                                                            colors::accent(),
                                                            card_t * 0.65,
                                                        )),
                                                ),
                                        ),
                                )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .px(px(2.))
                                .child(
                                    div()
                                        .text_size(px(metrics.card_title_px))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::text_primary())
                                        .truncate()
                                        .child(ellipsis(item.title.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(px(metrics.card_sub_px))
                                        .text_color(colors::text_muted())
                                        .truncate()
                                        .child(ellipsis(subtitle)),
                                ),
                        )
                        .into_any_element()
                    },
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{HomeRow, combined_home_items, landscape_thumbnail_urls};
    use crate::backend::models::MediaItem;

    fn test_item(id: &str, server_id: &str) -> MediaItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": id,
            "year": 0,
            "rating": "",
            "resolution": "",
            "audioCodec": "",
            "durationMinutes": 0,
            "overview": "",
            "genres": [],
            "backdropUrl": "",
            "posterUrl": "",
            "directPlaySupported": true,
            "originServerId": server_id,
        }))
        .expect("deserialize test media item")
    }

    #[test]
    fn combined_home_row_appends_next_up_and_keeps_removal_rows() {
        let continue_watching = vec![test_item("resuming", "server")];
        let next_up = vec![
            test_item("resuming", "server"),
            test_item("up-next", "server"),
        ];

        let (items, rows) = combined_home_items(&continue_watching, &next_up);

        assert_eq!(
            items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["resuming", "up-next"]
        );
        assert_eq!(rows, vec![HomeRow::ContinueWatching, HomeRow::NextUp]);
    }

    #[test]
    fn landscape_thumbnail_prefers_episode_thumb_and_skips_series_poster_duplicate() {
        let mut ep = MediaItem {
            origin_user_id: None,
            id: "ep1".into(),
            title: "Currahee".into(),
            series_title: Some("Band of Brothers".into()),
            series_id: Some("series1".into()),
            season_id: None,
            season_number: Some(1),
            episode_number: Some(1),
            album_artist: None,
            year: 2001,
            rating: "TV-MA".into(),
            resolution: "1080p".into(),
            audio_codec: String::new(),
            duration_minutes: 70,
            playback_position_seconds: Some(0),
            total_duration_seconds: Some(4200),
            overview: String::new(),
            tagline: None,
            original_title: None,
            genres: vec![],
            backdrop_url: "http://jf/Items/series1/Images/Backdrop/0?maxWidth=1920".into(),
            poster_url: "http://jf/Items/ep1/Images/Primary?maxWidth=340".into(),
            thumb_url: Some("http://jf/Items/ep1/Images/Primary?maxWidth=800".into()),
            logo_url: None,
            parent_thumb_item_id: None,
            parent_thumb_image_tag: None,
            is_played: Some(false),
            is_favorite: Some(false),
            direct_play_supported: true,
            media_type: Some("Episode".into()),
            stream_url: None,
            media_sources: None,
            media_streams: None,
            people: None,
            community_rating: Some(8.1),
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
        };

        let (thumb, fb) = landscape_thumbnail_urls(&ep);
        assert_eq!(thumb, "http://jf/Items/ep1/Images/Primary?maxWidth=800");
        assert_eq!(fb, "http://jf/Items/ep1/Images/Primary?maxWidth=340");

        // When episode has no still/thumb of its own, normalizer puts series Primary poster
        // into both `poster_url` and `thumb_url` — prefer 16:9 `backdrop_url` instead.
        ep.poster_url = "http://jf/Items/series1/Images/Primary?maxWidth=340".into();
        ep.thumb_url = Some(ep.poster_url.clone());
        let (thumb2, fb2) = landscape_thumbnail_urls(&ep);
        assert_eq!(
            thumb2,
            "http://jf/Items/series1/Images/Backdrop/0?maxWidth=1920"
        );
        assert_eq!(fb2, "http://jf/Items/series1/Images/Primary?maxWidth=340");
    }
}
