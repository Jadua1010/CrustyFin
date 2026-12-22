use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    CursorStyle, Entity, IntoElement, MouseButton, SharedString, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};
use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;

use crate::ui::app_state::{
    CatalogFilterMode, ContextMenuState, CrustyFinState, HomeRow, collect_sorted_genres,
    filter_and_sort_catalog,
};
use crate::ui::components::catalog_movies::{filter_pill, genre_pill, render_sort_dropdown};
use crate::ui::components::continue_watching::remove_from_row_button;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{DisplayMetrics, colors, hover_glow, hover_pill_layer, lerp_hsla, radii};
use crate::ui::transitions;
use crate::ui::widgets::cover_image::cover_img;
use crate::ui::widgets::media_card::render_poster_card_scaled;

pub fn render_shows_catalog(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let source_items = state.active_shows_items();
    let is_loading = state.active_shows_loading();
    let header_title = state.active_view_title(tr("TV Shows"));
    let filtered = filter_and_sort_catalog(
        source_items,
        state.shows_filter,
        state.shows_sort,
        state.shows_genre.as_deref(),
        "",
    );
    let genres = collect_sorted_genres(source_items);
    let cols_poster = metrics.poster_cols;
    let cols_wide = metrics.wide_cols;
    let poster_h = metrics.poster_card_h;
    let wide_h = metrics.wide_card_h.round();
    let pad_x = metrics.page_pad_x;
    let top_pad = metrics.nav_height + 16.0;
    let sec_title_px = metrics.section_title_px;
    let title_px = metrics.section_title_px + metrics.t(8.0);
    let card_title_px = metrics.card_title_px;
    let card_sub_px = metrics.card_sub_px;
    let ui_scale = metrics.scale;

    let st_sort = entity.clone();
    let st_all = entity.clone();
    let st_unw = entity.clone();
    let st_fav = entity.clone();
    let st_gen_all = entity.clone();

    div()
        .w_full()
        .pt(px(top_pad))
        .pb(px(48.))
        .px(px(pad_x))
        .flex()
        .flex_col()
        .gap(px(26.))
        // Next Up 16:9 section
        .when(state.home_prefs.shows_next_up && !state.next_up_shows.is_empty(), |col| {
            col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(sec_title_px))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::text_primary())
                                    .child(tr("Next Up")),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .border_1()
                                    .border_color(colors::border_subtle())
                                    .text_size(px(crate::ui::theme::ft(11.)))
                                    .text_color(colors::text_muted())
                                    .child(state.next_up_shows.len().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(cols_wide)
                            .gap(px(16.))
                            .children(state.next_up_shows.iter().take(10).map(|ep| {
                                let st_open = entity.clone();
                                let st_play = entity.clone();
                                let st_watch = entity.clone();
                                let st_ctx = entity.clone();
                                let st_remove = entity.clone();
                                let hover_item = std::rc::Rc::new(ep.clone());
                                let hover_state = entity.clone();
                                let ep_open = hover_item.clone();
                                let ep_play = hover_item.clone();
                                let ep_watch = hover_item.clone();
                                let ep_ctx = hover_item.clone();

                                let thumb = ep
                                    .thumb_url
                                    .clone()
                                    .filter(|u| !u.is_empty())
                                    .unwrap_or_else(|| ep.backdrop_url.clone());
                                let sn = ep.season_number.unwrap_or(1);
                                let en = ep.episode_number.unwrap_or(1);
                                let badge = format!("S{:02}E{:02}", sn, en);
                                let is_played = ep.is_played.unwrap_or(false);
                                let card_id_str = format!("nextup-card-{}", ep.id);
                                let card_key_hover = card_id_str.clone();
                                let play_key = format!("nextup-play-{}", ep.id);
                                let watch_key = format!("nextup-watch-{}", ep.id);
                                let remove_key = format!("shows-nextup-remove-{}", ep.ui_key());
                                let watch_key_h = watch_key.clone();
                                let card_hover_t = transitions::is_hover_animated(&card_id_str);
                                let play_hover_t = transitions::is_hover_animated(&play_key);
                                let watch_hover_t = transitions::is_hover_animated(&watch_key);
                                let grow = 3.5 * ui_scale * card_hover_t;
                                let border_col = lerp_hsla(
                                    colors::border_faint(),
                                    colors::accent(),
                                    card_hover_t,
                                );

                                div()
                                    .id(SharedString::from(format!("nextup-wrap-{}", ep.id)))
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
                                                crate::ui::artwork::card_hover(&hover_state, &hover_item, *hovered, cx);
                                                transitions::set_target(
                                                    &card_key_hover,
                                                    if *hovered { 1.0 } else { 0.0 },
                                                    175,
                                                    window,
                                                    cx,
                                                );
                                            })
                                            .on_click(move |_, _, cx| {
                                                st_open.update(cx, |s, cx| s.open_details((*ep_open).clone(), cx));
                                            })
                                            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                                cx.stop_propagation();
                                                let pos = ev.position;
                                                st_ctx.update(cx, |s, cx| {
                                                    s.context_menu = Some(ContextMenuState {
                                                        item: (*ep_ctx).clone(),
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
                                                                cover_img(
                                                                    SharedString::from(format!("nextup-img-{}", ep.id)),
                                                                    thumb,
                                                                )
                                                                .rounded(radii::media_card()),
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
                                                            // SxxExx Cream pill
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .top(px(10.))
                                                                    .left(px(10.))
                                                                    .px(px(8.))
                                                                    .py(px(3.))
                                                                    .rounded(radii::pill())
                                                                    .bg(colors::cream_badge())
                                                                    .font_family(crate::ui::theme::FONT_MONO)
                                                                    .text_size(px(crate::ui::theme::ft(10.)))
                                                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                                    .text_color(colors::black())
                                                                    .child(badge),
                                                            )
                                                            // Take the show off Next Up; shown on hover, left of the check.
                                                            .when(card_hover_t > 0.02, |ov| {
                                                                ov.child(
                                                                    div()
                                                                        .absolute()
                                                                        .top(px(10.))
                                                                        .right(px(42.))
                                                                        .child(remove_from_row_button(
                                                                            remove_key,
                                                                            HomeRow::NextUp,
                                                                            ep.clone(),
                                                                            st_remove,
                                                                            26.,
                                                                            12.,
                                                                            1.5 * ui_scale,
                                                                            card_hover_t,
                                                                        )),
                                                                )
                                                            })
                                                            // Check button top right
                                                            .child(
                                                                div()
                                                                    .id(SharedString::from(watch_key))
                                                                    .relative()
                                                                    .cursor(CursorStyle::PointingHand)
                                                                    .absolute()
                                                                    .top(px(10.))
                                                                    .right(px(10.))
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
                                                                            s.toggle_watched((*ep_watch).clone(), cx);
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
                                                            )
                                                            // Hover Play circle (only intercept clicks when visible)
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
                                                                                        s.play_item((*ep_play).clone(), None, None, None, true, cx);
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
                                                    .child(
                                                        ellipsis(ep.series_title
                                                            .clone()
                                                            .unwrap_or_else(|| ep.title.clone())),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(card_sub_px))
                                                    .text_color(colors::text_muted())
                                                    .truncate()
                                                    .child(ellipsis(ep.title.clone())),
                                            ),
                                    )
                            })),
                    )
                    .child(div().h(px(1.)).mt(px(8.)).bg(colors::border_subtle())),
            )
        })
        // TV Shows Header + Filters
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
                        .items_end()
                        .gap(px(metrics.s(12.)))
                        .child(
                            div()
                                .text_size(px(title_px))
                                .line_height(px(title_px))
                                .font_weight(gpui::FontWeight::BLACK)
                                .text_color(colors::text_primary())
                                .child(header_title),
                        )
                        .child(
                            div()
                                .pb(px(metrics.s(3.0)))
                                .text_size(px(metrics.t(13.)))
                                .line_height(px(metrics.lh(14.)))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(colors::text_muted())
                                .child(trf("{} series", &[&filtered.len()])),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(render_sort_dropdown(
                            "shows",
                            "shows-sort-btn",
                            state.shows_sort,
                            state.open_sort_dropdown == Some("shows"),
                            st_sort,
                            metrics,
                        ))
                        .child(
                            div()
                                .p(px(3.))
                                .rounded(radii::pill())
                                .bg(colors::surface())
                                .border_1()
                                .border_color(colors::border_subtle())
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(filter_pill(
                                    "shw-f-all",
                                    tr("All"),
                                    state.shows_filter == CatalogFilterMode::All,
                                    move |cx| {
                                        st_all.update(cx, |s, cx| {
                                            s.shows_filter = CatalogFilterMode::All;
                                            cx.notify();
                                        });
                                    },
                                ))
                                .child(filter_pill(
                                    "shw-f-unw",
                                    tr("Unwatched"),
                                    state.shows_filter == CatalogFilterMode::Unwatched,
                                    move |cx| {
                                        st_unw.update(cx, |s, cx| {
                                            s.shows_filter = CatalogFilterMode::Unwatched;
                                            cx.notify();
                                        });
                                    },
                                ))
                                .child(filter_pill(
                                    "shw-f-fav",
                                    tr("Favorites"),
                                    state.shows_filter == CatalogFilterMode::Favorites,
                                    move |cx| {
                                        st_fav.update(cx, |s, cx| {
                                            s.shows_filter = CatalogFilterMode::Favorites;
                                            cx.notify();
                                        });
                                    },
                                )),
                        ),
                ),
        )
        // Genre pill strip
        .when(!genres.is_empty(), |col| {
            col.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(genre_pill(
                        "shw-gen-all",
                        tr("All Genres"),
                        state.shows_genre.is_none(),
                        move |cx| {
                            st_gen_all.update(cx, |s, cx| {
                                s.shows_genre = None;
                                cx.notify();
                            });
                        },
                    ))
                    .children(genres.into_iter().map(|g| {
                        let st_g = entity.clone();
                        let active = state
                            .shows_genre
                            .as_deref()
                            .map(|x| x.eq_ignore_ascii_case(&g))
                            .unwrap_or(false);
                        let g_clone = g.clone();
                        genre_pill(
                            SharedString::from(format!("shw-gen-{}", g)),
                            g,
                            active,
                            move |cx| {
                                st_g.update(cx, |s, cx| {
                                    let is_same = s
                                        .shows_genre
                                        .as_deref()
                                        .map(|x| x.eq_ignore_ascii_case(&g_clone))
                                        .unwrap_or(false);
                                    s.shows_genre = if is_same {
                                        None
                                    } else {
                                        Some(g_clone.clone())
                                    };
                                    cx.notify();
                                });
                            },
                        )
                    })),
            )
        })
        // Series poster grid
        .map(|col| {
            if filtered.is_empty() && is_loading {
                col.child(
                    crate::ui::components::loading_skeleton::render_poster_grid_skeleton(
                        "shw-skel", metrics, 2,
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
                        .child(icon(IconName::Tv, 32., colors::text_subtle()))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(15.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .child(tr("No matching TV shows found")),
                        ),
                )
            } else {
                let total_filtered = filtered.len();
                let visible_limit = state.shows_visible_limit.min(total_filtered);
                let st_more = entity.clone();

                col.child(crate::ui::widgets::virtual_grid::virtual_grid(
                    "shows-grid",
                    visible_limit,
                    cols_poster,
                    18.,
                    |i| {
                        render_poster_card_scaled(
                            filtered[i],
                            "shw",
                            None,
                            poster_h,
                            card_title_px,
                            card_sub_px,
                            ui_scale,
                            entity.clone(),
                        )
                        .into_any_element()
                    },
                ))
                .when(visible_limit < total_filtered, |c| {
                    c.child(
                        div()
                            .pt(px(12.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .text_color(colors::text_muted())
                                    .child(trf(
                                        "Showing {} of {} series",
                                        &[&visible_limit, &total_filtered],
                                    )),
                            )
                            .child({
                                let more_t = transitions::is_hover_animated("shows-load-more-btn");
                                div()
                                    .id("shows-load-more-btn")
                                    .relative()
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(16.))
                                    .py(px(7.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors::text_primary())
                                    .on_hover(move |hovered, window, cx| {
                                        transitions::set_target(
                                            "shows-load-more-btn",
                                            if *hovered { 1.0 } else { 0.0 },
                                            175,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(move |_, _, cx| {
                                        st_more.update(cx, |s, cx| {
                                            s.shows_visible_limit += 80;
                                            cx.notify();
                                        });
                                    })
                                    .child(hover_pill_layer(
                                        more_t,
                                        1.5 * ui_scale,
                                        radii::pill(),
                                        lerp_hsla(
                                            colors::surface(),
                                            colors::pill_hover(),
                                            more_t,
                                        ),
                                        lerp_hsla(
                                            colors::border_medium(),
                                            colors::border_strong(),
                                            more_t,
                                        ),
                                        colors::hover_glow(),
                                        0.24,
                                    ))
                                    .child(tr("Load More"))
                            }),
                    )
                })
            }
        })
}
