use crate::i18n::{tr, trf};
use crate::ui::widgets::ellipsis_text::ellipsis;
use std::sync::Arc;

use gpui::{
    CursorStyle, Entity, Hsla, IntoElement, MouseButton, SharedString, div, linear_color_stop,
    linear_gradient, prelude::*, px,
};

use crate::backend::federation;
use crate::backend::metadata::artist_to_media_item;
use crate::backend::models::{MediaItem, MusicArtist};
use crate::ui::app_state::{ContextMenuState, CrustyFinState, MusicSubView};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    AmbientPagePalette, DisplayMetrics, colors, format_duration_colon, hover_glow,
    hover_pill_layer, lerp_hsla, radii, with_alpha,
};
use crate::ui::transitions;
use crate::ui::widgets::breadcrumbs::{Crumb, TrailSurface, breadcrumbs};
use crate::ui::widgets::cover_image::{circle_avatar_img, cover_img};
use crate::ui::widgets::text_input::TextInput;

#[derive(Clone)]
enum MusicQueueSource {
    Catalog(String),
    Drilldown,
}

pub fn render_music_catalog(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    search_input: &Entity<TextInput>,
    metrics: &DisplayMetrics,
    ambient: &AmbientPagePalette,
) -> impl IntoElement {
    if let Some(drill_title) = state.music_drill_title.clone() {
        return render_music_drilldown_view(state, &drill_title, metrics, ambient, entity)
            .into_any_element();
    }

    let pad_x = metrics.page_pad_x;
    let top_pad = metrics.nav_height + 16.0;
    let title_px = metrics.section_title_px + metrics.t(8.0);
    let cols_square = metrics.poster_cols;
    let gap = metrics.s(18.0);
    let usable_w = (metrics.vw - pad_x * 2.0).max(720.0);
    let sq_h = ((usable_w - (cols_square as f32 - 1.0) * gap) / cols_square as f32)
        .max(140.0)
        .round();
    let q = state.music_search.trim().to_lowercase();

    let st_refresh = entity.clone();
    let music_title = state.active_view_title(tr("Music"));

    div()
        .w_full()
        .pt(px(top_pad))
        .pb(px(48.))
        .px(px(pad_x))
        .flex()
        .flex_col()
        .gap(px(20.))
        // Header row: Music title + Refresh + Search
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
                        .gap(px(12.))
                        .child(icon(IconName::Music, metrics.s(24.), colors::accent()))
                        .child(
                            div()
                                .text_size(px(title_px))
                                .line_height(px(title_px))
                                .font_weight(gpui::FontWeight::BLACK)
                                .text_color(colors::text_primary())
                                .child(music_title),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .w(px(240.))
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
                                .child(
                                    div()
                                        .flex_1()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .child(search_input.clone()),
                                ),
                        )
                        .child({
                            let ref_t = transitions::is_hover_animated("music-refresh-btn");
                            div()
                                .id("music-refresh-btn")
                                .relative()
                                .cursor(CursorStyle::PointingHand)
                                .size(px(36.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(move |hovered, window, cx| {
                                    transitions::set_target(
                                        "music-refresh-btn",
                                        if *hovered { 1.0 } else { 0.0 },
                                        175,
                                        window,
                                        cx,
                                    );
                                })
                                .on_click(move |_, _, cx| {
                                    st_refresh.update(cx, |s, cx| s.load_music_catalog(cx));
                                })
                                .child(hover_pill_layer(
                                    ref_t,
                                    1.5,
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
                                ))
                        }),
                ),
        )
        // Horizontal 8-tab strip with #5c5bf5 active pill
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(MusicSubView::all().into_iter().map(|sv| {
                    let active = state.music_sub_view == sv && state.music_drill_title.is_none();
                    let st_tab = entity.clone();
                    let tab_id = format!("mtab-{}", sv.label());
                    let tab_id_h = tab_id.clone();
                    let tab_t = transitions::is_hover_animated(&tab_id);
                    div()
                        .id(SharedString::from(tab_id))
                        .relative()
                        .cursor(CursorStyle::PointingHand)
                        .px(px(14.))
                        .py(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(crate::ui::theme::ft(12.)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if active {
                            colors::on_accent()
                        } else {
                            lerp_hsla(colors::text_secondary(), colors::text_primary(), tab_t)
                        })
                        .on_hover(move |hovered, window, cx| {
                            transitions::set_target(
                                &tab_id_h,
                                if *hovered { 1.0 } else { 0.0 },
                                170,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, _, cx| {
                            st_tab.update(cx, |s, cx| {
                                s.music_sub_view = sv;
                                s.clear_music_drill();
                                cx.notify();
                            });
                        })
                        .child(hover_pill_layer(
                            tab_t,
                            1.5,
                            radii::pill(),
                            if active {
                                colors::accent()
                            } else {
                                lerp_hsla(colors::surface(), colors::pill_hover(), tab_t)
                            },
                            if active {
                                colors::accent()
                            } else {
                                lerp_hsla(colors::border_subtle(), colors::border_medium(), tab_t)
                            },
                            if active {
                                colors::accent()
                            } else {
                                colors::hover_glow()
                            },
                            if active { 0.34 } else { 0.22 },
                        ))
                        .child(sv.label())
                })),
        )
        // Active content or Drilldown
        .map(|col| {
            if state.music_loading {
                return col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.0 * metrics.scale))
                        .child(
                            div().flex().items_center().child(
                                crate::ui::components::loading_skeleton::status_loading_pill(
                                    "music-sync-pill",
                                    tr("Loading Music Library...").to_string(),
                                    metrics.scale,
                                ),
                            ),
                        )
                        .child(
                            crate::ui::components::loading_skeleton::render_poster_grid_skeleton(
                                "mus-skel", metrics, 2,
                            ),
                        ),
                );
            }

            match state.music_sub_view {
                MusicSubView::Albums => {
                    let list: Vec<&MediaItem> = state
                        .music_albums
                        .iter()
                        .filter(|m| {
                            q.is_empty()
                                || m.title.to_lowercase().contains(&q)
                                || m.album_artist
                                    .as_deref()
                                    .map(|a| a.to_lowercase().contains(&q))
                                    .unwrap_or(false)
                        })
                        .collect();
                    col.child(render_album_grid(
                        &list,
                        cols_square,
                        sq_h,
                        "alb",
                        "music-albums-grid",
                        entity,
                    ))
                }
                MusicSubView::Suggestions => {
                    let list: Vec<&MediaItem> = state
                        .music_suggestions
                        .iter()
                        .filter(|m| q.is_empty() || m.title.to_lowercase().contains(&q))
                        .collect();
                    col.child(render_album_grid(
                        &list,
                        cols_square,
                        sq_h,
                        "sug",
                        "music-suggestions-grid",
                        entity,
                    ))
                }
                MusicSubView::AlbumArtists => {
                    let list: Vec<&MusicArtist> = state
                        .music_album_artists
                        .iter()
                        .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q))
                        .collect();
                    col.child(render_artist_grid(
                        &list,
                        cols_square,
                        "aart",
                        "music-album-artists-grid",
                        entity,
                    ))
                }
                MusicSubView::Artists => {
                    let list: Vec<&MusicArtist> = state
                        .music_artists
                        .iter()
                        .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q))
                        .collect();
                    col.child(render_artist_grid(
                        &list,
                        cols_square,
                        "art",
                        "music-artists-grid",
                        entity,
                    ))
                }
                MusicSubView::Playlists => {
                    let list: Vec<&MediaItem> = state
                        .music_playlists
                        .iter()
                        .filter(|m| q.is_empty() || m.title.to_lowercase().contains(&q))
                        .collect();
                    col.child(render_album_grid(
                        &list,
                        cols_square,
                        sq_h,
                        "pl",
                        "music-playlists-grid",
                        entity,
                    ))
                }
                MusicSubView::Songs => {
                    let list: Vec<&MediaItem> = state
                        .music_songs
                        .iter()
                        .filter(|m| music_song_matches_query(m, &q))
                        .collect();
                    let active_id = state
                        .music_player
                        .as_ref()
                        .map(|mp| mp.current_item.ui_key());
                    col.child(render_songs_table(
                        &list,
                        true,
                        true,
                        colors::surface(),
                        active_id.as_deref(),
                        "music-songs-grid",
                        MusicQueueSource::Catalog(q.clone()),
                        entity,
                    ))
                }
                MusicSubView::Genres => {
                    let list: Vec<&crate::backend::models::MusicGenreItem> = state
                        .music_genres
                        .iter()
                        .filter(|g| q.is_empty() || g.name.to_lowercase().contains(&q))
                        .collect();
                    col.child(render_genres_grid(
                        &list,
                        cols_square,
                        "music-genres-grid",
                        entity,
                    ))
                }
                MusicSubView::Collections => {
                    let list: Vec<&MediaItem> = state
                        .music_collections
                        .iter()
                        .filter(|m| q.is_empty() || m.title.to_lowercase().contains(&q))
                        .collect();
                    col.child(render_album_grid(
                        &list,
                        cols_square,
                        sq_h,
                        "col",
                        "music-collections-grid",
                        entity,
                    ))
                }
            }
        })
        .into_any_element()
}

fn render_album_grid(
    items: &[&MediaItem],
    cols: u16,
    sq_h: f32,
    prefix: &str,
    grid_id: &'static str,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    if items.is_empty() {
        return empty_music_box(tr("No items in this music view")).into_any_element();
    }

    crate::ui::widgets::virtual_grid::virtual_grid(grid_id, items.len(), cols, 18., |index| {
        let item = items[index];
        let st_click = entity.clone();
        let st_play = entity.clone();
        let st_ctx = entity.clone();
        let item_click = item.clone();
        let item_play = item.clone();
        let item_ctx = item.clone();
        let card_id_str = format!("mus-card-{}-{}", prefix, item.ui_key());
        let card_key_h = card_id_str.clone();
        let play_key = format!("mus-play-{}-{}", prefix, item.ui_key());
        let play_key_h = play_key.clone();
        let card_hover_t = transitions::is_hover_animated(&card_id_str);
        let play_hover_t = transitions::is_hover_animated(&play_key);
        let grow = 3.5 * card_hover_t;
        let border_col = lerp_hsla(colors::border_faint(), colors::accent(), card_hover_t);
        let subtitle = item
            .album_artist
            .clone()
            .or_else(|| item.artists.as_ref().and_then(|a| a.first().cloned()))
            .unwrap_or_else(|| {
                if item.year > 0 {
                    item.year.to_string()
                } else {
                    item.media_type.clone().unwrap_or_default()
                }
            });

        div()
            .id(SharedString::from(format!(
                "mus-wrap-{}-{}",
                prefix,
                item.ui_key()
            )))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .id(SharedString::from(card_id_str))
                    .cursor(CursorStyle::PointingHand)
                    .relative()
                    .w_full()
                    .h(px(sq_h))
                    .on_hover(move |hovered, window, cx| {
                        transitions::set_target(
                            &card_key_h,
                            if *hovered { 1.0 } else { 0.0 },
                            175,
                            window,
                            cx,
                        );
                    })
                    .on_click(move |_, _, cx| {
                        drill_into_container(st_click.clone(), item_click.clone(), cx);
                    })
                    .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        st_ctx.update(cx, |s, cx| {
                            s.context_menu = Some(ContextMenuState {
                                item: item_ctx.clone(),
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
                            .rounded(radii::modal())
                            .bg(colors::card_placeholder())
                            .shadow(hover_glow(colors::hover_glow(), card_hover_t, 0.34))
                            .child(
                                div()
                                    .relative()
                                    .size_full()
                                    .rounded(radii::modal())
                                    .overflow_hidden()
                                    .child(
                                        cover_img(
                                            SharedString::from(format!(
                                                "mus-img-{}-{}",
                                                prefix,
                                                item.ui_key()
                                            )),
                                            item.poster_url.clone(),
                                        )
                                        .rounded(radii::modal())
                                        .with_fallback_uri(item.backdrop_url.clone()),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .rounded(radii::modal())
                                            .border_1()
                                            .border_color(border_col),
                                    )
                                    .when(card_hover_t > 0.02, |ov| {
                                        ov.child(
                                            div()
                                                .id(SharedString::from(play_key))
                                                .relative()
                                                .cursor(CursorStyle::PointingHand)
                                                .absolute()
                                                .bottom(px(10.))
                                                .right(px(10.))
                                                .size(px(38.))
                                                .opacity(card_hover_t)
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
                                                    play_container_first_track(
                                                        st_play.clone(),
                                                        item_play.clone(),
                                                        cx,
                                                    );
                                                })
                                                .child(hover_pill_layer(
                                                    (card_hover_t * 0.25 + play_hover_t * 0.75)
                                                        .clamp(0.0, 1.0),
                                                    2.5,
                                                    radii::pill(),
                                                    colors::accent(),
                                                    colors::accent(),
                                                    colors::accent(),
                                                    0.42,
                                                ))
                                                .child(icon(
                                                    IconName::PlayFilled,
                                                    14.,
                                                    colors::on_accent(),
                                                )),
                                        )
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    // Definite width: GPUI 0.2.2 caches a nowrap text's first (unbounded)
                    // measurement, so `truncate()` only gets its ellipsis when the width is
                    // known up front. Otherwise long titles are hard-clipped mid-glyph.
                    .w(px(sq_h))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(13.)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_primary())
                            .truncate()
                            .child(ellipsis(item.title.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .text_color(colors::text_muted())
                            .truncate()
                            .child(ellipsis(subtitle)),
                    ),
            )
            .into_any_element()
    })
    .into_any_element()
}

fn render_artist_grid(
    artists: &[&MusicArtist],
    cols: u16,
    prefix: &str,
    grid_id: &'static str,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    if artists.is_empty() {
        return empty_music_box(tr("No artists found")).into_any_element();
    }

    crate::ui::widgets::virtual_grid::virtual_grid(grid_id, artists.len(), cols, 18., |index| {
        let artist = artists[index];
        let st_click = entity.clone();
        let st_ctx = entity.clone();
        let art_model = artist.clone();
        let art_ctx = artist_to_media_item(artist);
        let poster = artist.poster_url.clone().unwrap_or_default();
        let init = artist
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "A".to_string());

        let art_key = format!("mart-{}-{}", prefix, artist.id);
        let art_key_h = art_key.clone();
        let art_t = transitions::is_hover_animated(&art_key);
        div()
            .id(SharedString::from(art_key))
            .relative()
            .cursor(CursorStyle::PointingHand)
            .p(px(14.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .on_hover(move |hovered, window, cx| {
                transitions::set_target(
                    &art_key_h,
                    if *hovered { 1.0 } else { 0.0 },
                    175,
                    window,
                    cx,
                );
            })
            .on_click(move |_, _, cx| {
                drill_into_artist(st_click.clone(), art_model.clone(), cx);
            })
            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                st_ctx.update(cx, |s, cx| {
                    s.context_menu = Some(ContextMenuState {
                        item: art_ctx.clone(),
                        position: pos,
                    });
                    cx.notify();
                });
            })
            .child(hover_pill_layer(
                art_t,
                3.0,
                radii::modal(),
                lerp_hsla(colors::surface(), colors::pill_surface(), art_t),
                lerp_hsla(colors::border_subtle(), colors::border_strong(), art_t),
                colors::hover_glow(),
                0.26,
            ))
            .child(
                div()
                    .size(px(116.))
                    .rounded(radii::pill())
                    .bg(colors::card_placeholder())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        circle_avatar_img(
                            SharedString::from(format!("mart-av-{}-{}", prefix, artist.id)),
                            poster,
                        )
                        .with_fallback(move || {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(crate::ui::theme::ft(28.)))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(colors::text_muted())
                                .child(init.clone())
                                .into_any_element()
                        }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(crate::ui::theme::ft(13.)))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(colors::text_primary())
                    .truncate()
                    .child(ellipsis(artist.name.clone())),
            )
            .into_any_element()
    })
    .into_any_element()
}

fn render_genres_grid(
    genres: &[&crate::backend::models::MusicGenreItem],
    cols: u16,
    grid_id: &'static str,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    if genres.is_empty() {
        return empty_music_box(tr("No music genres found")).into_any_element();
    }

    crate::ui::widgets::virtual_grid::virtual_grid(grid_id, genres.len(), cols, 14., |index| {
        let g = genres[index];
        let st_click = entity.clone();
        let name = g.name.clone();
        let sub = trf(
            "{} albums • {} songs",
            &[&g.album_count.unwrap_or(0), &g.song_count.unwrap_or(0)],
        );
        let gen_key = format!("mgen-{}", g.id);
        let gen_key_h = gen_key.clone();
        let gen_t = transitions::is_hover_animated(&gen_key);
        div()
            .id(SharedString::from(gen_key))
            .relative()
            .cursor(CursorStyle::PointingHand)
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .on_hover(move |hovered, window, cx| {
                transitions::set_target(
                    &gen_key_h,
                    if *hovered { 1.0 } else { 0.0 },
                    175,
                    window,
                    cx,
                );
            })
            .on_click(move |_, _, cx| {
                drill_into_genre(st_click.clone(), name.clone(), cx);
            })
            .child(hover_pill_layer(
                gen_t,
                3.0,
                radii::modal(),
                lerp_hsla(colors::surface(), colors::pill_surface(), gen_t),
                lerp_hsla(colors::border_subtle(), colors::accent(), gen_t),
                colors::accent(),
                0.28,
            ))
            .child(icon(IconName::Disc3, 20., colors::accent()))
            .child(
                div()
                    .text_size(px(crate::ui::theme::ft(15.)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::text_primary())
                    .truncate()
                    .child(ellipsis(g.name.clone())),
            )
            .child(
                div()
                    .text_size(px(crate::ui::theme::ft(11.)))
                    .text_color(colors::text_muted())
                    .truncate()
                    .child(sub),
            )
            .into_any_element()
    })
    .into_any_element()
}

fn render_songs_table(
    songs: &[&MediaItem],
    show_album_col: bool,
    show_artist_col: bool,
    card_bg: Hsla,
    active_track_id: Option<&str>,
    grid_id: &'static str,
    queue_source: MusicQueueSource,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    if songs.is_empty() {
        return empty_music_box(tr("No songs found")).into_any_element();
    }

    let queue_source = Arc::new(queue_source);

    div()
        .w_full()
        .rounded(radii::modal())
        .bg(card_bg)
        .border_1()
        .border_color(colors::border_subtle())
        .overflow_hidden()
        .flex()
        .flex_col()
        // Table Header
        .child(
            div()
                .px(px(16.))
                .py(px(10.))
                .border_b_1()
                .border_color(colors::border_subtle())
                .flex()
                .items_center()
                .gap(px(12.))
                .text_size(px(crate::ui::theme::ft(11.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_muted())
                .child(div().w(px(34.)).child("#"))
                .child(div().flex_1().child(tr("TITLE")))
                .when(show_album_col, |hdr| {
                    hdr.child(div().w(px(220.)).child(tr("ALBUM")))
                })
                .when(show_artist_col, |hdr| {
                    hdr.child(div().w(px(180.)).child(tr("ARTIST")))
                })
                .child(div().w(px(64.)).text_right().child(tr("TIME"))),
        )
        .child(crate::ui::widgets::virtual_grid::virtual_grid(
            grid_id,
            songs.len(),
            1,
            0.,
            |i| {
                let track = songs[i];
                let st_play = entity.clone();
                let st_ctx = entity.clone();
                let queue_click = queue_source.clone();
                let tr_ctx = track.clone();
                let is_playing_row = active_track_id.is_some_and(|id| id == track.ui_key());
                let artist_txt = track
                    .album_artist
                    .clone()
                    .or_else(|| track.artists.as_ref().map(|a| a.join(", ")))
                    .unwrap_or_else(|| "—".to_string());
                let album_txt = track.album.clone().unwrap_or_else(|| "—".to_string());
                let time_txt = format_duration_colon(
                    track
                        .total_duration_seconds
                        .filter(|&s| s > 0)
                        .unwrap_or_else(|| track.duration_minutes.max(0).saturating_mul(60)),
                );

                let row_key = format!("song-row-{}-{}", i, track.id);
                let row_key_h = row_key.clone();
                let row_t = transitions::is_hover_animated(&row_key);
                let base_row_bg = if is_playing_row {
                    with_alpha(colors::accent(), 0.12)
                } else {
                    gpui::Hsla::transparent_black()
                };
                div()
                    .id(SharedString::from(row_key))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(colors::border_faint())
                    .bg(lerp_hsla(base_row_bg, colors::pill_surface(), row_t))
                    .on_hover(move |hovered, window, cx| {
                        transitions::set_target(
                            &row_key_h,
                            if *hovered { 1.0 } else { 0.0 },
                            160,
                            window,
                            cx,
                        );
                    })
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .on_click(move |_, _, cx| {
                        st_play.update(cx, |s, cx| {
                            let q_vec = match queue_click.as_ref() {
                                MusicQueueSource::Catalog(query) => s
                                    .music_songs
                                    .iter()
                                    .filter(|track| music_song_matches_query(track, query))
                                    .cloned()
                                    .collect(),
                                MusicQueueSource::Drilldown => s.music_drill_items.clone(),
                            };
                            s.play_music_queue(q_vec, i, false, cx);
                        });
                    })
                    .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        st_ctx.update(cx, |s, cx| {
                            s.context_menu = Some(ContextMenuState {
                                item: tr_ctx.clone(),
                                position: pos,
                            });
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .w(px(34.))
                            .font_family(crate::ui::theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .text_color(if is_playing_row {
                                colors::accent()
                            } else {
                                colors::text_muted()
                            })
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(IconName::PlayFilled, 11., colors::accent()))
                            .child(
                                div()
                                    .text_size(px(crate::ui::theme::ft(13.)))
                                    .font_weight(if is_playing_row {
                                        gpui::FontWeight::BOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(if is_playing_row {
                                        colors::accent()
                                    } else {
                                        colors::text_primary()
                                    })
                                    .truncate()
                                    .child(ellipsis(track.title.clone())),
                            ),
                    )
                    .when(show_album_col, |row| {
                        row.child(
                            div()
                                .w(px(220.))
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .text_color(colors::text_secondary())
                                .truncate()
                                .child(ellipsis(album_txt)),
                        )
                    })
                    .when(show_artist_col, |row| {
                        row.child(
                            div()
                                .w(px(180.))
                                .text_size(px(crate::ui::theme::ft(12.)))
                                .text_color(colors::text_muted())
                                .truncate()
                                .child(ellipsis(artist_txt)),
                        )
                    })
                    .child(
                        div()
                            .w(px(64.))
                            .text_right()
                            .font_family(crate::ui::theme::FONT_MONO)
                            .text_size(px(crate::ui::theme::ft(12.)))
                            .text_color(colors::text_muted())
                            .child(time_txt),
                    )
                    .into_any_element()
            },
        ))
        .into_any_element()
}

fn music_song_matches_query(track: &MediaItem, query: &str) -> bool {
    query.is_empty()
        || track.title.to_lowercase().contains(query)
        || track
            .album
            .as_deref()
            .is_some_and(|album| album.to_lowercase().contains(query))
        || track
            .album_artist
            .as_deref()
            .is_some_and(|artist| artist.to_lowercase().contains(query))
}

fn empty_music_box(msg: &str) -> impl IntoElement {
    div()
        .py(px(72.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(icon(IconName::ListMusic, 32., colors::text_subtle()))
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(14.)))
                .text_color(colors::text_muted())
                .child(msg.to_string()),
        )
}

fn single_album_has_varied_artists(songs: &[MediaItem], expected_artist: Option<&str>) -> bool {
    let base = expected_artist
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());
    let mut seen: Option<String> = base;
    for t in songs {
        let track_artist = t
            .album_artist
            .as_deref()
            .or_else(|| {
                t.artists
                    .as_ref()
                    .and_then(|a| a.first().map(String::as_str))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_lowercase());
        if let Some(cand) = track_artist {
            match &seen {
                Some(prev) if prev != &cand => return true,
                None => seen = Some(cand),
                _ => {}
            }
        }
    }
    false
}

fn render_music_drilldown_view(
    state: &CrustyFinState,
    drill_title: &str,
    metrics: &DisplayMetrics,
    ambient: &AmbientPagePalette,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    let container = state.music_drill_item.as_ref();
    let media_kind = container
        .and_then(|c| c.media_type.as_deref())
        .unwrap_or("");
    let kind_lc = media_kind.to_ascii_lowercase();
    let is_artist = kind_lc == "musicartist";
    let is_single_album = kind_lc == "musicalbum";
    let trail = music_trail(state, &entity, drill_title);

    let show_album_col = !is_single_album;
    let show_artist_col = if is_artist {
        false
    } else if is_single_album {
        single_album_has_varied_artists(
            &state.music_drill_items,
            state.music_drill_subtitle.as_deref(),
        )
    } else {
        true
    };

    let total_secs: i64 = state
        .music_drill_items
        .iter()
        .map(|t| {
            t.total_duration_seconds
                .filter(|&s| s > 0)
                .unwrap_or_else(|| t.duration_minutes.max(0).saturating_mul(60))
        })
        .sum();

    let art_primary = container
        .map(|m| m.poster_url.clone())
        .filter(|u| !u.is_empty())
        .or_else(|| {
            state
                .music_drill_items
                .first()
                .map(|t| t.poster_url.clone())
                .filter(|u| !u.is_empty())
        })
        .unwrap_or_default();
    let art_fallback = container
        .map(|m| m.backdrop_url.clone())
        .filter(|u| !u.is_empty())
        .or_else(|| {
            state
                .music_drill_items
                .first()
                .map(|t| t.backdrop_url.clone())
                .filter(|u| !u.is_empty())
        })
        .unwrap_or_default();

    let genres: Vec<String> = container
        .map(|m| m.genres.iter().take(3).cloned().collect())
        .unwrap_or_default();

    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(year) = container.map(|c| c.year).filter(|&y| y > 0) {
        meta_parts.push(year.to_string());
    }
    let track_count = state.music_drill_items.len();
    if track_count > 0 {
        meta_parts.push(if track_count == 1 {
            tr("1 track").to_string()
        } else {
            trf("{} tracks", &[&track_count])
        });
    }
    if total_secs > 0 {
        meta_parts.push(format_duration_colon(total_secs));
    }

    let pad_x = metrics.page_pad_x;
    let art_sz = metrics.s(if is_artist { 236.0 } else { 264.0 });
    let hero_h = metrics
        .s(405.0)
        .max(metrics.nav_height + art_sz + metrics.s(70.0));
    let fallback_icon_sz = metrics.s(64.0);
    let art_key = container
        .map(|m| m.id.clone())
        .unwrap_or_else(|| drill_title.to_string());
    let has_tracks = !state.music_drill_items.is_empty();
    let multi_tracks = state.music_drill_items.len() > 1;
    let play_queue = state.music_drill_items.clone();
    let shuffle_queue = state.music_drill_items.clone();
    let st_play_all = entity.clone();
    let st_shuffle = entity.clone();

    let play_all_t = transitions::is_hover_animated("music-drill-play-all");
    let shuffle_t = transitions::is_hover_animated("music-drill-shuffle");
    let play_h = metrics.s(44.0);
    let play_px = metrics.s(26.0);
    let is_light = crate::ui::theme::is_light_mode();
    let hero_top_wash = if ambient.is_tinted {
        lerp_hsla(
            ambient.hero_base,
            ambient.card_placeholder,
            if is_light { 0.48 } else { 0.66 },
        )
    } else {
        ambient.hero_base
    };
    let table_card_bg = if ambient.is_tinted {
        ambient.card_bg
    } else {
        colors::surface()
    };
    let pill_bg = if ambient.is_tinted {
        ambient.card_bg
    } else {
        colors::pill_surface()
    };
    let active_track_id = state
        .music_player
        .as_ref()
        .map(|mp| mp.current_item.ui_key());

    div()
        .w_full()
        .flex_shrink_0()
        .bg(ambient.page_deep)
        .flex()
        .flex_col()
        // Pure album-art-derived color gradient stage (no background photo; toggled by Settings)
        .child(
            div()
                .id("music-hero-stage")
                .relative()
                .w_full()
                .min_h(px(hero_h))
                .overflow_hidden()
                .bg(ambient.page_deep)
                .flex()
                .flex_col()
                .justify_end()
                .when(ambient.is_tinted, |hero| {
                    hero.child(div().absolute().inset_0().bg(linear_gradient(
                        180.0,
                        linear_color_stop(hero_top_wash, 0.0),
                        linear_color_stop(ambient.page_deep, 1.0),
                    )))
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px((hero_h * 0.45).max(160.0)))
                            .bg(linear_gradient(
                                0.0,
                                linear_color_stop(ambient.page_deep, 0.0),
                                linear_color_stop(with_alpha(ambient.page_deep, 0.0), 1.0),
                            )),
                    )
                })
                // Foreground Hero Artwork + Metadata Stack
                .child(
                    div()
                        .relative()
                        .w_full()
                        .px(px(pad_x))
                        .pt(px(metrics.nav_height + metrics.s(26.0)))
                        .pb(px(metrics.s(36.0)))
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(metrics.s(30.0)))
                        .child(
                            div()
                                .size(px(art_sz))
                                .flex_shrink_0()
                                .rounded(if is_artist {
                                    radii::pill()
                                } else {
                                    radii::modal()
                                })
                                .bg(colors::card_placeholder())
                                .border_1()
                                .border_color(colors::border_medium())
                                .shadow(hover_glow(gpui::hsla(0.0, 0.0, 0.0, 1.0), 1.0, 0.48))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if art_primary.is_empty() && art_fallback.is_empty() {
                                    div()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(
                                            if is_artist {
                                                IconName::Users
                                            } else {
                                                IconName::Disc3
                                            },
                                            fallback_icon_sz,
                                            colors::text_subtle(),
                                        ))
                                        .into_any_element()
                                } else if is_artist {
                                    circle_avatar_img(
                                        SharedString::from(format!("mus-drill-av-{}", art_key)),
                                        art_primary,
                                    )
                                    .with_fallback(move || {
                                        div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                IconName::Users,
                                                fallback_icon_sz,
                                                colors::text_subtle(),
                                            ))
                                            .into_any_element()
                                    })
                                    .into_any_element()
                                } else {
                                    cover_img(
                                        SharedString::from(format!("mus-drill-art-{}", art_key)),
                                        art_primary,
                                    )
                                    .rounded(radii::modal())
                                    .with_fallback_uri(art_fallback)
                                    .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(280.))
                                .pb(px(metrics.s(4.0)))
                                .flex()
                                .flex_col()
                                .gap(px(metrics.s(10.0)))
                                .child(breadcrumbs(
                                    "music-drill-trail",
                                    trail,
                                    metrics.t(11.5),
                                    TrailSurface::Page,
                                ))
                                .child(
                                    div()
                                        .text_size(px(metrics.t(44.0)))
                                        .line_height(px(metrics.lh(48.0)))
                                        .font_weight(gpui::FontWeight::BLACK)
                                        .text_color(colors::text_primary())
                                        .child(drill_title.to_string()),
                                )
                                .when_some(state.music_drill_subtitle.clone(), |d, sub| {
                                    d.child(
                                        div()
                                            .text_size(px(metrics.t(18.0)))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(colors::text_secondary())
                                            .child(sub),
                                    )
                                })
                                .child(
                                    div()
                                        .pt(px(2.))
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(8.))
                                        .text_size(px(metrics.t(13.0)))
                                        .text_color(colors::text_muted())
                                        .child(meta_parts.join(" • "))
                                        .children(genres.into_iter().map(|g| {
                                            div()
                                                .px(px(10.))
                                                .py(px(3.))
                                                .rounded(radii::pill())
                                                .bg(pill_bg)
                                                .border_1()
                                                .border_color(colors::border_subtle())
                                                .text_size(px(crate::ui::theme::ft(11.5)))
                                                .text_color(colors::text_secondary())
                                                .child(g)
                                        })),
                                )
                                .when(has_tracks, |d| {
                                    d.child(
                                        div()
                                            .pt(px(metrics.s(8.0)))
                                            .flex()
                                            .items_center()
                                            .gap(px(metrics.s(10.0)))
                                            .child(
                                                div()
                                                    .id("music-drill-play-all")
                                                    .relative()
                                                    .cursor(CursorStyle::PointingHand)
                                                    .h(px(play_h))
                                                    .px(px(play_px))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .text_size(px(metrics.t(13.5)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::on_accent())
                                                    .on_hover(move |hovered, window, cx| {
                                                        transitions::set_target(
                                                            "music-drill-play-all",
                                                            if *hovered { 1.0 } else { 0.0 },
                                                            165,
                                                            window,
                                                            cx,
                                                        );
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        let q_vec = play_queue.clone();
                                                        st_play_all.update(cx, |s, cx| {
                                                            s.play_music_queue(q_vec, 0, false, cx);
                                                        });
                                                    })
                                                    .child(hover_pill_layer(
                                                        play_all_t,
                                                        2.5,
                                                        radii::pill(),
                                                        colors::accent(),
                                                        colors::accent(),
                                                        colors::accent(),
                                                        0.42,
                                                    ))
                                                    .child(icon(
                                                        IconName::PlayFilled,
                                                        metrics.s(14.),
                                                        colors::on_accent(),
                                                    ))
                                                    .child(match kind_lc.as_str() {
                                                        "musicartist" => tr("Play Artist"),
                                                        "playlist" => tr("Play Playlist"),
                                                        "boxset" => tr("Play Collection"),
                                                        "audio" => tr("Play Track"),
                                                        _ => tr("Play Album"),
                                                    }),
                                            )
                                            .when(multi_tracks, |row| {
                                                row.child(
                                                    div()
                                                        .id("music-drill-shuffle")
                                                        .relative()
                                                        .cursor(CursorStyle::PointingHand)
                                                        .h(px(play_h))
                                                        .px(px(metrics.s(20.0)))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(7.))
                                                        .text_size(px(metrics.t(13.0)))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(colors::text_primary())
                                                        .on_hover(move |hovered, window, cx| {
                                                            transitions::set_target(
                                                                "music-drill-shuffle",
                                                                if *hovered { 1.0 } else { 0.0 },
                                                                165,
                                                                window,
                                                                cx,
                                                            );
                                                        })
                                                        .on_click(move |_, _, cx| {
                                                            let q_vec = shuffle_queue.clone();
                                                            st_shuffle.update(cx, |s, cx| {
                                                                s.play_music_queue(
                                                                    q_vec, 0, true, cx,
                                                                );
                                                            });
                                                        })
                                                        .child(hover_pill_layer(
                                                            shuffle_t,
                                                            1.5,
                                                            radii::pill(),
                                                            lerp_hsla(
                                                                pill_bg,
                                                                colors::pill_hover(),
                                                                shuffle_t,
                                                            ),
                                                            lerp_hsla(
                                                                colors::border_subtle(),
                                                                colors::border_strong(),
                                                                shuffle_t,
                                                            ),
                                                            colors::hover_glow(),
                                                            0.24,
                                                        ))
                                                        .child(icon(
                                                            IconName::Shuffle,
                                                            metrics.s(14.),
                                                            colors::text_primary(),
                                                        ))
                                                        .child(tr("Shuffle")),
                                                )
                                            }),
                                    )
                                }),
                        ),
                ),
        )
        // Tracks Table below the hero stage
        .child(
            div()
                .w_full()
                .px(px(pad_x))
                .pt(px(metrics.s(8.0)))
                .pb(px(56.0))
                .child(
                    if state.music_loading && state.music_drill_items.is_empty() {
                        div()
                            .py(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                crate::ui::components::loading_skeleton::status_loading_pill(
                                    "music-tracks-sync",
                                    tr("Loading Tracks...").to_string(),
                                    metrics.scale,
                                ),
                            )
                            .into_any_element()
                    } else {
                        render_songs_table(
                            &state.music_drill_items.iter().collect::<Vec<_>>(),
                            show_album_col,
                            show_artist_col,
                            table_card_bg,
                            active_track_id.as_deref(),
                            "music-drill-songs-grid",
                            MusicQueueSource::Drilldown,
                            entity.clone(),
                        )
                        .into_any_element()
                    },
                ),
        )
}

/// The trail above a music drill-down: the Music list it belongs to, the album's artist when
/// that artist is in the loaded lists, then the page itself.
fn music_trail(
    state: &CrustyFinState,
    entity: &Entity<CrustyFinState>,
    drill_title: &str,
) -> Vec<Crumb> {
    let list = |view: MusicSubView| {
        let st = entity.clone();
        Crumb::link(view.label(), move |_, cx| {
            st.update(cx, |s, cx| s.open_music_list(view, cx))
        })
    };
    let artists_list = if state.music_sub_view == MusicSubView::Artists {
        MusicSubView::Artists
    } else {
        MusicSubView::AlbumArtists
    };
    let container = state.music_drill_item.as_ref();
    let kind = container
        .and_then(|c| c.media_type.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut crumbs = match kind.as_str() {
        // Genre pages have no container item.
        _ if container.is_none() => vec![list(MusicSubView::Genres)],
        "musicalbum" => {
            let artist = container.and_then(|album| loaded_artist(state, album));
            match artist {
                Some(artist) => {
                    let st = entity.clone();
                    let name = artist.name.clone();
                    vec![
                        list(artists_list),
                        Crumb::link(name, move |_, cx| {
                            drill_into_artist(st.clone(), artist.clone(), cx)
                        }),
                    ]
                }
                None => vec![list(MusicSubView::Albums)],
            }
        }
        "musicartist" => vec![list(artists_list)],
        "playlist" => vec![list(MusicSubView::Playlists)],
        "boxset" => vec![list(MusicSubView::Collections)],
        "audio" => vec![list(MusicSubView::Songs)],
        _ => Vec::new(),
    };
    crumbs.push(Crumb::text(drill_title.to_string()));
    crumbs
}

/// Link only an unambiguous artist from the album's server.
fn loaded_artist(state: &CrustyFinState, album: &MediaItem) -> Option<MusicArtist> {
    let name = album.album_artist.as_deref()?.trim();
    if name.is_empty() {
        return None;
    }
    let mut matches = state
        .music_album_artists
        .iter()
        .chain(state.music_artists.iter())
        .filter(|a| {
            a.origin_server_id == album.origin_server_id && a.name.trim().eq_ignore_ascii_case(name)
        });
    let artist = matches.next()?;
    matches
        .all(|other| other.id == artist.id)
        .then(|| artist.clone())
}

fn drill_into_container(entity: Entity<CrustyFinState>, item: MediaItem, cx: &mut gpui::App) {
    let pool = entity.read(cx).pool_view();
    if pool.members().is_empty() {
        return;
    }
    let jf = entity.read(cx).jellyfin.clone();
    let local_songs = entity.read(cx).music_songs.clone();
    let title = item.title.clone();
    let sub = item
        .album_artist
        .clone()
        .or_else(|| item.artists.as_ref().map(|a| a.join(", ")));
    let item_for_req = item.clone();
    let item_for_fallback = item.clone();

    let title_check = title.clone();
    let req_gen = entity.read(cx).view_epoch;

    entity.update(cx, |s, cx| {
        s.push_nav_history();
        s.music_loading = true;
        s.music_drill_title = Some(title);
        s.music_drill_subtitle = sub;
        s.music_drill_item = Some(item);
        s.music_drill_items.clear();
        cx.notify();
    });

    cx.spawn(async move |cx| {
        let mut items = crate::tokio_rt::run_tokio(container_tracks(jf, pool, item_for_req)).await;

        if items.is_empty() {
            items = local_songs
                .into_iter()
                .filter(|t| crate::backend::jellyfin::track_matches_album(t, &item_for_fallback))
                .collect();
            crate::backend::jellyfin::sort_music_tracks(&mut items);
        }

        let _ = entity.update(cx, |s, cx| {
            if s.view_epoch != req_gen {
                return;
            }
            s.music_loading = false;
            if s.music_drill_title.as_deref() == Some(title_check.as_str()) {
                s.music_drill_items = items;
            }
            cx.notify();
        });
    })
    .detach();
}

fn drill_into_artist(entity: Entity<CrustyFinState>, artist: MusicArtist, cx: &mut gpui::App) {
    let pool = entity.read(cx).pool_view();
    if pool.members().is_empty() {
        return;
    }
    let jf = entity.read(cx).jellyfin.clone();
    let local_songs = entity.read(cx).music_songs.clone();
    let Some(view) = entity.read(cx).active_library_view() else {
        return;
    };
    let libraries = view.targets();
    let origins = federation::artist_origins(&artist);
    let artist_name = artist.name.clone();
    let artist_media = artist_to_media_item(&artist);
    let name_check = artist_name.clone();
    let req_gen = entity.read(cx).view_epoch;
    entity.update(cx, |s, cx| {
        s.push_nav_history();
        s.music_loading = true;
        s.music_drill_title = Some(artist_name);
        s.music_drill_subtitle = None;
        s.music_drill_item = Some(artist_media);
        s.music_drill_items.clear();
        cx.notify();
    });

    let name_req = name_check.clone();
    let name_fb = name_check.clone();
    cx.spawn(async move |cx| {
        let mut items = crate::tokio_rt::run_tokio(async move {
            let targets = origins
                .into_iter()
                .map(|o| (o.server_id, o.item_id))
                .collect();
            let per_server = pool
                .fan_out(targets, |tag, s, id| {
                    let parent = libraries
                        .iter()
                        .find(|(server, _)| server == &tag.server_id)
                        .map(|(_, view_id)| view_id.clone());
                    let (jf, name) = (jf.clone(), name_req.clone());
                    async move {
                        let Some(parent) = parent else {
                            return Ok(Vec::new());
                        };
                        jf.fetch_artist_tracks(
                            &s.server_url,
                            &s.user_id,
                            &s.token,
                            &id,
                            &name,
                            &parent,
                        )
                        .await
                    }
                })
                .await;
            federation::merge_tracks(per_server)
        })
        .await;

        if items.is_empty() {
            items = local_songs
                .into_iter()
                .filter(|t| crate::backend::jellyfin::track_matches_artist(t, &name_fb))
                .collect();
            crate::backend::jellyfin::sort_music_tracks(&mut items);
        }

        let _ = entity.update(cx, |s, cx| {
            if s.view_epoch != req_gen {
                return;
            }
            s.music_loading = false;
            if s.music_drill_title.as_deref() == Some(name_check.as_str()) {
                s.music_drill_subtitle = Some(trf("{} tracks", &[&items.len()]));
                s.music_drill_items = items;
            }
            cx.notify();
        });
    })
    .detach();
}

fn drill_into_genre(entity: Entity<CrustyFinState>, genre_name: String, cx: &mut gpui::App) {
    let pool = entity.read(cx).pool_view();
    if pool.members().is_empty() {
        return;
    }
    let jf = entity.read(cx).jellyfin.clone();
    let req_gen = entity.read(cx).view_epoch;
    let Some(view) = entity.read(cx).active_library_view() else {
        return;
    };
    let targets = view.targets();
    let g_check = genre_name.clone();
    entity.update(cx, |s, cx| {
        s.push_nav_history();
        s.music_loading = true;
        s.music_drill_title = Some(genre_name);
        s.music_drill_subtitle = None;
        s.music_drill_item = None;
        s.music_drill_items.clear();
        cx.notify();
    });

    let g_clone = g_check.clone();
    cx.spawn(async move |cx| {
        let items = crate::tokio_rt::run_tokio(async move {
            let per_server = pool
                .fan_out(targets, |_, s, parent| {
                    let (jf, genre) = (jf.clone(), g_clone.clone());
                    async move {
                        jf.fetch_child_items(
                            &s.server_url,
                            &s.user_id,
                            &s.token,
                            Some(&parent),
                            None,
                            Some(&genre),
                            Some("Audio"),
                            300,
                        )
                        .await
                    }
                })
                .await;
            federation::merge_tracks(per_server)
        })
        .await;

        let _ = entity.update(cx, |s, cx| {
            if s.view_epoch != req_gen {
                return;
            }
            s.music_loading = false;
            if s.music_drill_title.as_deref() == Some(g_check.as_str()) {
                s.music_drill_subtitle = Some(trf("{} tracks", &[&items.len()]));
                s.music_drill_items = items;
            }
            cx.notify();
        });
    })
    .detach();
}

fn play_container_first_track(entity: Entity<CrustyFinState>, item: MediaItem, cx: &mut gpui::App) {
    let req_gen = entity.read(cx).view_epoch;
    let pool = entity.read(cx).pool_view();
    if pool.members().is_empty() {
        return;
    }
    let jf = entity.read(cx).jellyfin.clone();
    let local_songs = entity.read(cx).music_songs.clone();
    let item_fb = item.clone();

    cx.spawn(async move |cx| {
        let mut tracks = crate::tokio_rt::run_tokio(container_tracks(jf, pool, item)).await;
        if tracks.is_empty() {
            tracks = local_songs
                .into_iter()
                .filter(|t| crate::backend::jellyfin::track_matches_album(t, &item_fb))
                .collect();
            crate::backend::jellyfin::sort_music_tracks(&mut tracks);
        }

        if !tracks.is_empty() {
            let _ = entity.update(cx, |s, cx| {
                if s.view_epoch == req_gen {
                    s.play_music_queue(tracks, 0, false, cx);
                }
            });
        }
    })
    .detach();
}

/// An album's or playlist's tracks, from the first of its servers that lists any. Every copy
/// of an album holds the same tracks, so one server is enough.
async fn container_tracks(
    jf: std::sync::Arc<crate::backend::jellyfin::JellyfinService>,
    pool: crate::ui::app_state::PoolView,
    item: MediaItem,
) -> Vec<MediaItem> {
    for origin in federation::item_origins(&item) {
        let Some((tag, sess)) = pool.get(Some(&origin.server_id)) else {
            continue;
        };
        let mut copy = item.clone();
        copy.id = origin.item_id.clone();
        copy.merged_origins.clear();
        let Ok(mut tracks) = jf
            .fetch_container_tracks(&sess.server_url, &sess.user_id, &sess.token, &copy)
            .await
        else {
            continue;
        };
        if !tracks.is_empty() {
            federation::tag_items(&mut tracks, tag);
            return tracks;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::{music_song_matches_query, single_album_has_varied_artists};
    use crate::backend::normalizer::normalize_jellyfin_item;

    #[test]
    fn single_album_has_varied_artists_detects_compilations_cleanly() {
        let track = |id: &str, artist: &str| {
            normalize_jellyfin_item(
                &serde_json::json!({
                    "Id": id,
                    "Name": id,
                    "Type": "Audio",
                    "AlbumArtist": artist
                }),
                "http://127.0.0.1:8096",
            )
        };
        let uniform = vec![track("t1", "TOOL"), track("t2", "TOOL")];
        assert!(!single_album_has_varied_artists(&uniform, Some("TOOL")));

        let mixed = vec![track("t1", "Artist A"), track("t2", "Artist B")];
        assert!(single_album_has_varied_artists(
            &mixed,
            Some("Various Artists")
        ));
    }

    #[test]
    fn music_song_search_matches_title_album_and_artist() {
        let track = normalize_jellyfin_item(
            &serde_json::json!({
                "Id": "t1",
                "Name": "Blue Train",
                "Type": "Audio",
                "Album": "Kind of Blue",
                "AlbumArtist": "Miles Davis"
            }),
            "http://127.0.0.1:8096",
        );

        assert!(music_song_matches_query(&track, "train"));
        assert!(music_song_matches_query(&track, "kind of blue"));
        assert!(music_song_matches_query(&track, "miles davis"));
        assert!(!music_song_matches_query(&track, "coltrane"));
    }
}
