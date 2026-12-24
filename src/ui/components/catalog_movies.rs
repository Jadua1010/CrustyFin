use gpui::{CursorStyle, Entity, IntoElement, MouseButton, SharedString, div, prelude::*, px};

use crate::i18n::{tr, trf};
use crate::ui::app_state::{
    CatalogFilterMode, CatalogSortBy, CrustyFinState, collect_sorted_genres,
    filter_and_sort_catalog,
};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{DisplayMetrics, colors, hover_pill_layer, lerp_hsla, radii};
use crate::ui::transitions;
use crate::ui::widgets::media_card::render_poster_card_scaled_with_download;

pub fn render_movies_catalog(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let source_items = state.active_movies_items();
    let is_loading = state.active_movies_loading();
    let header_title = state.active_view_title(tr("Movies"));
    let filtered = filter_and_sort_catalog(
        source_items,
        state.movies_filter,
        state.movies_sort,
        state.movies_genre.as_deref(),
        "",
    );
    let genres = collect_sorted_genres(source_items);
    let cols = metrics.poster_cols;
    let col_h = metrics.poster_card_h;
    let pad_x = metrics.page_pad_x;
    let top_pad = metrics.nav_height + 16.0;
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
        .gap(px(20.))
        // Header + Sort & Filter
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
                                .child(trf("{} titles", &[&filtered.len()])),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        // Sort dropdown
                        .child(render_sort_dropdown(
                            "movies",
                            "movies-sort-btn",
                            state.movies_sort,
                            state.open_sort_dropdown == Some("movies"),
                            st_sort,
                            metrics,
                        ))
                        // Filter pill switch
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
                                    "mov-f-all",
                                    tr("All"),
                                    state.movies_filter == CatalogFilterMode::All,
                                    move |cx| {
                                        st_all.update(cx, |s, cx| {
                                            s.movies_filter = CatalogFilterMode::All;
                                            cx.notify();
                                        });
                                    },
                                ))
                                .child(filter_pill(
                                    "mov-f-unw",
                                    tr("Unwatched"),
                                    state.movies_filter == CatalogFilterMode::Unwatched,
                                    move |cx| {
                                        st_unw.update(cx, |s, cx| {
                                            s.movies_filter = CatalogFilterMode::Unwatched;
                                            cx.notify();
                                        });
                                    },
                                ))
                                .child(filter_pill(
                                    "mov-f-fav",
                                    tr("Favorites"),
                                    state.movies_filter == CatalogFilterMode::Favorites,
                                    move |cx| {
                                        st_fav.update(cx, |s, cx| {
                                            s.movies_filter = CatalogFilterMode::Favorites;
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
                        "mov-gen-all",
                        tr("All Genres"),
                        state.movies_genre.is_none(),
                        move |cx| {
                            st_gen_all.update(cx, |s, cx| {
                                s.movies_genre = None;
                                cx.notify();
                            });
                        },
                    ))
                    .children(genres.into_iter().map(|g| {
                        let st_g = entity.clone();
                        let active = state
                            .movies_genre
                            .as_deref()
                            .map(|x| x.eq_ignore_ascii_case(&g))
                            .unwrap_or(false);
                        let g_clone = g.clone();
                        genre_pill(
                            SharedString::from(format!("mov-gen-{}", g)),
                            g,
                            active,
                            move |cx| {
                                st_g.update(cx, |s, cx| {
                                    let is_same = s
                                        .movies_genre
                                        .as_deref()
                                        .map(|x| x.eq_ignore_ascii_case(&g_clone))
                                        .unwrap_or(false);
                                    s.movies_genre =
                                        if is_same { None } else { Some(g_clone.clone()) };
                                    cx.notify();
                                });
                            },
                        )
                    })),
            )
        })
        // Responsive Grid or Loading/Empty state
        .map(|col| {
            if filtered.is_empty() && is_loading {
                col.child(
                    crate::ui::components::loading_skeleton::render_poster_grid_skeleton(
                        "mov-skel", metrics, 2,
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
                        .child(icon(IconName::Film, 32., colors::text_subtle()))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(15.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .child(tr("No matching movies found")),
                        ),
                )
            } else {
                let total_filtered = filtered.len();
                let visible_limit = state.movies_visible_limit.min(total_filtered);
                let st_more = entity.clone();
                let st_all_btn = entity.clone();

                col.child(crate::ui::widgets::virtual_grid::virtual_grid(
                    "movies-grid",
                    visible_limit,
                    cols,
                    18.,
                    |i| {
                        render_poster_card_scaled_with_download(
                            filtered[i],
                            "mov",
                            None,
                            col_h,
                            card_title_px,
                            card_sub_px,
                            ui_scale,
                            state,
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
                                        "Showing {} of {} movies",
                                        &[&visible_limit, &total_filtered],
                                    )),
                            )
                            .child(
                                div()
                                    .id("movies-load-more-btn")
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
                                            "movies-load-more-btn",
                                            if *hovered { 1.0 } else { 0.0 },
                                            175,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(move |_, _, cx| {
                                        st_more.update(cx, |s, cx| {
                                            s.movies_visible_limit += 80;
                                            cx.notify();
                                        });
                                    })
                                    .child({
                                        let more_t =
                                            transitions::is_hover_animated("movies-load-more-btn");
                                        hover_pill_layer(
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
                                        )
                                    })
                                    .child(tr("Load More")),
                            )
                            .child({
                                let all_t = transitions::is_hover_animated("movies-show-all-btn");
                                div()
                                    .id("movies-show-all-btn")
                                    .relative()
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(14.))
                                    .py(px(7.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(crate::ui::theme::ft(12.)))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(lerp_hsla(
                                        colors::text_secondary(),
                                        colors::text_primary(),
                                        all_t,
                                    ))
                                    .on_hover(move |hovered, window, cx| {
                                        transitions::set_target(
                                            "movies-show-all-btn",
                                            if *hovered { 1.0 } else { 0.0 },
                                            175,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(move |_, _, cx| {
                                        st_all_btn.update(cx, |s, cx| {
                                            s.movies_visible_limit = total_filtered.max(80);
                                            cx.notify();
                                        });
                                    })
                                    .child(hover_pill_layer(
                                        all_t,
                                        1.5 * ui_scale,
                                        radii::pill(),
                                        lerp_hsla(
                                            colors::pill_surface(),
                                            colors::pill_hover(),
                                            all_t,
                                        ),
                                        lerp_hsla(
                                            colors::border_subtle(),
                                            colors::border_strong(),
                                            all_t,
                                        ),
                                        colors::hover_glow(),
                                        0.20,
                                    ))
                                    .child(tr("Show All"))
                            }),
                    )
                })
            }
        })
}

pub fn render_sort_dropdown(
    scope: &'static str,
    trigger_id: &'static str,
    current: CatalogSortBy,
    is_open: bool,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let sort_t = transitions::is_hover_animated(trigger_id);
    let ui_scale = metrics.scale;
    let st_trig = entity.clone();

    div()
        .relative()
        .flex()
        .items_center()
        .child(
            div()
                .id(trigger_id)
                .relative()
                .cursor(CursorStyle::PointingHand)
                .min_h(px(metrics.s(36.)))
                .px(px(metrics.s(14.)))
                .py(px(metrics.s(4.)))
                .flex()
                .items_center()
                .gap(px(metrics.s(8.)))
                .text_size(px(metrics.t(12.)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if is_open {
                    colors::text_primary()
                } else {
                    lerp_hsla(colors::text_secondary(), colors::text_primary(), sort_t)
                })
                .on_hover(move |hovered, window, cx| {
                    transitions::set_target(
                        trigger_id,
                        if *hovered { 1.0 } else { 0.0 },
                        175,
                        window,
                        cx,
                    );
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    st_trig.update(cx, |s, cx| {
                        s.open_sort_dropdown = if s.open_sort_dropdown == Some(scope) {
                            None
                        } else {
                            Some(scope)
                        };
                        cx.notify();
                    });
                })
                .child(hover_pill_layer(
                    if is_open { 1.0 } else { sort_t },
                    1.5 * ui_scale,
                    radii::pill(),
                    if is_open {
                        colors::pill_hover()
                    } else {
                        lerp_hsla(colors::surface(), colors::pill_hover(), sort_t)
                    },
                    if is_open {
                        colors::border_strong()
                    } else {
                        lerp_hsla(colors::border_subtle(), colors::border_strong(), sort_t)
                    },
                    colors::hover_glow(),
                    0.22,
                ))
                .child(icon(
                    IconName::ArrowUpDown,
                    metrics.s(13.),
                    if is_open {
                        colors::text_primary()
                    } else {
                        lerp_hsla(colors::text_muted(), colors::text_primary(), sort_t)
                    },
                ))
                .child(current.label())
                .child(icon(
                    IconName::ChevronDown,
                    metrics.s(12.),
                    colors::text_muted(),
                )),
        )
        .when(is_open, |wrap| {
            let st_menu = entity.clone();
            wrap.child(gpui::deferred(
                div()
                    .id(SharedString::from(format!("{trigger_id}-menu")))
                    .occlude()
                    .absolute()
                    .top(px(metrics.s(42.)))
                    .right_0()
                    .w(px(metrics.s(216.)))
                    .p(px(metrics.s(6.)))
                    .rounded(radii::control())
                    .bg(colors::popover_bg())
                    .border_1()
                    .border_color(colors::border_medium())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(metrics.s(2.)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(
                        CatalogSortBy::all()
                            .into_iter()
                            .enumerate()
                            .map(|(i, opt)| {
                                let is_sel = opt == current;
                                let st_pick = st_menu.clone();
                                div()
                                    .id(SharedString::from(format!("{trigger_id}-opt-{i}")))
                                    .cursor(CursorStyle::PointingHand)
                                    .min_h(px(metrics.s(30.)))
                                    .px(px(metrics.s(10.)))
                                    .py(px(metrics.s(5.)))
                                    .rounded(px(metrics.s(7.)))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(metrics.s(8.)))
                                    .bg(if is_sel {
                                        colors::ink_alpha(0.14)
                                    } else {
                                        colors::ink_alpha(0.0)
                                    })
                                    .hover(|st| st.bg(colors::ink_alpha(0.09)))
                                    .on_click(move |_, _, cx| {
                                        st_pick.update(cx, |s, cx| {
                                            s.set_catalog_sort(scope, opt, cx);
                                        });
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(metrics.t(12.)))
                                            .font_weight(if is_sel {
                                                gpui::FontWeight::BOLD
                                            } else {
                                                gpui::FontWeight::MEDIUM
                                            })
                                            .text_color(if is_sel {
                                                colors::text_primary()
                                            } else {
                                                colors::text_secondary()
                                            })
                                            .child(opt.label()),
                                    )
                                    .when(is_sel, |row| {
                                        row.child(icon(
                                            IconName::Check,
                                            metrics.s(12.5),
                                            colors::accent(),
                                        ))
                                    })
                            }),
                    ),
            ))
        })
}

pub fn filter_pill(
    id: impl Into<gpui::ElementId>,
    label: &str,
    active: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let id_el: gpui::ElementId = id.into();
    let hover_key = format!("fpill-{:?}", id_el);
    let hover_t = transitions::is_hover_animated(&hover_key);
    let key_h = hover_key;
    div()
        .id(id_el)
        .relative()
        .cursor(CursorStyle::PointingHand)
        .px(px(12.))
        .py(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(crate::ui::theme::ft(12.)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if active {
            colors::on_accent()
        } else {
            lerp_hsla(colors::text_muted(), colors::text_primary(), hover_t)
        })
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(&key_h, if *hovered { 1.0 } else { 0.0 }, 165, window, cx);
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(hover_pill_layer(
            hover_t,
            1.2,
            radii::pill(),
            if active {
                colors::accent()
            } else {
                lerp_hsla(gpui::rgba(0x00000000).into(), colors::pill_hover(), hover_t)
            },
            if active {
                colors::accent()
            } else {
                lerp_hsla(
                    gpui::rgba(0x00000000).into(),
                    colors::border_subtle(),
                    hover_t,
                )
            },
            colors::hover_glow(),
            if active { 0.24 } else { 0.16 },
        ))
        .child(label.to_string())
}

pub fn genre_pill(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let id_el: gpui::ElementId = id.into();
    let hover_key = format!("gpill-{:?}", id_el);
    let hover_t = transitions::is_hover_animated(&hover_key);
    let key_h = hover_key;
    div()
        .id(id_el)
        .relative()
        .cursor(CursorStyle::PointingHand)
        .px(px(13.))
        .py(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(crate::ui::theme::ft(12.)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            colors::on_accent()
        } else {
            lerp_hsla(colors::text_secondary(), colors::text_primary(), hover_t)
        })
        .on_hover(move |hovered, window, cx| {
            transitions::set_target(&key_h, if *hovered { 1.0 } else { 0.0 }, 165, window, cx);
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(hover_pill_layer(
            hover_t,
            1.5,
            radii::pill(),
            if active {
                colors::accent()
            } else {
                lerp_hsla(colors::pill_surface(), colors::pill_hover(), hover_t)
            },
            if active {
                colors::accent()
            } else {
                lerp_hsla(colors::border_subtle(), colors::border_medium(), hover_t)
            },
            colors::hover_glow(),
            if active { 0.24 } else { 0.20 },
        ))
        .child(label.into())
}

pub fn render_custom_collection_catalog(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let source_items = state.active_custom_items();
    let is_loading = state.active_custom_loading();
    let header_title = state.active_view_title(tr("Collection"));
    let active_view = state.active_library_view().cloned();
    let filtered = filter_and_sort_catalog(
        source_items,
        state.custom_filter,
        state.custom_sort,
        state.custom_genre.as_deref(),
        "",
    );
    let genres = collect_sorted_genres(source_items);
    let cols = metrics.poster_cols;
    let col_h = metrics.poster_card_h;
    let pad_x = metrics.page_pad_x;
    let top_pad = metrics.nav_height + 16.0;
    let title_px = metrics.section_title_px + metrics.t(8.0);
    let card_title_px = metrics.card_title_px;
    let card_sub_px = metrics.card_sub_px;
    let ui_scale = metrics.scale;

    let st_sort = entity.clone();
    let st_ref = entity.clone();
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
        .gap(px(20.))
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
                                .child(trf("{} items", &[&filtered.len()])),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(render_sort_dropdown(
                            "custom",
                            "custom-sort-btn",
                            state.custom_sort,
                            state.open_sort_dropdown == Some("custom"),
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
                                    "cust-f-all",
                                    tr("All"),
                                    state.custom_filter == CatalogFilterMode::All,
                                    move |cx| {
                                        st_all.update(cx, |s, cx| {
                                            s.custom_filter = CatalogFilterMode::All;
                                            cx.notify();
                                        });
                                    },
                                ))
                                .child(filter_pill(
                                    "cust-f-unw",
                                    tr("Unwatched"),
                                    state.custom_filter == CatalogFilterMode::Unwatched,
                                    move |cx| {
                                        st_unw.update(cx, |s, cx| {
                                            s.custom_filter = CatalogFilterMode::Unwatched;
                                            cx.notify();
                                        });
                                    },
                                ))
                                .child(filter_pill(
                                    "cust-f-fav",
                                    tr("Favorites"),
                                    state.custom_filter == CatalogFilterMode::Favorites,
                                    move |cx| {
                                        st_fav.update(cx, |s, cx| {
                                            s.custom_filter = CatalogFilterMode::Favorites;
                                            cx.notify();
                                        });
                                    },
                                )),
                        )
                        .when_some(active_view, |row, view| {
                            let ref_t = transitions::is_hover_animated("custom-refresh-btn");
                            row.child(
                                div()
                                    .id("custom-refresh-btn")
                                    .relative()
                                    .cursor(CursorStyle::PointingHand)
                                    .size(px(36.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_hover(move |hovered, window, cx| {
                                        transitions::set_target(
                                            "custom-refresh-btn",
                                            if *hovered { 1.0 } else { 0.0 },
                                            175,
                                            window,
                                            cx,
                                        );
                                    })
                                    .on_click(move |_, _, cx| {
                                        let v = view.clone();
                                        st_ref.update(cx, |s, cx| {
                                            s.library_items.remove(&v.id);
                                            s.load_library_view_items(v, cx);
                                        });
                                    })
                                    .child(hover_pill_layer(
                                        ref_t,
                                        1.5 * ui_scale,
                                        radii::pill(),
                                        lerp_hsla(colors::surface(), colors::pill_hover(), ref_t),
                                        lerp_hsla(
                                            colors::border_subtle(),
                                            colors::border_strong(),
                                            ref_t,
                                        ),
                                        colors::hover_glow(),
                                        0.24,
                                    ))
                                    .child(icon(
                                        IconName::RefreshCw,
                                        14.,
                                        lerp_hsla(
                                            colors::text_secondary(),
                                            colors::text_primary(),
                                            ref_t,
                                        ),
                                    )),
                            )
                        }),
                ),
        )
        .when(!genres.is_empty(), |col| {
            col.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(genre_pill(
                        "cust-gen-all",
                        tr("All Genres"),
                        state.custom_genre.is_none(),
                        move |cx| {
                            st_gen_all.update(cx, |s, cx| {
                                s.custom_genre = None;
                                cx.notify();
                            });
                        },
                    ))
                    .children(genres.into_iter().map(|g| {
                        let st_g = entity.clone();
                        let active = state
                            .custom_genre
                            .as_deref()
                            .map(|x| x.eq_ignore_ascii_case(&g))
                            .unwrap_or(false);
                        let g_clone = g.clone();
                        genre_pill(
                            SharedString::from(format!("cust-gen-{}", g)),
                            g,
                            active,
                            move |cx| {
                                st_g.update(cx, |s, cx| {
                                    let is_same = s
                                        .custom_genre
                                        .as_deref()
                                        .map(|x| x.eq_ignore_ascii_case(&g_clone))
                                        .unwrap_or(false);
                                    s.custom_genre =
                                        if is_same { None } else { Some(g_clone.clone()) };
                                    cx.notify();
                                });
                            },
                        )
                    })),
            )
        })
        .map(|col| {
            if filtered.is_empty() && is_loading {
                col.child(
                    crate::ui::components::loading_skeleton::render_poster_grid_skeleton(
                        "cust-skel",
                        metrics,
                        2,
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
                        .child(icon(IconName::Layers, 32., colors::text_subtle()))
                        .child(
                            div()
                                .text_size(px(crate::ui::theme::ft(15.)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_secondary())
                                .child(tr("No matching items found")),
                        ),
                )
            } else {
                let total_filtered = filtered.len();
                let visible_limit = state.custom_visible_limit.min(total_filtered);
                let st_more = entity.clone();

                col.child(crate::ui::widgets::virtual_grid::virtual_grid(
                    "collection-grid",
                    visible_limit,
                    cols,
                    18.,
                    |i| {
                        render_poster_card_scaled_with_download(
                            filtered[i],
                            "cust",
                            None,
                            col_h,
                            card_title_px,
                            card_sub_px,
                            ui_scale,
                            state,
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
                                        "Showing {} of {} items",
                                        &[&visible_limit, &total_filtered],
                                    )),
                            )
                            .child(
                                div()
                                    .id("custom-load-more-btn")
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
                                    .on_click(move |_, _, cx| {
                                        st_more.update(cx, |s, cx| {
                                            s.custom_visible_limit += 80;
                                            cx.notify();
                                        });
                                    })
                                    .child(tr("Load More")),
                            ),
                    )
                })
            }
        })
}
