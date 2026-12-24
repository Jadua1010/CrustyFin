#![allow(dead_code)]

use crate::i18n::trf;
use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    CursorStyle, Entity, IntoElement, MouseButton, SharedString, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};

use crate::backend::{
    downloads::{DownloadStatus, OfflineDownload},
    models::MediaItem,
};
use crate::ui::app_state::{ContextMenuState, CrustyFinState};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{colors, hover_glow, hover_pill_layer, lerp_f32, lerp_hsla, radii};
use crate::ui::transitions;
use crate::ui::widgets::cover_image::cover_img;
use crate::ui::widgets::hover_info::{self, HoverInfo};

thread_local! {
    static SERVER_BADGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether cards name the server a title is on: set while the Unified Library shows several
/// servers.
pub fn set_server_badges(on: bool) {
    SERVER_BADGES.with(|c| c.set(on));
}

/// The server line for `item`'s card: its server's name, or how many servers hold it. `None`
/// with a single server.
pub fn server_badge(item: &MediaItem) -> Option<String> {
    if !SERVER_BADGES.with(std::cell::Cell::get) {
        return None;
    }
    match item.server_count() {
        n if n > 1 => Some(trf("{} servers", &[&n])),
        _ => item.origin_server_name.clone().filter(|s| !s.is_empty()),
    }
}

pub fn render_poster_card(
    item: &MediaItem,
    id_prefix: &str,
    fixed_width: Option<f32>,
    card_height: f32,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    render_poster_card_scaled(
        item,
        id_prefix,
        fixed_width,
        card_height,
        14.0,
        11.5,
        1.0,
        entity,
    )
}

pub fn render_poster_card_scaled(
    item: &MediaItem,
    id_prefix: &str,
    fixed_width: Option<f32>,
    card_height: f32,
    title_px: f32,
    sub_px: f32,
    ui_scale: f32,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    render_poster_card_with_info(
        item,
        id_prefix,
        fixed_width,
        card_height,
        title_px,
        sub_px,
        ui_scale,
        entity,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_poster_card_scaled_with_download(
    item: &MediaItem,
    id_prefix: &str,
    fixed_width: Option<f32>,
    card_height: f32,
    title_px: f32,
    sub_px: f32,
    ui_scale: f32,
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    render_poster_card_with_info_options(
        item,
        id_prefix,
        fixed_width,
        card_height,
        title_px,
        sub_px,
        ui_scale,
        entity,
        None,
        state.download_for_item(item).cloned(),
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_poster_card_with_info_and_download(
    item: &MediaItem,
    id_prefix: &str,
    fixed_width: Option<f32>,
    card_height: f32,
    title_px: f32,
    sub_px: f32,
    ui_scale: f32,
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    info: Option<&HoverInfo>,
) -> impl IntoElement {
    render_poster_card_with_info_options(
        item,
        id_prefix,
        fixed_width,
        card_height,
        title_px,
        sub_px,
        ui_scale,
        entity,
        info,
        state.download_for_item(item).cloned(),
        true,
    )
}

/// A poster card that, with `info`, opens the synopsis and languages beside it when the pointer
/// rests on it (Home's rows).
#[allow(clippy::too_many_arguments)]
pub fn render_poster_card_with_info(
    item: &MediaItem,
    id_prefix: &str,
    fixed_width: Option<f32>,
    card_height: f32,
    title_px: f32,
    sub_px: f32,
    ui_scale: f32,
    entity: Entity<CrustyFinState>,
    info: Option<&HoverInfo>,
) -> impl IntoElement {
    render_poster_card_with_info_options(
        item,
        id_prefix,
        fixed_width,
        card_height,
        title_px,
        sub_px,
        ui_scale,
        entity,
        info,
        None,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_poster_card_with_info_options(
    item: &MediaItem,
    id_prefix: &str,
    fixed_width: Option<f32>,
    card_height: f32,
    title_px: f32,
    sub_px: f32,
    ui_scale: f32,
    entity: Entity<CrustyFinState>,
    info: Option<&HoverInfo>,
    download: Option<OfflineDownload>,
    show_download: bool,
) -> impl IntoElement {
    let item_id = item.ui_key();
    let title = item.title.clone();
    let poster_url = item.poster_url.clone();
    let is_fav = item.is_favorite.unwrap_or(false);
    let is_played = item.is_played.unwrap_or(false);
    let year = item.year;
    let resolution = item.resolution.clone();
    let server = server_badge(item);
    let has_meta = year > 0 || !resolution.is_empty();
    let card_id_str = format!("{}-card-{}", id_prefix, item_id);
    let fav_key = format!("{}-fav-{}", id_prefix, item_id);
    let watch_key = format!("{}-watch-{}", id_prefix, item_id);
    let play_key = format!("{}-play-{}", id_prefix, item_id);
    let download_key = format!("{}-download-{}", id_prefix, item_id);
    let downloadable = item.media_type.as_deref().is_some_and(|kind| {
        kind.eq_ignore_ascii_case("Movie") || kind.eq_ignore_ascii_case("Episode")
    });
    let download_status = download.as_ref().map(|entry| entry.status);
    let download_id = download.as_ref().map(|entry| entry.id.clone());
    let download_progress = download.as_ref().and_then(OfflineDownload::progress_pct);

    let card_hover_t = transitions::is_hover_animated(&card_id_str);
    let fav_hover_t = transitions::is_hover_animated(&fav_key);
    let watch_hover_t = transitions::is_hover_animated(&watch_key);
    let play_hover_t = transitions::is_hover_animated(&play_key);
    let download_hover_t = transitions::is_hover_animated(&download_key);
    let emphasis_t = card_hover_t;

    let base_play_sz = 44.0 * ui_scale;
    let card_grow = lerp_f32(0.0, 4.0 * ui_scale, card_hover_t);
    let circle_sz = 26.0 * ui_scale;
    let badge_icon_sz = 12.0 * ui_scale;

    let hover_item = std::rc::Rc::new(item.clone());
    let hover_state = entity.clone();
    let item_for_details = hover_item.clone();
    let item_for_play = hover_item.clone();
    let item_for_download = hover_item.clone();
    let item_for_fav = hover_item.clone();
    let item_for_watch = hover_item.clone();
    let item_for_ctx = hover_item.clone();
    let st_play = entity.clone();
    let st_download = entity.clone();
    let st_fav = entity.clone();
    let st_watch = entity.clone();
    let st_ctx = entity.clone();
    let st_open = entity;

    div()
        .id(SharedString::from(format!(
            "{}-wrap-{}",
            id_prefix, item_id
        )))
        .when_some(fixed_width, |d, w| d.w(px(w)).flex_shrink_0())
        .when(fixed_width.is_none(), |d| d.w_full())
        .flex()
        .flex_col()
        .gap(px((10.0 * ui_scale).round()))
        .child({
            let card_hover_key = card_id_str.clone();
            let info_on = info.is_some();
            let info_children = hover_info::attach(&card_id_str, item, info);
            let card_id = SharedString::from(card_id_str);
            div()
                .relative()
                .w_full()
                .h(px(card_height.round()))
                .children(info_children)
                .child(
                    div()
                        .id(card_id)
                        .cursor(CursorStyle::PointingHand)
                        .absolute()
                        .top(px(-card_grow))
                        .bottom(px(-card_grow))
                        .left(px(-card_grow))
                        .right(px(-card_grow))
                        .rounded(radii::media_card())
                        .bg(colors::card_placeholder())
                        .shadow(hover_glow(colors::hover_glow(), card_hover_t, 1.0))
                        .on_hover(move |hovered, window, cx| {
                            crate::ui::artwork::card_hover(&hover_state, &hover_item, *hovered, cx);
                            if info_on {
                                hover_info::card_hovered(&card_hover_key, *hovered, window, cx);
                            }
                            transitions::set_target(
                                &card_hover_key,
                                if *hovered { 1.0 } else { 0.0 },
                                175,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st_open.update(cx, |s, cx| {
                                s.open_details((*item_for_details).clone(), cx)
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            st_ctx.update(cx, |s, cx| {
                                s.context_menu = Some(ContextMenuState {
                                    item: (*item_for_ctx).clone(),
                                    position: pos,
                                });
                                cx.notify();
                            });
                        }),
                )
                .child(
                    div()
                        .relative()
                        .size_full()
                        .rounded(radii::media_card())
                        .overflow_hidden()
                        .when(!poster_url.is_empty(), |d| {
                            let fb_title = title.clone();
                            d.child(
                                cover_img(
                                    SharedString::from(format!("{}-img-{}", id_prefix, item_id)),
                                    poster_url.clone(),
                                )
                                .rounded(radii::media_card())
                                .with_fallback(move || {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .p(px(12.))
                                        .text_size(px(crate::ui::theme::ft(12.)))
                                        .text_color(colors::text_subtle())
                                        .child(fb_title.clone())
                                        .into_any_element()
                                }),
                            )
                        })
                        .when(poster_url.is_empty(), |d| {
                            d.child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .p(px(12.))
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .text_color(colors::text_subtle())
                                    .child(title.clone()),
                            )
                        })
                        // Subtle hover darken & bottom gradient overlay
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(radii::media_card())
                                .bg(gpui::rgba(0x00000044))
                                .opacity(emphasis_t * 0.75),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(80.))
                                .rounded_b(radii::media_card())
                                .bg(linear_gradient(
                                    0.0,
                                    linear_color_stop(gpui::rgba(0x0D0D0FF5), 0.0),
                                    linear_color_stop(gpui::rgba(0x0D0D0F00), 1.0),
                                )),
                        )
                        // Top-right Favorite & Watched circles with smooth hover scale & glow
                        .child(
                            div()
                                .absolute()
                                .top(px(10.))
                                .right(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(show_download && downloadable, |row| {
                                    let hover_key = download_key.clone();
                                    let status = download_status;
                                    let id = download_id.clone();
                                    let progress = download_progress;
                                    let download_color = match status {
                                        Some(DownloadStatus::Complete) => colors::emerald_light(),
                                        Some(DownloadStatus::Failed) => colors::rose(),
                                        Some(s) if s.is_active() => colors::accent(),
                                        _ => colors::white(),
                                    };
                                    let download_icon = if status == Some(DownloadStatus::Complete)
                                    {
                                        IconName::CheckCircle2
                                    } else {
                                        IconName::CloudDownload
                                    };
                                    row.child(
                                        div()
                                            .id(SharedString::from(download_key.clone()))
                                            .cursor(CursorStyle::PointingHand)
                                            .relative()
                                            .size(px(circle_sz))
                                            .border_1()
                                            .border_color(match status {
                                                Some(s) if s.is_active() => colors::accent(),
                                                Some(DownloadStatus::Complete) => {
                                                    colors::emerald_border()
                                                }
                                                _ => colors::border_medium(),
                                            })
                                            .rounded(radii::pill())
                                            .on_hover(move |hovered, window, cx| {
                                                transitions::set_target(
                                                    &hover_key,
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
                                                st_download.update(cx, |s, cx| {
                                                    match (id.as_deref(), status) {
                                                        (
                                                            Some(_id),
                                                            Some(DownloadStatus::Complete),
                                                        ) => s.select_nav_view("downloads", cx),
                                                        (Some(id), Some(status))
                                                            if status.is_active() =>
                                                        {
                                                            s.cancel_download(id, cx)
                                                        }
                                                        _ => s.start_download(
                                                            (*item_for_download).clone(),
                                                            cx,
                                                        ),
                                                    }
                                                });
                                            })
                                            .child(hover_pill_layer(
                                                download_hover_t,
                                                1.5 * ui_scale,
                                                radii::pill(),
                                                lerp_hsla(
                                                    gpui::rgba(0x00000088).into(),
                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                    download_hover_t,
                                                ),
                                                lerp_hsla(
                                                    colors::border_medium(),
                                                    download_color,
                                                    download_hover_t,
                                                ),
                                                download_color,
                                                0.9,
                                            ))
                                            .child(
                                                if let Some(pct) = progress.filter(|_| {
                                                    status.is_some_and(DownloadStatus::is_active)
                                                }) {
                                                    div()
                                                        .text_size(px(crate::ui::theme::ft(8.0)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::white())
                                                        .child(format!("{pct}%"))
                                                        .into_any_element()
                                                } else {
                                                    icon(
                                                        download_icon,
                                                        badge_icon_sz,
                                                        download_color,
                                                    )
                                                    .into_any_element()
                                                },
                                            ),
                                    )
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
                                                s.toggle_favorite((*item_for_fav).clone(), cx);
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            fav_hover_t,
                                            1.5 * ui_scale,
                                            radii::pill(),
                                            if is_fav {
                                                lerp_hsla(
                                                    colors::rose_tint(),
                                                    gpui::rgba(0xF43F5E44).into(),
                                                    fav_hover_t,
                                                )
                                            } else {
                                                lerp_hsla(
                                                    gpui::rgba(0x00000088).into(),
                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                    fav_hover_t,
                                                )
                                            },
                                            if is_fav {
                                                colors::rose_border()
                                            } else {
                                                lerp_hsla(
                                                    colors::border_medium(),
                                                    colors::white(),
                                                    fav_hover_t,
                                                )
                                            },
                                            if is_fav {
                                                colors::rose()
                                            } else {
                                                colors::white()
                                            },
                                            0.9,
                                        ))
                                        .child(icon(
                                            if is_fav {
                                                IconName::HeartFilled
                                            } else {
                                                IconName::Heart
                                            },
                                            badge_icon_sz,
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
                                                s.toggle_watched((*item_for_watch).clone(), cx);
                                            });
                                        })
                                        .child(hover_pill_layer(
                                            watch_hover_t,
                                            1.5 * ui_scale,
                                            radii::pill(),
                                            if is_played {
                                                lerp_hsla(
                                                    colors::emerald_tint(),
                                                    gpui::rgba(0x10B98144).into(),
                                                    watch_hover_t,
                                                )
                                            } else {
                                                lerp_hsla(
                                                    gpui::rgba(0x00000088).into(),
                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                    watch_hover_t,
                                                )
                                            },
                                            if is_played {
                                                colors::emerald_border()
                                            } else {
                                                lerp_hsla(
                                                    colors::border_medium(),
                                                    colors::white(),
                                                    watch_hover_t,
                                                )
                                            },
                                            if is_played {
                                                colors::emerald_light()
                                            } else {
                                                colors::white()
                                            },
                                            0.9,
                                        ))
                                        .child(icon(
                                            IconName::Check,
                                            badge_icon_sz,
                                            if is_played {
                                                colors::emerald_light()
                                            } else {
                                                colors::white()
                                            },
                                        ))
                                }),
                        )
                        // Hover centered Play circle with smooth opacity + glow
                        .when(emphasis_t > 0.02, |d| {
                            let pk = play_key.clone();
                            d.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(emphasis_t)
                                    .child(
                                        div()
                                            .id(SharedString::from(play_key))
                                            .cursor(CursorStyle::PointingHand)
                                            .relative()
                                            .size(px(base_play_sz))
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
                                                    s.play_item(
                                                        (*item_for_play).clone(),
                                                        None,
                                                        None,
                                                        None,
                                                        true,
                                                        cx,
                                                    );
                                                });
                                            })
                                            .child(hover_pill_layer(
                                                play_hover_t.max(emphasis_t * 0.45),
                                                2.5 * ui_scale,
                                                radii::pill(),
                                                lerp_hsla(
                                                    colors::white(),
                                                    gpui::rgb(0xF6F6FB).into(),
                                                    play_hover_t,
                                                ),
                                                colors::white(),
                                                colors::white(),
                                                1.1,
                                            ))
                                            .child(icon(
                                                IconName::PlayFilled,
                                                17.0 * ui_scale,
                                                colors::black(),
                                            )),
                                    ),
                            )
                        })
                        // Crisp outer border ring overlay
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(radii::media_card())
                                .border_1()
                                .border_color(lerp_hsla(
                                    colors::border_faint(),
                                    colors::accent(),
                                    card_hover_t * 0.65,
                                )),
                        ),
                )
        })
        // Below card: Title + Year • Resolution
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0 * ui_scale))
                .px(px(2.))
                .child(
                    div()
                        .text_size(px(title_px))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::text_primary())
                        .truncate()
                        .child(ellipsis(title)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        // One line tall even when empty: grid rows must all be the same height.
                        .min_h(px(sub_px * 1.618))
                        .gap(px(6.))
                        .text_size(px(sub_px))
                        .text_color(colors::text_muted())
                        .when(year > 0, |r| r.child(year.to_string()))
                        .when(year > 0 && !resolution.is_empty(), |r| r.child("•"))
                        .when(!resolution.is_empty(), |r| r.child(resolution))
                        .when_some(server, |r, server| {
                            r.when(has_meta, |r| r.child("•")).child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(3.0 * ui_scale))
                                    .child(icon(
                                        IconName::Server,
                                        sub_px - 1.0,
                                        colors::text_subtle(),
                                    ))
                                    .child(div().flex_1().min_w_0().child(ellipsis(server))),
                            )
                        }),
                ),
        )
}
