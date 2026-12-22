//! Taking a title off the Home screen's Continue Watching or Next Up row, and Undo.
//!
//! Continue Watching lists what has a resume point, so taking a title off it clears that point
//! on the server, for every copy that has one. The title then leaves Continue Watching in every
//! Jellyfin app. Jellyfin can't hide a show from Next Up, so that is remembered on this device
//! for the account (`HiddenNextUp`) until Next Up offers another episode of the show.

use crate::i18n::{tr, trf};
use std::sync::Arc;

use futures::future::join_all;
use gpui::{Context, WeakEntity};

use super::{CrustyFinState, ToastAction, UserChange};
use crate::backend::federation;
use crate::backend::jellyfin::{JellyfinService, user_facing_error};
use crate::backend::models::{HiddenNextUp, JellyfinSession, MediaItem};

/// Jellyfin keeps positions in ticks of 100 ns.
const TICKS_PER_SECOND: i64 = 10_000_000;

/// A Home row a title can be taken off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeRow {
    ContinueWatching,
    NextUp,
}

impl HomeRow {
    pub fn name(self) -> &'static str {
        match self {
            Self::ContinueWatching => tr("Continue Watching"),
            Self::NextUp => tr("Next Up"),
        }
    }
}

/// Cards taken off a row and where they were, so Undo can put them back: the row as shown, and
/// each server's own list that it is built from.
#[derive(Debug, Clone, Default)]
struct TakenCards {
    shown: Vec<(usize, MediaItem)>,
    per_server: Vec<(String, usize, MediaItem)>,
}

/// The last title taken off a row, kept for its toast's Undo.
#[derive(Debug, Clone)]
pub(super) struct RowRemoval {
    id: u64,
    generation: u64,
    row: HomeRow,
    title: String,
    taken: TakenCards,
    undo: Undo,
}

#[derive(Debug, Clone)]
enum Undo {
    /// The copies whose resume points were cleared, with the points they had.
    ResumePoints(Vec<CopyPosition>),
    /// The entries now hiding the show.
    Hidden(Vec<HiddenNextUp>),
}

/// One copy of a title and its resume point, in seconds.
#[derive(Debug, Clone)]
struct CopyPosition {
    server_id: String,
    user_id: Option<String>,
    item_id: String,
    secs: i64,
}

/// A resume point to set on one copy, with the account to set it as (none when that server
/// isn't connected).
#[derive(Debug, Clone)]
struct PositionWrite {
    server_id: String,
    item_id: String,
    ticks: i64,
    session: Option<JellyfinSession>,
}

impl CrustyFinState {
    /// The Continue Watching card showing `item`, when it is on that row.
    pub fn continue_watching_card(&self, item: &MediaItem) -> Option<&MediaItem> {
        self.continue_watching.iter().find(|c| c.same_card(item))
    }

    /// The Next Up card of `item`'s show. `item` is the show or any of its episodes.
    pub fn next_up_card(&self, item: &MediaItem) -> Option<&MediaItem> {
        let shows = shows_of(item);
        if shows.is_empty() {
            return None;
        }
        self.next_up_shows
            .iter()
            .find(|card| shows_of(card).iter().any(|s| shows.contains(s)))
    }

    /// Take `item` off Continue Watching by clearing its resume point on the server, on every
    /// copy that has one. The toast offers Undo, which sets the points back.
    pub fn remove_from_continue_watching(&mut self, item: &MediaItem, cx: &mut Context<Self>) {
        let Some(card) = self.continue_watching_card(item).cloned() else {
            return;
        };
        let origins = federation::item_origins(&card);
        let resumable: Vec<_> = origins
            .iter()
            .filter(|o| o.state.progress.unwrap_or(0) > 0)
            .cloned()
            .collect();
        let copies: Vec<CopyPosition> = if resumable.is_empty() {
            origins
        } else {
            resumable
        }
        .into_iter()
        .map(|o| CopyPosition {
            secs: o.state.progress.unwrap_or(0).max(0),
            server_id: o.server_id,
            user_id: o.user_id,
            item_id: o.item_id,
        })
        .collect();
        let writes = self.position_writes(&copies, |_| 0);
        let taken = self.take_cards(HomeRow::ContinueWatching, &card);
        let removal = self.new_removal(
            HomeRow::ContinueWatching,
            row_title(&card),
            taken,
            Undo::ResumePoints(copies),
        );
        cx.notify();

        let jf = self.jellyfin.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let results = crate::tokio_rt::run_tokio(send_positions(jf, writes)).await;
            let _ = this.update(cx, |state, cx| state.finish_clearing(removal, results, cx));
        })
        .detach();
    }

    /// Take `item`'s show off Next Up on this device, until Next Up offers another episode.
    pub fn remove_from_next_up(&mut self, item: &MediaItem, cx: &mut Context<Self>) {
        let Some(card) = self.next_up_card(item).cloned() else {
            return;
        };
        let pool = self.pool_view();
        let entries: Vec<HiddenNextUp> = federation::item_origins(&card)
            .into_iter()
            .filter_map(|o| {
                let user_id = o
                    .user_id
                    .or_else(|| pool.get(Some(&o.server_id)).map(|(_, s)| s.user_id.clone()))?;
                Some(HiddenNextUp {
                    series_id: o.series_id?,
                    server_id: o.server_id,
                    user_id,
                    episode_id: o.item_id,
                })
            })
            .collect();
        if entries.is_empty() {
            self.show_toast(tr("This show can't be taken off Next Up"), true, cx);
            return;
        }
        for entry in &entries {
            if !self.next_up_hidden.contains(entry) {
                self.next_up_hidden.push(entry.clone());
            }
        }
        self.save_hidden_next_up();
        let taken = self.take_cards(HomeRow::NextUp, &card);
        let removal = self.new_removal(
            HomeRow::NextUp,
            show_title(&card),
            taken,
            Undo::Hidden(entries),
        );
        self.offer_undo(removal, cx);
    }

    /// Put back what the removal `id` took off its row, if it is still the latest one.
    pub fn undo_row_removal(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(removal) = self.row_removal.take_if(|r| r.id == id) else {
            return;
        };
        self.toast = None;
        cx.notify();
        if removal.generation != self.content_generation {
            return;
        }
        let RowRemoval {
            row,
            title,
            taken,
            undo,
            generation,
            ..
        } = removal;
        match undo {
            Undo::Hidden(entries) => {
                self.next_up_hidden.retain(|h| !entries.contains(h));
                self.save_hidden_next_up();
                self.put_back(row, taken);
            }
            Undo::ResumePoints(copies) => {
                let writes = self.position_writes(&copies, |c| c.secs);
                let jf = self.jellyfin.clone();
                cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    let results = crate::tokio_rt::run_tokio(send_positions(jf, writes)).await;
                    let _ = this.update(cx, |state, cx| {
                        if state.content_generation != generation {
                            return;
                        }
                        let restored = results.iter().filter(|(_, r)| r.is_ok()).count();
                        if restored > 0 {
                            state.put_back(row, taken);
                        }
                        for (w, outcome) in &results {
                            if outcome.is_ok() {
                                let secs = w.ticks / TICKS_PER_SECOND;
                                state.apply_user_change(
                                    &w.server_id,
                                    &w.item_id,
                                    UserChange::Progress(secs),
                                );
                            }
                        }
                        if let Some((w, err)) = first_failure(&results) {
                            let place = state.on_server(&w.server_id);
                            state.show_toast(
                                trf(
                                    "Couldn't put {} back on Continue Watching{}: {}",
                                    &[&title, &place, &err],
                                ),
                                true,
                                cx,
                            );
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// Keep the hidden shows, the newest `HiddenNextUp::MAX_KEPT` of them.
    pub(super) fn save_hidden_next_up(&mut self) {
        let extra = self
            .next_up_hidden
            .len()
            .saturating_sub(HiddenNextUp::MAX_KEPT);
        self.next_up_hidden.drain(..extra);
        let _ = self.cache.set_hidden_next_up(&self.next_up_hidden);
    }

    fn finish_clearing(
        &mut self,
        removal: RowRemoval,
        results: Vec<(PositionWrite, Result<(), String>)>,
        cx: &mut Context<Self>,
    ) {
        if self.content_generation != removal.generation {
            return;
        }
        let Some((w, err)) = first_failure(&results) else {
            for (w, _) in &results {
                self.apply_user_change(&w.server_id, &w.item_id, UserChange::Progress(0));
            }
            self.offer_undo(removal, cx);
            return;
        };
        // A copy that kept its resume point keeps the title on the row.
        let message = trf(
            "Couldn't remove {} from Continue Watching{}: {}",
            &[&removal.title, &self.on_server(&w.server_id), &err],
        );
        self.put_back(removal.row, removal.taken);
        for (w, outcome) in &results {
            if outcome.is_ok() {
                self.apply_user_change(&w.server_id, &w.item_id, UserChange::Progress(0));
            }
        }
        self.show_toast(message, true, cx);
    }

    fn new_removal(
        &mut self,
        row: HomeRow,
        title: String,
        taken: TakenCards,
        undo: Undo,
    ) -> RowRemoval {
        let id = self.next_removal_id;
        self.next_removal_id += 1;
        RowRemoval {
            id,
            generation: self.content_generation,
            row,
            title,
            taken,
            undo,
        }
    }

    fn offer_undo(&mut self, removal: RowRemoval, cx: &mut Context<Self>) {
        let message = trf("Removed {} from {}", &[&removal.title, &removal.row.name()]);
        let action = ToastAction::UndoRemoval(removal.id);
        self.row_removal = Some(removal);
        self.show_toast_with_action(message, action, cx);
    }

    /// " on <server>" when several servers are shown, so a failure says which one.
    fn on_server(&self, server_id: &str) -> String {
        if !self.federation_active() {
            return String::new();
        }
        self.pool_view()
            .get(Some(server_id))
            .map(|(tag, _)| trf(" on {}", &[&tag.server_name]))
            .unwrap_or_default()
    }

    fn position_writes(
        &self,
        copies: &[CopyPosition],
        secs: impl Fn(&CopyPosition) -> i64,
    ) -> Vec<PositionWrite> {
        let pool = self.pool_view();
        copies
            .iter()
            .map(|c| PositionWrite {
                server_id: c.server_id.clone(),
                item_id: c.item_id.clone(),
                ticks: secs(c).max(0) * TICKS_PER_SECOND,
                // Only the account the copy came from may change it.
                session: pool
                    .get(Some(&c.server_id))
                    .filter(|(_, s)| c.user_id.as_ref().is_none_or(|u| u == &s.user_id))
                    .map(|(_, s)| s.clone()),
            })
            .collect()
    }

    fn row_mut(&mut self, row: HomeRow) -> &mut Vec<MediaItem> {
        match row {
            HomeRow::ContinueWatching => &mut self.continue_watching,
            HomeRow::NextUp => &mut self.next_up_shows,
        }
    }

    fn take_cards(&mut self, row: HomeRow, card: &MediaItem) -> TakenCards {
        let origins = federation::item_origins(card);
        let is_card = |m: &MediaItem| {
            origins
                .iter()
                .any(|o| m.has_origin(Some(o.server_id.as_str()), &o.item_id))
        };
        let mut taken = TakenCards {
            shown: take_where(self.row_mut(row), is_card),
            per_server: Vec::new(),
        };
        for (server, snap) in &mut self.federation_snapshots {
            let list = match row {
                HomeRow::ContinueWatching => &mut snap.continue_watching,
                HomeRow::NextUp => &mut snap.next_up,
            };
            taken.per_server.extend(
                take_where(list, is_card)
                    .into_iter()
                    .map(|(i, m)| (server.clone(), i, m)),
            );
        }
        taken
    }

    fn put_back(&mut self, row: HomeRow, taken: TakenCards) {
        restore(self.row_mut(row), taken.shown);
        for (server, i, card) in taken.per_server {
            if let Some(snap) = self.federation_snapshots.get_mut(&server) {
                let list = match row {
                    HomeRow::ContinueWatching => &mut snap.continue_watching,
                    HomeRow::NextUp => &mut snap.next_up,
                };
                restore(list, vec![(i, card)]);
            }
        }
    }
}

/// Set each resume point, every server at once. A server that isn't connected fails.
async fn send_positions(
    jf: Arc<JellyfinService>,
    writes: Vec<PositionWrite>,
) -> Vec<(PositionWrite, Result<(), String>)> {
    join_all(writes.into_iter().map(|w| {
        let jf = jf.clone();
        async move {
            let outcome = match &w.session {
                Some(s) => jf
                    .set_resume_position(&s.server_url, &s.user_id, &w.item_id, w.ticks, &s.token)
                    .await
                    .map_err(|e| user_facing_error(&e)),
                None => Err(tr("the server isn't connected").to_string()),
            };
            (w, outcome)
        }
    }))
    .await
}

fn first_failure(
    results: &[(PositionWrite, Result<(), String>)],
) -> Option<(&PositionWrite, &String)> {
    results
        .iter()
        .find_map(|(w, r)| r.as_ref().err().map(|e| (w, e)))
}

/// The shows `item` belongs to, as (server, show id): a show's own copies, or an episode's shows.
fn shows_of(item: &MediaItem) -> Vec<(String, String)> {
    let is_show = item
        .media_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("Series"));
    federation::item_origins(item)
        .into_iter()
        .filter_map(|o| {
            let show = if is_show {
                Some(o.item_id)
            } else {
                o.series_id
            }?;
            Some((o.server_id, show)).filter(|(_, s)| !s.is_empty())
        })
        .collect()
}

/// How a toast names a Continue Watching title: an episode by its show and number.
fn row_title(item: &MediaItem) -> String {
    match (
        item.series_title.as_deref(),
        item.season_number,
        item.episode_number,
    ) {
        (Some(show), Some(s), Some(e)) if !show.trim().is_empty() => {
            format!("{show} S{s:02}E{e:02}")
        }
        _ => item.title.clone(),
    }
}

fn show_title(card: &MediaItem) -> String {
    card.series_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| card.title.clone())
}

/// Remove the cards `pick` chooses, noting where each was.
fn take_where(
    list: &mut Vec<MediaItem>,
    pick: impl Fn(&MediaItem) -> bool,
) -> Vec<(usize, MediaItem)> {
    let mut taken = Vec::new();
    let mut i = 0;
    list.retain(|m| {
        let keep = !pick(m);
        if !keep {
            taken.push((i, m.clone()));
        }
        i += 1;
        keep
    });
    taken
}

/// Put cards back where they were, first to last, skipping any the list has again by now.
fn restore(list: &mut Vec<MediaItem>, cards: Vec<(usize, MediaItem)>) {
    for (i, card) in cards {
        if !list.iter().any(|m| m.same_card(&card)) {
            list.insert(i.min(list.len()), card);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::normalizer::normalize_jellyfin_item;

    fn item(server: &str, id: &str, kind: &str, series: Option<&str>) -> MediaItem {
        let mut m = normalize_jellyfin_item(
            &serde_json::json!({ "Id": id, "Name": id, "Type": kind, "SeriesId": series }),
            "http://jf",
        );
        m.origin_server_id = Some(server.into());
        m.origin_user_id = Some("me".into());
        m
    }

    fn ids(list: &[MediaItem]) -> Vec<&str> {
        list.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn taken_cards_go_back_where_they_were_once() {
        let mut row: Vec<_> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| item("home", id, "Movie", None))
            .collect();
        let taken = take_where(&mut row, |m| m.id == "b" || m.id == "d");
        assert_eq!(ids(&row), ["a", "c"]);
        // A reload brought "d" back meanwhile: it isn't doubled.
        row.push(item("home", "d", "Movie", None));
        restore(&mut row, taken);
        assert_eq!(ids(&row), ["a", "b", "c", "d"]);
    }

    #[test]
    fn a_show_and_its_episodes_share_a_next_up_card_on_their_own_server_only() {
        let show = item("home", "bob", "Series", None);
        let episode = item("home", "bob-e3", "Episode", Some("bob"));
        let elsewhere = item("away", "bob-e3", "Episode", Some("bob"));
        let movie = item("home", "heat", "Movie", None);
        assert_eq!(shows_of(&show), [("home".to_string(), "bob".to_string())]);
        assert_eq!(shows_of(&episode), shows_of(&show));
        assert_ne!(shows_of(&elsewhere), shows_of(&show));
        assert!(shows_of(&movie).is_empty());
    }

    #[test]
    fn toasts_name_an_episode_by_its_show() {
        let mut ep = item("home", "e1", "Episode", Some("bob"));
        ep.title = "Currahee".into();
        ep.series_title = Some("Band of Brothers".into());
        ep.season_number = Some(1);
        ep.episode_number = Some(1);
        assert_eq!(row_title(&ep), "Band of Brothers S01E01");
        assert_eq!(show_title(&ep), "Band of Brothers");
        let film = item("home", "heat", "Movie", None);
        assert_eq!(row_title(&film), film.title);
    }
}
