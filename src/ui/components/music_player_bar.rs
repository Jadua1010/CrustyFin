use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, CursorStyle, Entity, Hsla, IntoElement, MouseButton, Pixels, SharedString, div,
    prelude::*, px,
};

use crate::backend::inbuilt_player::PlayerSnapshot;
use crate::ui::app_state::{CrustyFinState, MusicRepeatMode};
use crate::ui::components::inbuilt_player_view::BoundsTracker;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    self, DisplayMetrics, colors, format_duration_colon, hover_glow, hover_pill_layer, lerp_hsla,
    radii, with_alpha,
};
use crate::ui::transitions;
use crate::ui::widgets::cover_image::cover_img;

pub fn music_bar_height(metrics: &DisplayMetrics) -> f32 {
    metrics.s(82.0)
}

#[allow(clippy::too_many_arguments)]
pub fn render_music_player_bar(
    state: &CrustyFinState,
    snap: &PlayerSnapshot,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    vol_bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging_seek: bool,
    dragging_vol: bool,
    seek_hovered: bool,
    vol_hovered: bool,
    on_seek_start: impl Fn(Pixels, &mut gpui::Window, &mut gpui::App) + 'static,
    on_seek_hover: impl Fn(bool, &mut gpui::Window, &mut gpui::App) + 'static,
    on_vol_start: impl Fn(Pixels, &mut gpui::Window, &mut gpui::App) + 'static,
    on_vol_hover: impl Fn(bool, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let Some(mp) = state.music_player.as_ref() else {
        return div().into_any_element();
    };

    let item = &mp.current_item;
    let bar_h = music_bar_height(metrics);
    let art_sz = metrics.s(54.0);
    let pad_x = metrics.s(16.0);
    let max_text_w = (metrics.vw * 0.28 - art_sz - metrics.s(74.0)).max(metrics.s(80.0));
    let fav = item.is_favorite.unwrap_or(false);
    let artist_txt = item
        .album_artist
        .clone()
        .or_else(|| item.artists.as_ref().map(|a| a.join(", ")))
        .or_else(|| item.album.clone())
        .unwrap_or_else(|| tr("Unknown Artist").to_string());

    let dur_secs = if snap.duration_secs > 0.1 {
        snap.duration_secs
    } else {
        item.total_duration_seconds
            .filter(|&s| s > 0)
            .unwrap_or_else(|| item.duration_minutes.max(0).saturating_mul(60)) as f64
    };
    let pos_secs = snap
        .position_secs
        .clamp(0.0, dur_secs.max(snap.position_secs));
    let progress_frac = if dur_secs > 0.1 {
        (pos_secs / dur_secs).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let vol_frac = if snap.muted {
        0.0
    } else {
        (snap.volume / 100.0).clamp(0.0, 1.0) as f32
    };

    let art_primary = if !item.poster_url.is_empty() {
        item.poster_url.clone()
    } else {
        item.backdrop_url.clone()
    };

    let st_art = entity.clone();
    let st_fav = entity.clone();
    let fav_item = item.clone();
    let st_shuf = entity.clone();
    let st_prev = entity.clone();
    let st_play = entity.clone();
    let st_next = entity.clone();
    let st_rep = entity.clone();
    let st_exp = entity.clone();
    let st_queue = entity.clone();
    let st_mute = entity.clone();
    let st_close = entity.clone();

    let thumb_t = transitions::is_hover_animated("mp-thumb-hover");
    let play_btn_t = transitions::is_hover_animated("mp-play-btn");
    let play_circle_sz = metrics.s(36.0);
    let seek_active = seek_hovered || dragging_seek;
    let vol_active = vol_hovered || dragging_vol;
    let seek_track_h = if seek_active {
        metrics.s(5.5)
    } else {
        metrics.s(4.0)
    };
    let vol_track_h = if vol_active {
        metrics.s(5.5)
    } else {
        metrics.s(4.0)
    };

    div()
        .id("music-player-bottom-bar")
        .w_full()
        .h(px(bar_h))
        .flex_shrink_0()
        .px(px(pad_x))
        .bg(colors::nav_scrolled())
        .border_t_1()
        .border_color(colors::border_subtle())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(metrics.s(16.0)))
        // Left: Clickable Album Art Thumbnail + Track Info + Favorite Heart
        .child(
            div()
                .w(gpui::relative(0.28))
                .min_w(px(metrics.s(190.0)))
                .flex()
                .items_center()
                .gap(px(metrics.s(12.0)))
                .child(
                    div()
                        .id("mp-thumb-toggle")
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .size(px(art_sz))
                        .flex_shrink_0()
                        .rounded(radii::control())
                        .bg(colors::card_placeholder())
                        .border_1()
                        .border_color(lerp_hsla(
                            colors::border_subtle(),
                            colors::accent(),
                            if mp.art_expanded { 1.0 } else { thumb_t * 0.7 },
                        ))
                        .overflow_hidden()
                        .on_hover(|hovered, window, cx| {
                            transitions::set_target(
                                "mp-thumb-hover",
                                if *hovered { 1.0 } else { 0.0 },
                                140,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st_art.update(cx, |s, cx| s.music_toggle_art_expanded(cx));
                        })
                        .child(if art_primary.is_empty() {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    IconName::Disc3,
                                    metrics.s(22.0),
                                    colors::text_subtle(),
                                ))
                                .into_any_element()
                        } else {
                            cover_img(
                                SharedString::from(format!("mp-bar-art-{}", item.id)),
                                art_primary,
                            )
                            .rounded(radii::control())
                            .with_fallback_uri(item.backdrop_url.clone())
                            .into_any_element()
                        })
                        .when(thumb_t > 0.05, |th| {
                            th.child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .right(px(4.))
                                    .size(px(metrics.s(18.0)))
                                    .rounded(radii::pill())
                                    .bg(colors::media_scrim(0.75 * thumb_t))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(
                                        if mp.art_expanded {
                                            IconName::Minimize2
                                        } else {
                                            IconName::Maximize2
                                        },
                                        metrics.s(10.0),
                                        colors::white(),
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(max_text_w))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(metrics.t(13.5)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_primary())
                                .truncate()
                                .child(ellipsis(item.title.clone())),
                        )
                        .child(
                            div()
                                .text_size(px(metrics.t(11.5)))
                                .text_color(colors::text_muted())
                                .truncate()
                                .child(ellipsis(artist_txt)),
                        ),
                )
                .child(div().flex_shrink_0().child(bar_icon_btn(
                    "mp-fav-btn",
                    if fav {
                        IconName::HeartFilled
                    } else {
                        IconName::Heart
                    },
                    metrics.s(30.0),
                    metrics.s(16.0),
                    if fav {
                        colors::accent()
                    } else {
                        colors::text_muted()
                    },
                    fav,
                    move |cx| {
                        st_fav.update(cx, |s, cx| s.toggle_favorite(fav_item.clone(), cx));
                    },
                ))),
        )
        // Center: Shuffle · Prev · Play/Pause · Next · Repeat + Progress Seek Track
        .child(
            div()
                .flex_1()
                .max_w(px(metrics.s(640.0)))
                .min_w(px(metrics.s(260.0)))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(metrics.s(5.0)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(metrics.s(14.0)))
                        .child(bar_icon_btn(
                            "mp-shuffle-btn",
                            IconName::Shuffle,
                            metrics.s(30.0),
                            metrics.s(15.5),
                            if mp.shuffle {
                                colors::accent()
                            } else {
                                colors::text_muted()
                            },
                            mp.shuffle,
                            move |cx| {
                                st_shuf.update(cx, |s, cx| s.music_toggle_shuffle(cx));
                            },
                        ))
                        .child(bar_icon_btn(
                            "mp-prev-btn",
                            IconName::SkipBack,
                            metrics.s(32.0),
                            metrics.s(17.0),
                            colors::text_secondary(),
                            false,
                            move |cx| {
                                st_prev.update(cx, |s, cx| s.music_prev_track(cx));
                            },
                        ))
                        .child(
                            div()
                                .id("mp-play-pause-btn")
                                .relative()
                                .cursor(CursorStyle::PointingHand)
                                .size(px(play_circle_sz))
                                .rounded(radii::pill())
                                .bg(lerp_hsla(
                                    colors::text_primary(),
                                    colors::accent(),
                                    play_btn_t * 0.15,
                                ))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(|hovered, window, cx| {
                                    transitions::set_target(
                                        "mp-play-btn",
                                        if *hovered { 1.0 } else { 0.0 },
                                        130,
                                        window,
                                        cx,
                                    );
                                })
                                .on_click(move |_, _, cx| {
                                    st_play.update(cx, |s, cx| s.music_toggle_pause(cx));
                                })
                                .child(if snap.paused {
                                    div()
                                        .pl(px(1.5))
                                        .child(icon(
                                            IconName::PlayFilled,
                                            metrics.s(15.5),
                                            colors::canvas(),
                                        ))
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(3.5)))
                                        .child(
                                            div()
                                                .w(px(metrics.s(3.5)))
                                                .h(px(metrics.s(13.0)))
                                                .rounded(px(1.2))
                                                .bg(colors::canvas()),
                                        )
                                        .child(
                                            div()
                                                .w(px(metrics.s(3.5)))
                                                .h(px(metrics.s(13.0)))
                                                .rounded(px(1.2))
                                                .bg(colors::canvas()),
                                        )
                                        .into_any_element()
                                }),
                        )
                        .child(bar_icon_btn(
                            "mp-next-btn",
                            IconName::SkipForward,
                            metrics.s(32.0),
                            metrics.s(17.0),
                            colors::text_secondary(),
                            false,
                            move |cx| {
                                st_next.update(cx, |s, cx| s.music_next_track(false, cx));
                            },
                        ))
                        .child(bar_icon_btn(
                            "mp-repeat-btn",
                            if mp.repeat == MusicRepeatMode::One {
                                IconName::RepeatOne
                            } else {
                                IconName::Repeat
                            },
                            metrics.s(30.0),
                            metrics.s(15.5),
                            if mp.repeat != MusicRepeatMode::Off {
                                colors::accent()
                            } else {
                                colors::text_muted()
                            },
                            mp.repeat != MusicRepeatMode::Off,
                            move |cx| {
                                st_rep.update(cx, |s, cx| s.music_cycle_repeat(cx));
                            },
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(8.0)))
                        .child(
                            div()
                                .w(px(metrics.s(42.0)))
                                .text_right()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_muted())
                                .child(format_duration_colon(pos_secs.round() as i64)),
                        )
                        .child(
                            div()
                                .id("mp-seek-hit")
                                .flex_1()
                                .h(px(metrics.s(20.0)))
                                .cursor(CursorStyle::PointingHand)
                                .flex()
                                .items_center()
                                .on_hover(move |hovered, window, cx| {
                                    on_seek_hover(*hovered, window, cx);
                                })
                                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                                    cx.stop_propagation();
                                    on_seek_start(ev.position.x, window, cx);
                                })
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(seek_track_h))
                                        .rounded(radii::pill())
                                        .bg(colors::border_medium())
                                        .child(BoundsTracker { slot: seek_bounds })
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(gpui::relative(progress_frac))
                                                .rounded(radii::pill())
                                                .bg(if seek_active {
                                                    colors::accent()
                                                } else {
                                                    colors::text_primary()
                                                }),
                                        )
                                        .when(seek_active, |track| {
                                            let thumb_sz = metrics.s(12.0);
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
                                                            .ml(px(-thumb_sz * progress_frac))
                                                            .size(px(thumb_sz))
                                                            .rounded(radii::pill())
                                                            .bg(colors::text_primary())
                                                            .shadow_md(),
                                                    ),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w(px(metrics.s(42.0)))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_muted())
                                .child(format_duration_colon(dur_secs.round() as i64)),
                        ),
                ),
        )
        // Right: Queue · Expand Album Art · Mute · Volume Slider · Close
        .child(
            div()
                .w(gpui::relative(0.28))
                .min_w(px(metrics.s(190.0)))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(metrics.s(8.0)))
                .child(bar_icon_btn(
                    "mp-queue-btn",
                    IconName::ListMusic,
                    metrics.s(30.0),
                    metrics.s(16.0),
                    if mp.queue_open {
                        colors::accent()
                    } else {
                        colors::text_muted()
                    },
                    mp.queue_open,
                    move |cx| {
                        st_queue.update(cx, |s, cx| s.music_toggle_queue_open(cx));
                    },
                ))
                .child(bar_icon_btn(
                    "mp-expand-btn",
                    if mp.art_expanded {
                        IconName::Minimize2
                    } else {
                        IconName::Maximize2
                    },
                    metrics.s(30.0),
                    metrics.s(15.5),
                    if mp.art_expanded {
                        colors::accent()
                    } else {
                        colors::text_muted()
                    },
                    mp.art_expanded,
                    move |cx| {
                        st_exp.update(cx, |s, cx| s.music_toggle_art_expanded(cx));
                    },
                ))
                .child({
                    let st_vol_wheel = entity.clone();
                    div()
                        .id("mp-vol-group")
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(6.0)))
                        .on_scroll_wheel(move |ev, _, cx| {
                            cx.stop_propagation();
                            let delta = volume_scroll_step(ev.delta);
                            if delta.abs() > f64::EPSILON {
                                st_vol_wheel.update(cx, |s, cx| s.music_adjust_volume(delta, cx));
                            }
                        })
                        .child(bar_icon_btn(
                            "mp-mute-btn",
                            if snap.muted || snap.volume <= 0.5 {
                                IconName::VolumeX
                            } else {
                                IconName::Volume2
                            },
                            metrics.s(30.0),
                            metrics.s(16.5),
                            colors::text_secondary(),
                            false,
                            move |cx| {
                                st_mute.update(cx, |s, cx| s.music_toggle_mute(cx));
                            },
                        ))
                        .child(
                            div()
                                .id("mp-vol-hit")
                                .w(px(metrics.s(92.0)))
                                .h(px(metrics.s(28.0)))
                                .cursor(CursorStyle::PointingHand)
                                .flex()
                                .items_center()
                                .on_hover(move |hovered, window, cx| {
                                    on_vol_hover(*hovered, window, cx);
                                })
                                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                                    cx.stop_propagation();
                                    on_vol_start(ev.position.x, window, cx);
                                })
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(vol_track_h))
                                        .rounded(radii::pill())
                                        .bg(colors::border_medium())
                                        .child(BoundsTracker { slot: vol_bounds })
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(gpui::relative(vol_frac))
                                                .rounded(radii::pill())
                                                .bg(if vol_active {
                                                    colors::accent()
                                                } else {
                                                    colors::text_primary()
                                                }),
                                        )
                                        .when(vol_active, |track| {
                                            let thumb_sz = metrics.s(11.0);
                                            track.child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .flex()
                                                    .items_center()
                                                    .child(
                                                        div().w(gpui::relative(vol_frac)).h(px(1.)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .ml(px(-thumb_sz * vol_frac))
                                                            .size(px(thumb_sz))
                                                            .rounded(radii::pill())
                                                            .bg(colors::text_primary())
                                                            .shadow_md(),
                                                    ),
                                            )
                                        }),
                                ),
                        )
                })
                .child(bar_icon_btn(
                    "mp-close-btn",
                    IconName::X,
                    metrics.s(28.0),
                    metrics.s(14.5),
                    colors::text_muted(),
                    false,
                    move |cx| {
                        st_close.update(cx, |s, cx| s.stop_music_player(cx));
                    },
                )),
        )
        .into_any_element()
}

pub fn render_music_expanded_art_overlay(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let Some(mp) = state.music_player.as_ref().filter(|mp| mp.art_expanded) else {
        return div().into_any_element();
    };
    let item = &mp.current_item;
    let bar_h = music_bar_height(metrics);
    let art_sz = metrics.s(300.0);
    let art_primary = if !item.poster_url.is_empty() {
        item.poster_url.clone()
    } else {
        item.backdrop_url.clone()
    };
    let hover_t = transitions::is_hover_animated("mp-expanded-art-card");
    let st_collapse = entity.clone();

    div()
        .id("mp-expanded-art-overlay")
        .occlude()
        .absolute()
        .left(px(metrics.s(16.0)))
        .bottom(px(bar_h + metrics.s(12.0)))
        .size(px(art_sz))
        .rounded(radii::modal())
        .bg(colors::card_placeholder())
        .border_1()
        .border_color(colors::border_medium())
        .shadow(hover_glow(gpui::hsla(0.0, 0.0, 0.0, 1.0), 1.0, 0.52))
        .overflow_hidden()
        .cursor(CursorStyle::PointingHand)
        .on_hover(|hovered, window, cx| {
            transitions::set_target(
                "mp-expanded-art-card",
                if *hovered { 1.0 } else { 0.0 },
                150,
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            st_collapse.update(cx, |s, cx| s.music_toggle_art_expanded(cx));
        })
        .child(if art_primary.is_empty() {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    IconName::Disc3,
                    metrics.s(76.0),
                    colors::text_subtle(),
                ))
                .into_any_element()
        } else {
            cover_img(
                SharedString::from(format!("mp-expanded-art-{}", item.id)),
                art_primary,
            )
            .rounded(radii::modal())
            .with_fallback_uri(item.backdrop_url.clone())
            .into_any_element()
        })
        .when(hover_t > 0.02, |card| {
            card.child(
                div()
                    .absolute()
                    .top(px(metrics.s(10.0)))
                    .right(px(metrics.s(10.0)))
                    .size(px(metrics.s(30.0)))
                    .rounded(radii::pill())
                    .bg(colors::media_scrim(0.76 * hover_t))
                    .border_1()
                    .border_color(colors::border_medium())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        IconName::ChevronDown,
                        metrics.s(16.0),
                        colors::white(),
                    )),
            )
        })
        .into_any_element()
}

pub fn render_music_queue_overlay(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let Some(mp) = state.music_player.as_ref().filter(|mp| mp.queue_open) else {
        return div().into_any_element();
    };
    let bar_h = music_bar_height(metrics);
    let st_close = entity.clone();
    let order: Vec<usize> = if mp.shuffle && mp.shuffle_order.len() == mp.queue.len() {
        mp.shuffle_order.clone()
    } else {
        (0..mp.queue.len()).collect()
    };

    div()
        .id("mp-queue-popover")
        .occlude()
        .absolute()
        .right(px(metrics.s(16.0)))
        .bottom(px(bar_h + metrics.s(12.0)))
        .w(px(metrics.s(340.0)))
        .max_h(px(metrics.s(380.0)))
        .rounded(radii::modal())
        // A dense list floating over another list (the album tracks) is unreadable through
        // glass, so this panel is always opaque regardless of the theme's glass opacity.
        .bg(gpui::Hsla {
            a: 1.0,
            ..colors::popover_bg()
        })
        .border_1()
        .border_color(colors::border_medium())
        .shadow_xl()
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .px(px(metrics.s(14.0)))
                .py(px(metrics.s(11.0)))
                .border_b_1()
                .border_color(colors::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(metrics.t(13.0)))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(trf("Queue ({})", &[&mp.queue.len()])),
                )
                .child(bar_icon_btn(
                    "mp-queue-close",
                    IconName::X,
                    metrics.s(26.0),
                    metrics.s(13.0),
                    colors::text_muted(),
                    false,
                    move |cx| {
                        st_close.update(cx, |s, cx| s.music_toggle_queue_open(cx));
                    },
                )),
        )
        .child(
            div()
                .id("mp-queue-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(metrics.s(8.0)))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(order.into_iter().enumerate().filter_map(|(pos, idx)| {
                    let tr = mp.queue.get(idx)?;
                    let active = idx == mp.current_index;
                    let st_jump = entity.clone();
                    let artist = tr
                        .album_artist
                        .clone()
                        .or_else(|| tr.artists.as_ref().map(|a| a.join(", ")))
                        .unwrap_or_default();
                    let row_key = format!("mp-qrow-{pos}-{idx}");
                    let row_t = transitions::is_hover_animated(&row_key);
                    let rk_h = row_key.clone();
                    Some(
                        div()
                            .id(SharedString::from(row_key))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(metrics.s(10.0)))
                            .py(px(metrics.s(7.0)))
                            .rounded(radii::control())
                            .bg(if active {
                                with_alpha(colors::accent(), 0.14)
                            } else {
                                lerp_hsla(
                                    gpui::Hsla::transparent_black(),
                                    colors::pill_surface(),
                                    row_t,
                                )
                            })
                            .on_hover(move |hovered, window, cx| {
                                transitions::set_target(
                                    &rk_h,
                                    if *hovered { 1.0 } else { 0.0 },
                                    140,
                                    window,
                                    cx,
                                );
                            })
                            .on_click(move |_, _, cx| {
                                st_jump.update(cx, |s, cx| s.music_play_queue_index(idx, cx));
                            })
                            .flex()
                            .items_center()
                            .gap(px(metrics.s(10.0)))
                            .child(
                                div()
                                    .w(px(metrics.s(20.0)))
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(metrics.t(11.0)))
                                    .text_color(if active {
                                        colors::accent()
                                    } else {
                                        colors::text_subtle()
                                    })
                                    .child(format!("{}", pos + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(metrics.t(12.5)))
                                            .font_weight(if active {
                                                gpui::FontWeight::BOLD
                                            } else {
                                                gpui::FontWeight::MEDIUM
                                            })
                                            .text_color(if active {
                                                colors::accent()
                                            } else {
                                                colors::text_primary()
                                            })
                                            .truncate()
                                            .child(ellipsis(tr.title.clone())),
                                    )
                                    .when(!artist.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_size(px(metrics.t(11.0)))
                                                .text_color(colors::text_muted())
                                                .truncate()
                                                .child(ellipsis(artist)),
                                        )
                                    }),
                            ),
                    )
                })),
        )
        .into_any_element()
}

fn bar_icon_btn(
    id: &'static str,
    ic: IconName,
    btn_sz: f32,
    icon_sz: f32,
    tint: Hsla,
    active_dot: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let t = transitions::is_hover_animated(id);
    div()
        .id(id)
        .relative()
        .cursor(CursorStyle::PointingHand)
        .size(px(btn_sz))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(id, if *hovered { 1.0 } else { 0.0 }, 130, window, cx);
        })
        .on_click(move |_, _, cx| {
            on_click(cx);
        })
        .child(hover_pill_layer(
            t,
            1.0,
            radii::pill(),
            lerp_hsla(gpui::Hsla::transparent_black(), colors::pill_surface(), t),
            gpui::Hsla::transparent_black(),
            colors::hover_glow(),
            0.16,
        ))
        .child(icon(
            ic,
            icon_sz,
            lerp_hsla(
                tint,
                colors::text_primary(),
                if active_dot { 0.0 } else { t },
            ),
        ))
        .when(active_dot, |b| {
            b.child(
                div()
                    .mt(px(2.))
                    .size(px(4.))
                    .rounded(radii::pill())
                    .bg(colors::accent()),
            )
        })
}

/// How far a scroll over a volume control turns the volume (in percent), up for a scroll up.
pub(crate) fn volume_scroll_step(delta: gpui::ScrollDelta) -> f64 {
    match delta {
        gpui::ScrollDelta::Lines(pt) => {
            let primary = if pt.y.abs() >= pt.x.abs() {
                pt.y
            } else {
                -pt.x
            };
            if primary > 0.0 {
                5.0
            } else if primary < 0.0 {
                -5.0
            } else {
                0.0
            }
        }
        gpui::ScrollDelta::Pixels(pt) => {
            let primary = if pt.y.abs() >= pt.x.abs() {
                f32::from(pt.y)
            } else {
                -f32::from(pt.x)
            };
            (primary as f64 * 0.25).clamp(-10.0, 10.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::volume_scroll_step;
    use gpui::{ScrollDelta, point, px};

    #[test]
    fn volume_scroll_step_maps_up_positive_and_down_negative() {
        assert_eq!(volume_scroll_step(ScrollDelta::Lines(point(0.0, 3.0))), 5.0);
        assert_eq!(
            volume_scroll_step(ScrollDelta::Lines(point(0.0, -3.0))),
            -5.0
        );
        assert!(volume_scroll_step(ScrollDelta::Pixels(point(px(0.0), px(12.0)))) > 0.0);
        assert!(volume_scroll_step(ScrollDelta::Pixels(point(px(0.0), px(-12.0)))) < 0.0);
    }
}
