use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    CursorStyle, Entity, IntoElement, MouseButton, SharedString, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};
use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;

use crate::ui::app_state::{ContextMenuState, CrustyFinState};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    DisplayMetrics, colors, format_duration_colon, hover_glow, hover_pill_layer, lerp_hsla, radii,
};
use crate::ui::transitions;
use crate::ui::widgets::cover_image::cover_img;
use crate::ui::widgets::text_input::TextInput;

pub fn render_youtube_catalog(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    search_input: &Entity<TextInput>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let q = state.youtube_search.trim().to_lowercase();
    let filtered: Vec<_> = state
        .youtube_catalog
        .iter()
        .filter(|m| q.is_empty() || m.title.to_lowercase().contains(&q))
        .cloned()
        .collect();

    let cols = metrics.wide_cols;
    let wide_h = metrics.wide_card_h.round();
    let pad_x = metrics.page_pad_x;
    let top_pad = metrics.nav_height + 16.0;
    let title_px = metrics.section_title_px + 4.0;
    let card_title_px = metrics.card_title_px;
    let card_sub_px = metrics.card_sub_px;
    let ui_scale = metrics.scale;

    div()
        .w_full()
        .pt(px(top_pad))
        .pb(px(48.))
        .px(px(pad_x))
        .flex()
        .flex_col()
        .gap(px(22.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon(IconName::Video, 24., colors::red()))
                        .child(
                            div()
                                .text_size(px(title_px))
                                .font_weight(gpui::FontWeight::BLACK)
                                .text_color(colors::text_primary())
                                .child(tr("YouTube Archive")),
                        )
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(13.)))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(colors::text_muted())
                                .child(trf("{} videos", &[&filtered.len()])),
                        ),
                )
                .child(
                    div()
                        .w(px(260.))
                        .min_h(px(36.))
                        .px(px(12.))
                        .rounded(radii::pill())
                        .bg(colors::surface())
                        .border_1()
                        .border_color(colors::border_subtle())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(IconName::Search, 14., colors::text_muted()))
                        .child(div().flex_1().h_full().flex().items_center().child(search_input.clone())),
                ),
        )
        .map(|col| {
            if filtered.is_empty()
                && state.youtube_catalog.is_empty()
                && (state.is_loading_content || state.is_initializing)
            {
                col.child(
                    crate::ui::components::loading_skeleton::render_wide_grid_skeleton(
                        "yt-skel", metrics, 2,
                    ),
                )
            } else if filtered.is_empty() {
                col.child(
                    div()
                        .py(px(72.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(icon(IconName::Video, 32., colors::text_subtle()))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(15.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .child(tr("No YouTube videos found")),
                        ),
                )
            } else {
                col.child(
                    div()
                        .grid()
                        .grid_cols(cols)
                        .gap(px(18.))
                        .children(filtered.into_iter().map(|vid| {
                            let st_open = entity.clone();
                            let st_play = entity.clone();
                            let st_fav = entity.clone();
                            let st_watch = entity.clone();
                            let st_ctx = entity.clone();
                            let vid_open = vid.clone();
                            let vid_play = vid.clone();
                            let vid_fav = vid.clone();
                            let vid_watch = vid.clone();
                            let vid_ctx = vid.clone();

                            let thumb = vid
                                .thumb_url
                                .clone()
                                .filter(|u| !u.is_empty())
                                .or_else(|| {
                                    (!vid.backdrop_url.is_empty())
                                        .then(|| vid.backdrop_url.clone())
                                })
                                .unwrap_or_else(|| vid.poster_url.clone());
                            let fallback_thumb = vid.poster_url.clone();
                            let yt_img_id = SharedString::from(format!("yt-img-{}", vid.id));
                            let is_fav = vid.is_favorite.unwrap_or(false);
                            let is_played = vid.is_played.unwrap_or(false);
                            let dur_str = format_duration_colon(
                                vid.total_duration_seconds
                                    .filter(|&s| s > 0)
                                    .unwrap_or_else(|| vid.duration_minutes.max(0).saturating_mul(60)),
                            );
                            let card_id_str = format!("yt-card-{}", vid.id);
                            let card_key_hover = card_id_str.clone();
                            let play_key = format!("yt-play-{}", vid.id);
                            let fav_key = format!("yt-fav-{}", vid.id);
                            let fav_key_h = fav_key.clone();
                            let watch_key = format!("yt-watch-{}", vid.id);
                            let watch_key_h = watch_key.clone();
                            let card_hover_t = transitions::is_hover_animated(&card_id_str);
                            let play_hover_t = transitions::is_hover_animated(&play_key);
                            let fav_hover_t = transitions::is_hover_animated(&fav_key);
                            let watch_hover_t = transitions::is_hover_animated(&watch_key);
                            let grow = 3.5 * ui_scale * card_hover_t;
                            let border_col = lerp_hsla(
                                colors::border_faint(),
                                colors::accent(),
                                card_hover_t,
                            );

                            div()
                                .id(SharedString::from(format!("yt-wrap-{}", vid.id)))
                                .flex()
                                .flex_col()
                                .gap(px(10.0 * ui_scale))
                                .child(
                                    div()
                                        .id(SharedString::from(card_id_str))
                                        .cursor(CursorStyle::PointingHand)
                                        .relative()
                                        .w_full()
                                        .h(px(wide_h))
                                        .on_hover(move |hovered, window, cx| {
                                            transitions::set_target(
                                                &card_key_hover,
                                                if *hovered { 1.0 } else { 0.0 },
                                                175,
                                                window,
                                                cx,
                                            );
                                        })
                                        .on_click(move |_, _, cx| {
                                            st_open.update(cx, |s, cx| s.open_details(vid_open.clone(), cx));
                                        })
                                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                            cx.stop_propagation();
                                            let pos = ev.position;
                                            st_ctx.update(cx, |s, cx| {
                                                s.context_menu = Some(ContextMenuState {
                                                    item: vid_ctx.clone(),
                                                    position: pos,
                                                });
                                                cx.notify();
                                            });
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(-grow))
                                                .bottom(px(-grow))
                                                .left(px(-grow))
                                                .right(px(-grow))
                                                .rounded(radii::media_card())
                                                .bg(colors::card_placeholder())
                                                .shadow(hover_glow(
                                                    colors::hover_glow(),
                                                    card_hover_t,
                                                    0.34,
                                                ))
                                                .child(
                                                    div()
                                                        .relative()
                                                        .size_full()
                                                        .rounded(radii::media_card())
                                                        .overflow_hidden()
                                                        .child(
                                                            cover_img(yt_img_id, thumb)
                                                                .rounded(radii::media_card())
                                                                .with_fallback_uri(fallback_thumb),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .bottom_0()
                                                                .left_0()
                                                                .right_0()
                                                                .h(px(64.))
                                                                .bg(linear_gradient(
                                                                    0.0,
                                                                    linear_color_stop(gpui::rgba(0x0D0D0FE8), 0.0),
                                                                    linear_color_stop(gpui::rgba(0x0D0D0F00), 1.0),
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .inset_0()
                                                                .rounded(radii::media_card())
                                                                .border_1()
                                                                .border_color(border_col),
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
                                                                .text_size(px(crate::ui::theme::ft(10.)))
                                                                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                                .text_color(colors::black())
                                                                .child("YouTube"),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .top(px(10.))
                                                                .right(px(10.))
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(fav_key))
                                                                        .relative()
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .size(px(26.))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .on_hover(move |hovered, window, cx| {
                                                                            transitions::set_target(
                                                                                &fav_key_h,
                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                165,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        })
                                                                        .on_click(move |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                            st_fav.update(cx, |s, cx| {
                                                                                s.toggle_favorite(vid_fav.clone(), cx);
                                                                            });
                                                                        })
                                                                        .child(hover_pill_layer(
                                                                            fav_hover_t,
                                                                            1.5 * ui_scale,
                                                                            radii::pill(),
                                                                            if is_fav {
                                                                                colors::rose_tint()
                                                                            } else {
                                                                                lerp_hsla(
                                                                                    gpui::rgba(0x0000008A).into(),
                                                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                                                    fav_hover_t,
                                                                                )
                                                                            },
                                                                            if is_fav {
                                                                                colors::rose_border()
                                                                            } else {
                                                                                lerp_hsla(
                                                                                    colors::border_medium(),
                                                                                    colors::border_strong(),
                                                                                    fav_hover_t,
                                                                                )
                                                                            },
                                                                            if is_fav {
                                                                                colors::rose()
                                                                            } else {
                                                                                colors::white()
                                                                            },
                                                                            if is_fav { 0.32 } else { 0.22 },
                                                                        ))
                                                                        .child(icon(
                                                                            if is_fav {
                                                                                IconName::HeartFilled
                                                                            } else {
                                                                                IconName::Heart
                                                                            },
                                                                            12.,
                                                                            if is_fav {
                                                                                colors::rose()
                                                                            } else {
                                                                                colors::white()
                                                                            },
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(watch_key))
                                                                        .relative()
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .size(px(26.))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .on_hover(move |hovered, window, cx| {
                                                                            transitions::set_target(
                                                                                &watch_key_h,
                                                                                if *hovered { 1.0 } else { 0.0 },
                                                                                165,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        })
                                                                        .on_click(move |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                            st_watch.update(cx, |s, cx| {
                                                                                s.toggle_watched(vid_watch.clone(), cx);
                                                                            });
                                                                        })
                                                                        .child(hover_pill_layer(
                                                                            watch_hover_t,
                                                                            1.5 * ui_scale,
                                                                            radii::pill(),
                                                                            if is_played {
                                                                                colors::emerald_tint()
                                                                            } else {
                                                                                lerp_hsla(
                                                                                    gpui::rgba(0x0000008A).into(),
                                                                                    gpui::rgba(0xFFFFFF2A).into(),
                                                                                    watch_hover_t,
                                                                                )
                                                                            },
                                                                            if is_played {
                                                                                colors::emerald_border()
                                                                            } else {
                                                                                lerp_hsla(
                                                                                    colors::border_medium(),
                                                                                    colors::border_strong(),
                                                                                    watch_hover_t,
                                                                                )
                                                                            },
                                                                            if is_played {
                                                                                colors::emerald_light()
                                                                            } else {
                                                                                colors::white()
                                                                            },
                                                                            if is_played { 0.32 } else { 0.22 },
                                                                        ))
                                                                        .child(icon(
                                                                            IconName::Check,
                                                                            12.,
                                                                            if is_played {
                                                                                colors::emerald_light()
                                                                            } else {
                                                                                colors::white()
                                                                            },
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .bottom(px(10.))
                                                                .right(px(10.))
                                                                .px(px(7.))
                                                                .py(px(2.))
                                                                .rounded(px(5.))
                                                                .bg(gpui::rgba(0x000000B3))
                                                                .font_family(crate::ui::theme::FONT_MONO)
                                                                .text_size(px(crate::ui::theme::ft(10.)))
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(colors::white())
                                                                .child(dur_str),
                                                        )
                                                        .when(card_hover_t > 0.02, |ov| {
                                                            let play_alpha = card_hover_t * 0.96;
                                                            let btn_t = (card_hover_t * 0.2 + play_hover_t * 0.8)
                                                                .clamp(0.0, 1.0);
                                                            let play_key_h = play_key.clone();
                                                            ov.child(
                                                                div()
                                                                    .absolute()
                                                                    .inset_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .opacity(play_alpha)
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(play_key))
                                                                            .relative()
                                                                            .cursor(CursorStyle::PointingHand)
                                                                            .size(px(40.0 * ui_scale))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .on_hover(move |hovered, window, cx| {
                                                                                transitions::set_target(
                                                                                    &play_key_h,
                                                                                    if *hovered { 1.0 } else { 0.0 },
                                                                                    165,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            })
                                                                            .on_click(move |_, _, cx| {
                                                                                cx.stop_propagation();
                                                                                st_play.update(cx, |s, cx| {
                                                                                    s.play_item(vid_play.clone(), None, None, None, true, cx);
                                                                                });
                                                                            })
                                                                            .child(hover_pill_layer(
                                                                                btn_t,
                                                                                3.0 * ui_scale,
                                                                                radii::pill(),
                                                                                colors::white(),
                                                                                colors::white(),
                                                                                colors::white(),
                                                                                0.42,
                                                                            ))
                                                                            .child(icon(IconName::PlayFilled, 17., colors::black())),
                                                                    ),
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
                                                .child(ellipsis(vid.title)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(card_sub_px))
                                                .text_color(colors::text_muted())
                                                .child(tr("YouTube Video")),
                                        ),
                                )
                        })),
                )
            }
        })
}
