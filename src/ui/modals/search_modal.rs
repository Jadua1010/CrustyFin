use gpui::{
    AnimationExt, AppContext, Context, CursorStyle, Entity, Focusable, IntoElement, KeyDownEvent,
    ObjectFit, SharedString, SharedUri, Subscription, Window, div, img, prelude::*, px,
};
use crate::i18n::tr;
use crate::ui::widgets::ellipsis_text::ellipsis;
use std::collections::HashSet;

use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{colors, radii};
use crate::ui::widgets::text_input::{TextInput, TextInputEvent};

pub struct QuickSearchModal {
    app_state: Entity<CrustyFinState>,
    input: Entity<TextInput>,
    selected_idx: usize,
    _sub: Subscription,
}

impl QuickSearchModal {
    pub fn new(app_state: Entity<CrustyFinState>, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Search movies, TV series, episodes, YouTube, music..."))
                .text_size(px(crate::ui::theme::ft(15.)))
        });
        let sub = cx.subscribe(&input, |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Change(_) => {
                this.selected_idx = 0;
                cx.notify();
            }
            TextInputEvent::Submit(_) => {
                this.activate_selected(cx);
            }
        });
        Self {
            app_state,
            input,
            selected_idx: 0,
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
        }
    }
}

impl Render for QuickSearchModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vh = f32::from(window.viewport_size().height);
        let list_max_h = (vh - 220.0).clamp(180.0, 460.0);
        let results = self.compute_results(cx);
        if self.selected_idx >= results.len() && !results.is_empty() {
            self.selected_idx = results.len() - 1;
        }
        let count = results.len();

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
                            .when(results.is_empty(), |col| {
                                col.child(
                                    div()
                                        .py(px(42.))
                                        .text_center()
                                        .text_size(px(crate::ui::theme::ft(13.)))
                                        .text_color(colors::text_muted())
                                        .child(tr("No library matches found")),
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
                            })),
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
                            .child(tr("↵ Open Details")),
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
