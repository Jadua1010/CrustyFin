//! Breadcrumb trails: where a page sits, with a link up to each level above it.

use crate::i18n::{tr, trf};
use std::rc::Rc;

use gpui::{App, CursorStyle, Entity, IntoElement, SharedString, Window, div, prelude::*, px};

use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{colors, lerp_hsla, with_alpha};
use crate::ui::transitions;

type CrumbAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// One level of a trail.
pub struct Crumb {
    label: SharedString,
    action: Option<CrumbAction>,
}

impl Crumb {
    /// A level above the page, opened by `action`.
    pub fn link(
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            action: Some(Rc::new(action)),
        }
    }

    /// The page itself, or a level that can't be opened from here.
    pub fn text(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            action: None,
        }
    }
}

/// What a trail is drawn over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrailSurface {
    /// Artwork under a dark scrim, in either theme.
    Media,
    /// The page's own background, which follows the theme.
    Page,
}

/// A trail of `crumbs`, highest level first. Links brighten on hover; the chevrons between levels
/// sit outside them. `id` must be unique on the page.
pub fn breadcrumbs(
    id: &str,
    crumbs: Vec<Crumb>,
    text_px: f32,
    surface: TrailSurface,
) -> impl IntoElement {
    let (link, hover, plain, chevron) = match surface {
        TrailSurface::Media => (
            colors::emerald_light(),
            colors::white(),
            with_alpha(colors::white(), 0.78),
            with_alpha(colors::white(), 0.45),
        ),
        TrailSurface::Page => (
            colors::emerald_light(),
            colors::text_primary(),
            colors::text_secondary(),
            colors::text_subtle(),
        ),
    };
    let gap = (text_px * 0.4).round().max(4.0);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(gap))
        .gap_y(px(2.))
        .text_size(px(text_px))
        .font_weight(gpui::FontWeight::BOLD)
        .children(crumbs.into_iter().enumerate().map(move |(i, crumb)| {
            let label = crumb.label.to_uppercase();
            let level = match crumb.action {
                Some(action) => {
                    let key = format!("{id}-{i}");
                    let t = transitions::is_hover_animated(&key);
                    let hover_key = key.clone();
                    div()
                        .id(SharedString::from(key))
                        .cursor(CursorStyle::PointingHand)
                        .text_color(lerp_hsla(link, hover, t))
                        .on_hover(move |hovered, window, cx| {
                            transitions::set_target(
                                &hover_key,
                                if *hovered { 1.0 } else { 0.0 },
                                150,
                                window,
                                cx,
                            );
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            action(window, cx);
                        })
                        .child(label)
                        .into_any_element()
                }
                None => div().text_color(plain).child(label).into_any_element(),
            };
            // Each chevron stays with the level after it when the trail wraps.
            div()
                .flex()
                .items_center()
                .gap(px(gap))
                .when(i > 0, |d| {
                    d.child(icon(
                        IconName::ChevronRight,
                        (text_px * 0.95).round(),
                        chevron,
                    ))
                })
                .child(level)
        }))
}

/// Where a level of an episode's trail leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EpisodeLevel {
    /// The show, where it normally opens.
    Show,
    /// The show, on the episode's season.
    Season,
    /// The episode itself.
    Here,
}

/// The levels of an episode's trail: its show, its season, then the episode. Levels the episode
/// doesn't name are left out, and without a show id nothing above the episode is a link.
fn episode_levels(episode: &MediaItem) -> Vec<(String, Option<EpisodeLevel>)> {
    let can_open_show = episode
        .series_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let link = |level| can_open_show.then_some(level);
    let mut levels = Vec::new();
    if let Some(show) = episode
        .series_title
        .clone()
        .filter(|s| !s.trim().is_empty())
    {
        levels.push((show, link(EpisodeLevel::Show)));
    }
    if let Some(season) = episode.season_number {
        let target = link(EpisodeLevel::Season).filter(|_| {
            episode
                .season_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
        });
        levels.push((season_label(season), target));
    }
    if let Some(number) = episode.episode_number {
        levels.push((trf("Episode {}", &[&number]), Some(EpisodeLevel::Here)));
    }
    levels
}

/// The trail of an episode: Show › Season › Episode.
pub fn episode_trail(episode: &MediaItem, state: &Entity<CrustyFinState>) -> Vec<Crumb> {
    let ep = Rc::new(episode.clone());
    episode_levels(episode)
        .into_iter()
        .map(|(label, level)| {
            let (st, ep) = (state.clone(), Rc::clone(&ep));
            match level {
                Some(EpisodeLevel::Show) => Crumb::link(label, move |_, cx| {
                    st.update(cx, |s, cx| s.open_show_of(&ep, cx))
                }),
                Some(EpisodeLevel::Season) => Crumb::link(label, move |_, cx| {
                    st.update(cx, |s, cx| s.open_series_of(&ep, cx))
                }),
                Some(EpisodeLevel::Here) | None => Crumb::text(label),
            }
        })
        .collect()
}

/// "Season 2", or "Specials" for season 0.
pub fn season_label(season_number: i32) -> String {
    if season_number == 0 {
        tr("Specials").to_string()
    } else {
        trf("Season {}", &[&season_number])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(series_id: Option<&str>, season: Option<i32>, number: Option<i32>) -> MediaItem {
        let mut ep = crate::backend::normalizer::normalize_jellyfin_item(
            &serde_json::json!({ "Id": "ep1", "Name": "Currahee", "Type": "Episode" }),
            "http://h:8096",
        );
        ep.series_title = Some("Band of Brothers".into());
        ep.series_id = series_id.map(Into::into);
        ep.season_number = season;
        ep.season_id = season.map(|n| format!("season{n}"));
        ep.episode_number = number;
        ep
    }

    #[test]
    fn an_episode_trail_links_its_show_and_season_and_names_the_episode() {
        let levels = episode_levels(&episode(Some("show1"), Some(1), Some(1)));
        assert_eq!(
            levels,
            vec![
                ("Band of Brothers".to_string(), Some(EpisodeLevel::Show)),
                ("Season 1".to_string(), Some(EpisodeLevel::Season)),
                ("Episode 1".to_string(), Some(EpisodeLevel::Here)),
            ]
        );
    }

    #[test]
    fn an_episode_trail_leaves_out_what_the_episode_does_not_name() {
        let specials = episode_levels(&episode(Some("show1"), Some(0), None));
        assert_eq!(
            specials,
            vec![
                ("Band of Brothers".to_string(), Some(EpisodeLevel::Show)),
                ("Specials".to_string(), Some(EpisodeLevel::Season)),
            ]
        );
        let no_show_id = episode_levels(&episode(None, Some(2), Some(5)));
        assert!(
            no_show_id[..2].iter().all(|(_, level)| level.is_none()),
            "nothing to open without the show's id"
        );
        let mut untitled = episode(Some("show1"), None, Some(3));
        untitled.series_title = Some("  ".into());
        assert_eq!(
            episode_levels(&untitled),
            vec![("Episode 3".to_string(), Some(EpisodeLevel::Here))]
        );
    }

    #[test]
    fn missing_season_id_does_not_link_to_the_default_season() {
        let mut ep = episode(Some("show1"), Some(3), Some(4));
        ep.season_id = None;
        let levels = episode_levels(&ep);
        assert_eq!(levels[0].1, Some(EpisodeLevel::Show));
        assert_eq!(levels[1], ("Season 3".into(), None));
    }

    #[test]
    fn season_zero_is_specials() {
        assert_eq!(season_label(0), "Specials");
        assert_eq!(season_label(1), "Season 1");
        assert_eq!(season_label(12), "Season 12");
    }
}
