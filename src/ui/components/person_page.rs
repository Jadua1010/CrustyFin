//! A person's page, opened from a title's credits: their photo, birth date and bio, then every
//! movie and show they worked on across the connected servers.

use crate::i18n::{tr, trf};
use gpui::{AnyElement, Entity, IntoElement, SharedString, div, prelude::*, px};

use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{AmbientPagePalette, DisplayMetrics, colors, radii};
use crate::ui::widgets::cover_image::cover_img;
use crate::ui::widgets::media_card::render_poster_card_scaled_with_download;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "12 March 1970" from a Jellyfin date ("1970-03-12T00:00:00.0000000Z"); `None` when the date
/// isn't one.
pub fn long_date(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    let (y, rest) = s.split_once('-')?;
    let (m, rest) = rest.split_once('-')?;
    let d = rest.get(..2)?;
    let (y, m, d): (i32, usize, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    // Jellyfin writes 0001-01-01 for "unknown".
    if y <= 1 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!("{d} {} {y}", tr(MONTHS[m - 1])))
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

fn header(
    person: &MediaItem,
    metrics: &DisplayMetrics,
    ambient: &AmbientPagePalette,
) -> AnyElement {
    let photo_w = metrics.s(190.);
    let photo_h = (photo_w * 1.5).round();
    let born = long_date(person.premiere_date.as_deref());
    let place = person
        .production_locations
        .as_ref()
        .and_then(|l| l.first())
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    let born_line = match (born, place) {
        (Some(d), Some(p)) => Some(trf("Born {} in {}", &[&d, &p])),
        (Some(d), None) => Some(trf("Born {}", &[&d])),
        (None, Some(p)) => Some(trf("Born in {}", &[&p])),
        (None, None) => None,
    };
    let name_initials = initials(&person.title);

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(metrics.s(32.)))
        .child(
            div()
                .w(px(photo_w))
                .h(px(photo_h))
                .flex_shrink_0()
                .rounded(radii::media_card())
                .bg(ambient.card_placeholder)
                .border_1()
                .border_color(colors::border_subtle())
                .overflow_hidden()
                .child(
                    cover_img(
                        SharedString::from(format!("person-photo-{}", person.ui_key())),
                        person.poster_url.clone(),
                    )
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(crate::ui::theme::ft(40.)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors::text_muted())
                            .child(name_initials.clone())
                            .into_any_element()
                    }),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pt(px(metrics.s(6.)))
                .flex()
                .flex_col()
                .gap(px(metrics.s(10.)))
                .child(
                    div()
                        .text_size(px(metrics.t(34.)))
                        .line_height(px(metrics.lh(40.)))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(person.title.clone()),
                )
                .when_some(born_line, |col, line| {
                    col.child(
                        div()
                            .text_size(px(metrics.t(14.)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(colors::text_secondary())
                            .child(line),
                    )
                })
                .when(!person.overview.trim().is_empty(), |col| {
                    col.child(
                        div()
                            .max_w(px(820.))
                            .pt(px(metrics.s(4.)))
                            .text_size(px(metrics.t(14.)))
                            .line_height(px(metrics.lh(22.)))
                            .text_color(colors::text_secondary())
                            .child(person.overview.trim().to_string()),
                    )
                }),
        )
        .into_any_element()
}

fn notice(icon_name: IconName, text: String) -> AnyElement {
    div()
        .py(px(56.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(icon(icon_name, 30., colors::text_subtle()))
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(15.)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_secondary())
                .child(text),
        )
        .into_any_element()
}

pub fn render_person_page(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
    ambient: &AmbientPagePalette,
) -> AnyElement {
    let Some(person) = state.selected_media_for_details.as_ref() else {
        return div().into_any_element();
    };
    let titles = &state.person_filmography;
    let pad_x = metrics.page_pad_x;
    let cols = metrics.poster_cols;
    let col_h = metrics.poster_card_h;
    let count = titles.len();
    let loading = state.details_loading && titles.is_empty();

    let body: AnyElement = if loading {
        crate::ui::components::loading_skeleton::render_poster_grid_skeleton(
            "person-skel",
            metrics,
            2,
        )
        .into_any_element()
    } else if titles.is_empty() && state.details_fetch_failed() {
        notice(
            IconName::Info,
            tr("Couldn't reach the server to list their movies and shows").into(),
        )
    } else if titles.is_empty() {
        notice(
            IconName::Film,
            trf(
                "No other movies or shows with {} on your servers",
                &[&person.title],
            ),
        )
    } else {
        crate::ui::widgets::virtual_grid::virtual_grid("person-grid", count, cols, 18., |i| {
            render_poster_card_scaled_with_download(
                &titles[i],
                "person",
                None,
                col_h,
                metrics.card_title_px,
                metrics.card_sub_px,
                metrics.scale,
                state,
                entity.clone(),
            )
            .into_any_element()
        })
        .into_any_element()
    };

    div()
        .w_full()
        .flex_shrink_0()
        .bg(ambient.page_deep)
        .pt(px(metrics.nav_height + metrics.s(36.)))
        .pb(px(64.))
        .px(px(pad_x))
        .flex()
        .flex_col()
        .gap(px(metrics.s(36.)))
        .child(header(person, metrics, ambient))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(metrics.s(16.)))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(metrics.section_title_px))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(colors::text_primary())
                                .child(tr("Movies & Shows")),
                        )
                        .when(count > 0, |row| {
                            row.child(
                                div()
                                    .text_size(px(metrics.t(13.)))
                                    .text_color(colors::text_muted())
                                    .child(if count == 1 {
                                        tr("1 title").to_string()
                                    } else {
                                        trf("{} titles", &[&count])
                                    }),
                            )
                        }),
                )
                .child(body),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::long_date;

    #[test]
    fn birth_dates_read_as_words_and_unknown_ones_are_left_out() {
        assert_eq!(
            long_date(Some("1970-03-12T00:00:00.0000000Z")).as_deref(),
            Some("12 March 1970")
        );
        assert_eq!(
            long_date(Some("1985-11-05")).as_deref(),
            Some("5 November 1985")
        );
        assert_eq!(long_date(Some("0001-01-01T00:00:00.0000000Z")), None);
        assert_eq!(long_date(Some("soon")), None);
        assert_eq!(long_date(None), None);
    }
}
