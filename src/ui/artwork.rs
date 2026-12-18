//! Warm the same two GPUI caches the cards and detail pages render from.
use std::time::Duration;

use gpui::{
    App, Context, Entity, EventEmitter, Resource, RetainAllImageCache, SharedUri, Task, Window,
};

use super::app_state::{CrustyFinState, ViewCategory, classify_library, filter_and_sort_catalog};
use super::app_view::CrustyFinApp;
use super::widgets::cover_image::load_cached_uri;
use crate::backend::models::MediaItem;

const POSTERS_PER_TAB: usize = 12;
const MAX_IN_FLIGHT: usize = 4;

pub(super) struct CardHover {
    key: String,
    art: Option<Vec<Resource>>,
}

impl EventEmitter<CardHover> for CrustyFinState {}

pub(super) fn card_hover(
    state: &Entity<CrustyFinState>,
    item: &MediaItem,
    hovered: bool,
    cx: &mut App,
) {
    let art = hovered.then(|| {
        let background = if item.backdrop_url.is_empty() {
            &item.poster_url
        } else {
            &item.backdrop_url
        };
        [Some(background), item.logo_url.as_ref()]
            .into_iter()
            .flatten()
            .filter(|url| !url.is_empty())
            .map(|url| Resource::Uri(SharedUri::from(url.clone())))
            .collect()
    });
    state.update(cx, |_, cx| {
        cx.emit(CardHover {
            key: item.ui_key(),
            art,
        })
    });
}

#[derive(Default)]
pub(super) struct ArtworkPrefetch {
    revision: Option<u64>,
    queue_tabs: bool,
    posters: Vec<SharedUri>,
    hover: Option<(String, Task<()>)>,
    pending_details: Option<Vec<Resource>>,
    last_details: Vec<Resource>,
}

impl ArtworkPrefetch {
    pub fn on_hover(&mut self, event: &CardHover, cx: &mut Context<CrustyFinApp>) {
        let Some(art) = event.art.clone() else {
            if self
                .hover
                .as_ref()
                .is_some_and(|(key, _)| key == &event.key)
            {
                self.hover = None;
                self.pending_details = None;
            }
            return;
        };
        // Dropping the previous task cancels it when the pointer sweeps across a row.
        self.pending_details = None;
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(140))
                .await;
            let _ = this.update(cx, |view, cx| {
                view.artwork.pending_details = Some(art);
                cx.notify();
            });
        });
        self.hover = Some((event.key.clone(), task));
    }

    pub fn warm(
        &mut self,
        state: &Entity<CrustyFinState>,
        cache: &Entity<RetainAllImageCache>,
        window: &mut Window,
        cx: &mut Context<CrustyFinApp>,
    ) {
        let state = state.read(cx);
        if state.active_session.is_none()
            || state.active_inbuilt_player.is_some()
            || state.active_pip_session.is_some()
            || state.selected_media_for_details.is_some()
        {
            self.hover = None;
            self.pending_details = None;
            return;
        }
        let home = state.active_view_category() == ViewCategory::Home;
        if home && self.revision != Some(state.catalog_revision) {
            self.revision = Some(state.catalog_revision);
            // Paint Home before even sorting the two catalogs. Keep the usual
            // first-paint requests ahead of speculative work in the HTTP queue.
            self.queue_tabs = true;
            let id = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(id));
            return;
        }
        if home && self.queue_tabs {
            self.queue_tabs = false;
            self.posters = first_tab_images(state);
        }
        if let Some(art) = self.pending_details.take() {
            // A speculative full-size backdrop should not stay resident for every
            // card the pointer has ever rested on.
            cache.update(cx, |cache, cx| {
                for old in &self.last_details {
                    if !art.contains(old) {
                        cache.remove(old, window, cx);
                    }
                }
                for source in &art {
                    let _ = cache.load(source, window, cx);
                }
            });
            self.last_details = art;
        }
        if home {
            // A pending load schedules a repaint when it finishes. On that paint
            // remove completed entries and fill only the vacated slots.
            advance_queue(&mut self.posters, |uri| {
                load_cached_uri(uri, window, cx).is_some()
            });
        }
    }
}

fn advance_queue(queue: &mut Vec<SharedUri>, mut ready: impl FnMut(&SharedUri) -> bool) {
    let mut loading = 0;
    queue.retain(|uri| {
        if loading == MAX_IN_FLIGHT {
            return true;
        }
        if ready(uri) {
            return false;
        }
        loading += 1;
        true
    });
}

fn first_tab_images(state: &CrustyFinState) -> Vec<SharedUri> {
    let views = state.visible_nav_views();
    let visible = |category| views.iter().any(|v| classify_library(v) == category);
    let mut urls = Vec::new();
    if visible(ViewCategory::TvShows) {
        for ep in state.next_up_shows.iter().take(6) {
            let thumb = ep
                .thumb_url
                .as_ref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&ep.backdrop_url);
            push_image(&mut urls, thumb);
        }
    }
    let first = |category, items, filter, sort, genre| {
        if !visible(category) {
            return Vec::new();
        }
        filter_and_sort_catalog(items, filter, sort, genre, "")
    };
    let shows = first(
        ViewCategory::TvShows,
        &state.shows_catalog,
        state.shows_filter,
        state.shows_sort,
        state.shows_genre.as_deref(),
    );
    let movies = first(
        ViewCategory::Movies,
        &state.movies_catalog,
        state.movies_filter,
        state.movies_sort,
        state.movies_genre.as_deref(),
    );
    append_posters(&mut urls, &shows, &movies);
    urls
}

fn append_posters(urls: &mut Vec<SharedUri>, shows: &[&MediaItem], movies: &[&MediaItem]) {
    for i in 0..POSTERS_PER_TAB {
        for items in [shows, movies] {
            if let Some(item) = items.get(i) {
                push_image(urls, &item.poster_url);
            }
        }
    }
}

fn push_image(urls: &mut Vec<SharedUri>, url: &str) {
    if !url.is_empty() && !urls.iter().any(|u| u.as_ref() == url) {
        urls.push(SharedUri::from(url.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posters_interleave_tabs_deduplicate_and_stop_after_the_first_cards() {
        let item = |i| {
            crate::backend::normalizer::normalize_jellyfin_item(
                &serde_json::json!({"Id":format!("show-{i}"), "Name":"Title", "Type":"Series"}),
                "https://example.invalid",
            )
        };
        let shows: Vec<_> = (0..50).map(item).collect();
        let movie = item(100);
        let mut urls = Vec::new();
        push_image(&mut urls, "");
        append_posters(
            &mut urls,
            &shows.iter().collect::<Vec<_>>(),
            &[&movie, &shows[1]],
        );
        assert_eq!(urls.len(), POSTERS_PER_TAB + 1);
        assert_eq!(urls[0].as_ref(), shows[0].poster_url);
        assert_eq!(urls[1].as_ref(), movie.poster_url);
        assert_eq!(urls[2].as_ref(), shows[1].poster_url);
    }

    #[test]
    fn only_free_request_slots_are_refilled() {
        let mut urls: Vec<_> = (0..20).map(|i| SharedUri::from(i.to_string())).collect();
        let mut visited = Vec::new();
        advance_queue(&mut urls, |url| {
            visited.push(url.to_string());
            false
        });
        assert_eq!(visited, ["0", "1", "2", "3"]);
        visited.clear();
        advance_queue(&mut urls, |url| {
            visited.push(url.to_string());
            url.as_ref() == "1"
        });
        assert_eq!(visited, ["0", "1", "2", "3", "4"]);
        advance_queue(&mut urls, |_| true);
        assert!(urls.is_empty());
    }
}
