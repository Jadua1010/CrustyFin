use crate::backend::seerr::{
    SeerrMedia, SeerrMediaInfo, SeerrService,
};
use crate::ui::components::discover_page::SeerrPage;
use crate::ui::widgets::ellipsis_text::ellipsis;
use gpui::{
    AnimationExt, AppContext, Context, CursorStyle, Entity, Focusable, IntoElement, KeyDownEvent,
    ObjectFit, SharedString, SharedUri, Subscription, Window, div, img, prelude::*, px,
};
use crate::i18n::tr;
use std::collections::HashSet;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{colors, radii};
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

pub struct QuickSearchModal {
    app_state: Entity<CrustyFinState>,
    seerr_page: Option<Entity<SeerrPage>>,
    input: Entity<TextInput>,
    selected_idx: usize,
    seerr: Option<SeerrService>,
    seerr_init_error: Option<String>,
    seerr_results: Vec<SeerrMedia>,
    seerr_loading: bool,
    seerr_error: Option<String>,
    seerr_search_epoch: Arc<AtomicU64>,
    seerr_requesting: Option<(String, i64)>,
    seerr_requested: HashSet<(String, i64)>,
    _sub: Subscription,
}

impl QuickSearchModal {
    pub fn new(
        app_state: Entity<CrustyFinState>,
        seerr_page: Option<Entity<SeerrPage>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (seerr, seerr_init_error) = {
            let state = app_state.read(cx);
            (state.seerr.clone(), state.seerr_init_error.clone())
        };
        let input = cx.new(|cx| {
            TextInput::new(cx)
.with_placeholder(tr("Search your library and Seerr..."))
                .text_size(px(crate::ui::theme::ft(15.)))
        });
        let sub = cx.subscribe(&input, |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Change(_) => {
                this.selected_idx = 0;
                this.search_seerr(cx);
                cx.notify();
            }
            TextInputEvent::Submit(_) => {
                this.activate_selected(cx);
            }
        });
        Self {
            app_state,
            seerr_page,
            input,
            selected_idx: 0,
            seerr,
            seerr_init_error,
            seerr_results: Vec::new(),
            seerr_loading: false,
            seerr_error: None,
            seerr_search_epoch: Arc::new(AtomicU64::new(0)),
            seerr_requesting: None,
            seerr_requested: HashSet::new(),
            _sub: sub,
        }
    }

    pub fn focus_input(&self, window: &mut Window, cx: &gpui::App) {
        self.input.read(cx).focus_handle(cx).focus(window);
    }

    fn compute_results(&self, cx: &gpui::App) -> Vec<MediaItem> {
        let q = self.input.read(cx).text().trim().to_lowercase();
        let st = self.app_state.read(cx);
        let mut seen = HashSet::new();
        let mut results = Vec::new();
        for item in st
            .movies_catalog
            .iter()
            .chain(st.shows_catalog.iter())
            .chain(st.youtube_catalog.iter())
            .chain(st.library_items.values().flatten())
            .chain(st.music_albums.iter())
            .chain(st.music_songs.iter())
        {
            // A title shows once: the same item in several lists, or another server's copy of
            // a title already listed.
            let copies: Vec<(String, String)> = crate::backend::federation::item_origins(item)
                .into_iter()
                .map(|o| (o.server_id, o.item_id))
                .collect();
            if copies.iter().any(|c| seen.contains(c)) {
                continue;
            }
            seen.extend(copies);
            if q.is_empty()
                || item.title.to_lowercase().contains(&q)
                || item.genres.iter().any(|g| g.to_lowercase().contains(&q))
                || item
                    .album_artist
                    .as_deref()
                    .map(|a| a.to_lowercase().contains(&q))
                    .unwrap_or(false)
            {
                results.push(item.clone());
                if results.len() >= 18 {
                    break;
                }
            }
        }
        results
    }

    fn activate_selected(&mut self, cx: &mut Context<Self>) {
        let results = self.compute_results(cx);
        if let Some(item) = results.get(self.selected_idx).cloned() {
            self.app_state.update(cx, |s, cx| {
                s.active_modal = None;
                s.open_details(item, cx);
            });
        } else if let Some(media) = self
            .seerr_results
            .get(self.selected_idx.saturating_sub(results.len()))
            .cloned()
        {
            self.open_seerr_media(media, false, cx);
        }
    }

    fn open_seerr_media(&mut self, media: SeerrMedia, request: bool, cx: &mut Context<Self>) {
        let Some(page) = self.seerr_page.clone() else {
            self.seerr_error = Some("The Seerr details page is unavailable.".into());
            cx.notify();
            return;
        };
        self.app_state.update(cx, |state, cx| {
            state.active_modal = None;
            state.select_nav_view("discover", cx);
        });
        page.update(cx, |page, cx| {
            if request {
                page.request_media(media, cx);
            } else {
                page.open_media(media, cx);
            }
        });
    }

    fn search_seerr(&mut self, cx: &mut Context<Self>) {
        let epoch = self
            .seerr_search_epoch
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let query = self.input.read(cx).text().trim().to_string();
        let Some(service) = self
            .seerr
            .clone()
            .filter(|service| service.signed_in_as().is_some())
        else {
            self.seerr_results.clear();
            self.seerr_loading = false;
            self.seerr_error = None;
            return;
        };
        if query.chars().count() < 2 {
            self.seerr_results.clear();
            self.seerr_loading = false;
            self.seerr_error = None;
            return;
        }

        self.seerr_loading = true;
        self.seerr_error = None;
        let search_epoch = self.seerr_search_epoch.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if search_epoch.load(Ordering::Relaxed) != epoch {
                    return Ok(None);
                }
                service.search(&query).await.map(Some)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.seerr_search_epoch.load(Ordering::Relaxed) != epoch {
                    return;
                }
                this.seerr_loading = false;
                match result {
                    Ok(Some(results)) => this.seerr_results = results,
                    Ok(None) => return,
                    Err(error) => this.seerr_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_seerr(&mut self, media: SeerrMedia, cx: &mut Context<Self>) {
        if media.request_status().is_some() {
            return;
        }
        if media.media_type.as_deref() == Some("tv") {
            self.open_seerr_media(media, true, cx);
            return;
        }
        let media_type = media.media_type.as_deref().unwrap_or("movie").to_string();
        let key = (media_type, media.id);
        if self.seerr_requesting.is_some() || self.seerr_requested.contains(&key) {
            return;
        }
        let Some(service) = self.seerr.clone() else {
            return;
        };
        self.seerr_requesting = Some(key.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = crate::tokio_rt::run_tokio(async move {
                service.request_media(&media, None).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.seerr_requesting = None;
                match result {
                    Ok(()) => {
                        this.seerr_requested.insert(key.clone());
                        if let Some(item) = this.seerr_results.iter_mut().find(|item| {
                            item.id == key.1
                                && item.media_type.as_deref().unwrap_or("movie") == key.0
                        }) {
                            item.media_info = Some(SeerrMediaInfo { status: Some(2) });
                        }
                    }
                    Err(error) => this.seerr_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_seerr_result(
        &self,
        media: &SeerrMedia,
        index: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let media_type = media.media_type.as_deref().unwrap_or("movie");
        let key = (media_type.to_string(), media.id);
        let kind = if media_type == "tv" {
            "Series"
        } else {
            "Movie"
        };
        let title = media.display_title().to_string();
        let poster = media
            .poster_path
            .as_deref()
            .filter(|path| path.starts_with('/'))
            .map(|path| format!("https://image.tmdb.org/t/p/w92{path}"));
        let has_poster = poster.is_some();
        let request_status = media.request_status().or_else(|| {
            self.seerr_requested
                .contains(&key)
                .then_some("Already requested")
        });
        let requesting = self.seerr_requesting.as_ref() == Some(&key);
        let request_media = media.clone();
        div()
            .id(SharedString::from(format!(
                "qs-seerr-row-{index}-{}",
                media.id
            )))
            .px(px(10.))
            .py(px(8.))
            .rounded(radii::control())
            .bg(if selected {
                colors::pill_hover()
            } else {
                gpui::rgba(0x00000000).into()
            })
            .on_click(cx.listener({
                let media = media.clone();
                move |this, _, _, cx| this.open_seerr_media(media.clone(), false, cx)
            }))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .w(px(44.))
                    .h(px(62.))
                    .rounded(px(8.))
                    .bg(colors::card_placeholder())
                    .overflow_hidden()
                    .flex_shrink_0()
                    .when_some(poster, |container, uri| {
                        container.child(
                            img(SharedUri::from(uri))
                                .size_full()
                                .rounded(px(8.))
                                .object_fit(ObjectFit::Cover),
                        )
                    })
                    .when(!has_poster, |container| {
                        container.flex().items_center().justify_center().child(icon(
                            IconName::Film,
                            18.,
                            colors::text_subtle(),
                        ))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(10.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::purple_light())
                            .child(format!("SEERR · {kind}")),
                    )
                    .child(
                        div()
                            .text_size(px(crate::ui::theme::ft(14.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_primary())
                            .truncate()
                            .child(ellipsis(title)),
                    )
                    .when_some(media.year(), |row, year| {
                        row.child(
                            div()
                                .text_size(px(crate::ui::theme::ft(11.)))
                                .text_color(colors::text_muted())
                                .child(year.to_string()),
                        )
                    }),
            )
            .child(if let Some(status) = request_status {
                div()
                    .flex_shrink_0()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(radii::pill())
                    .bg(colors::nav_pill_bg())
                    .text_size(px(crate::ui::theme::ft(10.)))
                    .text_color(colors::text_muted())
                    .child(status)
                    .into_any_element()
            } else {
                div()
                    .id(SharedString::from(format!("qs-seerr-request-{}", media.id)))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(radii::pill())
                    .bg(colors::accent())
                    .text_size(px(crate::ui::theme::ft(10.)))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colors::on_accent())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.request_seerr(request_media.clone(), cx)
                    }))
                    .child(if requesting {
                        "Requesting..."
                    } else {
                        "Request"
                    })
                    .into_any_element()
            })
    }
}

impl Render for QuickSearchModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vh = f32::from(window.viewport_size().height);
        let list_max_h = (vh - 220.0).clamp(180.0, 460.0);
        let results = self.compute_results(cx);
        let local_count = results.len();
        let count = local_count + self.seerr_results.len();
        if count == 0 {
            self.selected_idx = 0;
        } else if self.selected_idx >= count {
            self.selected_idx = count - 1;
        }
        let query_is_empty = self.input.read(cx).text().trim().is_empty();
        let query_is_short = self.input.read(cx).text().trim().chars().count() < 2;
        let seerr_signed_out = self
            .seerr
            .as_ref()
            .map(|service| service.signed_in_as().is_none())
            .unwrap_or(false);

        super::modal_backdrop("search-overlay")
            .pt(px((vh * 0.08).clamp(20.0, 64.0)))
            .pb(px(20.))
            .px(px(20.))
            .items_start()
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                let k = ev.keystroke.key.as_str();
                if k == "down" || k == "ArrowDown" {
                    if count > 0 {
                        this.selected_idx = (this.selected_idx + 1) % count;
                        cx.notify();
                    }
                } else if (k == "up" || k == "ArrowUp")
                    && count > 0 {
                        this.selected_idx = if this.selected_idx == 0 {
                            count - 1
                        } else {
                            this.selected_idx - 1
                        };
                        cx.notify();
                    }
            }))
            .child(
                div()
                    .id("search-panel")
                    .w(px(672.))
                    .max_w_full()
                    .rounded(radii::modal())
                    .bg(colors::surface())
                    .border_1()
                    .border_color(colors::border_medium())
                    .shadow_2xl()
                    .overflow_hidden()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.input.read(cx).focus(window);
                        cx.stop_propagation();
                    }))
                    .flex()
                    .flex_col()
                    // Search header (#121214)
                    .child(
                        div()
                            .px(px(18.))
                            .py(px(14.))
                            .bg(colors::search_input_bg())
                            .border_b_1()
                            .border_color(colors::border_subtle())
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(icon(IconName::Search, 18., colors::text_muted()))
                            .child(div().flex_1().min_w(px(0.)).h_full().flex().items_center().child(self.input.clone()))
                            .child(
                                div()
                                    .id("search-close")
                                    .flex_shrink_0()
                                    .cursor(CursorStyle::PointingHand)
                                    .size(px(32.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .hover(|s| s.bg(colors::pill_hover()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.app_state.update(cx, |s, cx| {
                                            s.active_modal = None;
                                            cx.notify();
                                        });
                                    }))
                                    .child(icon(IconName::X, 15., colors::text_secondary())),
                            ),
                    )
                    // Results list
                    .child(
                        div()
                            .id("search-results-list")
                            .max_h(px(list_max_h))
                            .overflow_y_scroll()
                            .p(px(10.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .when(
                                results.is_empty()
                                    && self.seerr_results.is_empty()
                                    && !self.seerr_loading
                                    && self.seerr_error.is_none(),
                                |col| {
                                col.child(
                                    div()
                                        .py(px(42.))
                                        .text_center()
                                        .text_size(px(crate::ui::theme::ft(13.)))
                                        .text_color(colors::text_muted())
.child(if query_is_empty {
                                            tr("Start typing to search your library and Seerr")
                                        } else if query_is_short
                                            && self.seerr.is_some()
                                            && !seerr_signed_out
                                        {
                                            tr("Type at least two characters to search Seerr")
                                        } else {
                                            tr("No matches found")
                                        }),
                                )
                            })
                            .children(results.into_iter().enumerate().map(|(i, item)| {
                                let active = i == self.selected_idx;
                                let m_open = item.clone();
                                let m_play = item.clone();
                                let kind = item.media_type.as_deref().unwrap_or("Movie");
                                let (badge_txt, badge_fg, badge_bg) = if kind.eq_ignore_ascii_case("Series") {
                                    (tr("Series"), colors::purple_light(), gpui::rgba(0xA855F722).into())
                                } else if kind.eq_ignore_ascii_case("Video") {
                                    ("YouTube", colors::red_light(), colors::red_tint())
                                } else if kind.eq_ignore_ascii_case("Audio") || kind.eq_ignore_ascii_case("MusicAlbum") {
                                    (tr("Music"), colors::indigo_pill(), gpui::rgba(0x5C5BF524).into())
                                } else {
                                    (tr("Movie"), colors::blue_light(), colors::blue_tint())
                                };

                                div()
                                    .id(SharedString::from(format!("qs-row-{}-{}", i, item.id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(radii::control())
                                    .bg(if active {
                                        colors::pill_hover()
                                    } else {
                                        gpui::rgba(0x00000000).into()
                                    })
                                    .hover(|s| s.bg(colors::pill_surface()))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.app_state.update(cx, |s, cx| {
                                            s.active_modal = None;
                                            s.open_details(m_open.clone(), cx);
                                        });
                                    }))
                                    .child(
                                        div()
                                            .w(px(44.))
                                            .h(px(62.))
                                            .rounded(px(8.))
                                            .bg(colors::card_placeholder())
                                            .overflow_hidden()
                                            .flex_shrink_0()
                                            .child(
                                                img(SharedUri::from(item.poster_url.clone()))
                                                    .size_full()
                                                    .rounded(px(8.))
                                                    .object_fit(ObjectFit::Cover),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .px(px(7.))
                                                            .py(px(1.5))
                                                            .rounded(px(4.))
                                                            .bg(badge_bg)
                                                            .text_size(px(crate::ui::theme::ft(10.)))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(badge_fg)
                                                            .child(badge_txt),
                                                    )
                                                    .when(item.year > 0, |r| {
                                                        r.child(
                                                            div()
                                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                                .text_color(colors::text_muted())
                                                                .child(item.year.to_string()),
                                                        )
                                                    })
                                                    .when_some(
                                                        crate::ui::widgets::media_card::server_badge(&item),
                                                        |r, server| {
                                                            r.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(3.))
                                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                                    .text_color(colors::text_muted())
                                                                    .child(icon(IconName::Server, 10., colors::text_subtle()))
                                                                    .child(server),
                                                            )
                                                        },
                                                    )
                                                    .when_some(item.community_rating, |r, sc| {
                                                        r.child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(3.))
                                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                                .text_color(colors::amber_light())
                                                                .child(icon(IconName::StarFilled, 10., colors::amber_light()))
                                                                .child(format!("{:.1}", sc)),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(14.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_primary())
                                                    .truncate()
                                                    .child(ellipsis(item.title.clone())),
                                            )
                                            .when(!item.genres.is_empty(), |col| {
                                                col.child(
                                                    div()
                                                        .text_size(px(crate::ui::theme::ft(11.)))
                                                        .text_color(colors::text_muted())
                                                        .truncate()
                                                        .child(ellipsis(item.genres.join(" • "))),
                                                )
                                            }),
                                    )
                                    .when(
                                        !item
                                            .media_type
                                            .as_deref()
                                            .map(|t| t.eq_ignore_ascii_case("MusicAlbum") || t.eq_ignore_ascii_case("MusicArtist") || t.eq_ignore_ascii_case("Playlist") || t.eq_ignore_ascii_case("BoxSet"))
                                            .unwrap_or(false),
                                        |row| {
                                            row.child(
                                                div()
                                                    .id(SharedString::from(format!("qs-play-{}", item.id)))
                                                    .flex_shrink_0()
                                                    .cursor(CursorStyle::PointingHand)
                                                    .px(px(12.))
                                                    .py(px(6.))
                                                    .rounded(radii::pill())
                                                    .bg(colors::accent())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .text_size(px(crate::ui::theme::ft(11.)))
                                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                    .text_color(colors::on_accent())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.app_state.update(cx, |s, cx| {
                                                            s.active_modal = None;
                                                            s.play_item(m_play.clone(), None, None, None, true, cx);
                                                        });
                                                    }))
                                                    .child(icon(IconName::PlayFilled, 10., colors::on_accent()))
                                                    .child(tr("Play")),
                                            )
                                        },
                                    )
                            }))
                            .when(!self.seerr_results.is_empty(), |col| {
                                col.child(
                                    div()
                                        .px(px(10.))
                                        .pt(px(12.))
                                        .pb(px(4.))
                                        .text_size(px(crate::ui::theme::ft(11.)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors::text_muted())
                                        .child("SEERR"),
                                )
                                .children(self.seerr_results.iter().enumerate().map(
                                    |(i, media)| {
                                        self.render_seerr_result(
                                            media,
                                            i,
                                            local_count + i == self.selected_idx,
                                            cx,
                                        )
                                    },
                                ))
                            })
                            .when(self.seerr_loading, |col| {
                                col.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .text_size(px(crate::ui::theme::ft(11.)))
                                        .text_color(colors::text_muted())
                                        .child("Searching Seerr..."),
                                )
                            })
                            .when_some(self.seerr_error.as_ref(), |col, error| {
                                col.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .text_size(px(crate::ui::theme::ft(11.)))
                                        .text_color(colors::red_light())
                                        .child(format!("Seerr search failed: {error}")),
                                )
                            })
                            .when(!query_is_empty && seerr_signed_out, |col| {
                                col.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                .text_color(colors::text_muted())
                                                .child("Sign in to Seerr to search its full catalog."),
                                        )
                                        .child(
                                            div()
                                                .id("quick-search-seerr-login")
                                                .cursor(CursorStyle::PointingHand)
                                                .px(px(10.))
                                                .py(px(5.))
                                                .rounded(radii::pill())
                                                .bg(colors::accent())
                                                .text_size(px(crate::ui::theme::ft(10.)))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(colors::on_accent())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.app_state.update(cx, |state, cx| {
                                                        state.active_modal = None;
                                                        state.select_nav_view("discover", cx);
                                                    });
                                                }))
                                                .child("Sign in"),
                                        ),
                                )
                            })
                            .when(!query_is_empty && self.seerr.is_none(), |col| {
                                col.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .text_size(px(crate::ui::theme::ft(11.)))
                                        .text_color(colors::red_light())
                                        .child(format!(
                                            "Seerr is unavailable: {}",
                                            self.seerr_init_error
                                                .as_deref()
                                                .unwrap_or("connection could not be initialized")
                                        )),
                                )
                            }),
                    )
                    // Footer hints (#101012)
                    .child(
                        div()
                            .px(px(18.))
                            .py(px(10.))
                            .bg(colors::footer_hint_bg())
                            .border_t_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .text_size(px(crate::ui::theme::ft(11.)))
                            .text_color(colors::text_muted())
.child(tr("↑↓ Navigate"))
                            .child(tr("↵ Open / request")),
                    )
                    .with_animation(
                        "qs-fade-in",
                        gpui::Animation::new(std::time::Duration::from_millis(140))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.2 + delta * 0.8),
                    ),
            )
    }
}
