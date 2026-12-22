//! Info on hover for Home's cards: resting the pointer on a card for a moment opens a panel beside
//! it with the synopsis and the languages it can be watched in. Turned on in Settings.
//!
//! The pause is one timer, not an animation, so the window isn't redrawn while waiting. The panel
//! goes on whichever side of the card has room, measured from where the card was last drawn, and
//! is kept inside the window.

use crate::i18n::tr;
use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::{AnyElement, App, Bounds, Corner, Pixels, Window, anchored, canvas, div, point, prelude::*, px};

use crate::backend::languages::{self, LanguageSummary};
use crate::backend::metadata::truncate_text_at_word;
use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::theme::{self, DisplayMetrics, colors, radii};

/// How long the pointer rests on a card before its panel opens.
const DELAY: Duration = Duration::from_millis(550);
const PANEL_W: f32 = 320.0;
const GAP: f32 = 12.0;
/// The least room kept between the panel and the window's edges.
const EDGE: f32 = 8.0;

thread_local! {
    /// The card under the pointer, and since when.
    static HOVERED: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
    /// Where that card was drawn last, in window coordinates.
    static BOUNDS: RefCell<Option<(String, Bounds<Pixels>)>> = const { RefCell::new(None) };
}

/// What a Home row needs to show card info; `None` while the setting is off.
#[derive(Debug, Clone)]
pub struct HoverInfo {
    subtitle_pref: String,
    vw: f32,
    scale: f32,
    text_scale: f32,
}

impl HoverInfo {
    pub fn for_home(state: &CrustyFinState, metrics: &DisplayMetrics) -> Option<Self> {
        state.home_prefs.home_hover_info.then(|| Self {
            subtitle_pref: state.media_prefs.preferred_subtitle_language.clone(),
            vw: metrics.vw,
            scale: metrics.scale,
            text_scale: metrics.text_scale,
        })
    }
}

/// Call from a card's `on_hover`.
pub fn card_hovered(card_key: &str, hovered: bool, window: &mut Window, cx: &mut App) {
    if hovered {
        HOVERED.with_borrow_mut(|h| *h = Some((card_key.to_string(), Instant::now())));
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(DELAY).await;
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
    } else {
        HOVERED.with_borrow_mut(|h| {
            if h.as_ref().is_some_and(|(key, _)| key == card_key) {
                *h = None;
            }
        });
    }
}

fn is_open(card_key: &str) -> bool {
    HOVERED.with_borrow(|h| {
        h.as_ref()
            .is_some_and(|(key, since)| key == card_key && since.elapsed() >= DELAY)
    })
}

/// Children for a card's positioned (relative) box, whose hover transition key is `card_key`: something that notes where the card is drawn
/// while it is under the pointer, and the panel once the pointer has rested there.
pub fn attach(card_key: &str, item: &MediaItem, info: Option<&HoverInfo>) -> Vec<AnyElement> {
    let Some(info) = info else {
        return Vec::new();
    };
    // The card's own hover look is the say on whether it is still under the pointer: GPUI drops
    // a hover without telling when the card stops being drawn (navigating away, scrolled out),
    // and the transitions forget it then too.
    let hovered = HOVERED.with_borrow(|h| h.as_ref().is_some_and(|(key, _)| key == card_key))
        && crate::ui::transitions::is_hover_animated(card_key) > 0.5;
    if !hovered {
        return Vec::new();
    }
    let key = card_key.to_string();
    let mut out = vec![
        canvas(
            move |bounds, _, _| BOUNDS.with_borrow_mut(|b| *b = Some((key.clone(), bounds))),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    ];
    if is_open(card_key) {
        // Noted by the frames drawn during the pause, so known by the time the panel opens.
        let bounds = BOUNDS.with_borrow(|b| {
            b.as_ref()
                .filter(|(key, _)| key == card_key)
                .map(|(_, bounds)| *bounds)
        });
        if let Some(bounds) = bounds {
            out.push(panel(item, info, bounds));
        }
    }
    out
}

fn panel(item: &MediaItem, info: &HoverInfo, card: Bounds<Pixels>) -> AnyElement {
    let s = |v: f32| (v * info.scale).round();
    let t = |v: f32| (v * info.text_scale).round();
    let w = s(PANEL_W);
    let gap = s(GAP);
    // Beside the card on the right, unless that runs off the window; level with its top, and
    // moved up or down as far as it takes to be all in the window.
    let card_right: f32 = card.right().into();
    let on_left = card_right + gap + w > info.vw - EDGE;

    let (heading, subheading) = match item.series_title.as_deref().filter(|s| !s.is_empty()) {
        Some(series) => {
            let ep = match (item.season_number, item.episode_number) {
                (Some(sn), Some(en)) => format!("S{sn}:E{en} · {}", item.title),
                _ => item.title.clone(),
            };
            (series.to_string(), Some(ep))
        }
        None => (item.title.clone(), None),
    };
    let mut meta: Vec<String> = Vec::new();
    if item.year > 0 {
        meta.push(item.year.to_string());
    }
    let runtime = theme::format_runtime_hm(item.duration_minutes);
    if !runtime.is_empty() {
        meta.push(runtime);
    }
    if let Some(r) = item.community_rating.filter(|r| *r > 0.0) {
        meta.push(format!("★ {r:.1}"));
    }
    if !item.resolution.trim().is_empty() {
        meta.push(item.resolution.clone());
    }
    let langs: Option<LanguageSummary> = languages::summarize(item, &info.subtitle_pref);
    let synopsis = truncate_text_at_word(item.overview.trim(), 340);

    let line = |label: &'static str, value: String| {
        div()
            .flex()
            .gap(px(s(6.)))
            .text_size(px(t(12.)))
            .line_height(px(t(17.)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(colors::text_subtle())
                    .child(label),
            )
            .child(div().min_w_0().text_color(colors::text_secondary()).child(value))
    };

    // Not occluding: in a window too narrow for either side the panel is pushed over its own
    // card, and taking the pointer from the card would close it, again and again.
    let body = div()
        .w(px(w))
        .p(px(s(14.)))
        .rounded(radii::control())
        // Solid: the cards it covers would show through the popover tint.
        .bg(gpui::Hsla { a: 1.0, ..colors::popover_bg() })
        .border_1()
        .border_color(colors::border_medium())
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(s(8.)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(s(2.)))
                .child(
                    div()
                        .text_size(px(t(15.)))
                        .line_height(px(t(20.)))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(heading),
                )
                .when_some(subheading, |d, sub| {
                    d.child(
                        div()
                            .text_size(px(t(12.5)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(colors::text_secondary())
                            .child(sub),
                    )
                })
                .when(!meta.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(t(11.5)))
                            .text_color(colors::text_muted())
                            .child(meta.join("  ·  ")),
                    )
                }),
        )
        .when_some(langs, |d, l| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(s(4.)))
                    .when_some(l.tag.as_ref(), |d, tag| {
                        d.child(
                            div().flex().child(
                                div()
                                    .px(px(s(8.)))
                                    .py(px(s(2.)))
                                    .rounded(radii::pill())
                                    .bg(colors::emerald_tint())
                                    .border_1()
                                    .border_color(colors::emerald_border())
                                    .text_size(px(t(11.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::emerald_light())
                                    .child(tag.label()),
                            ),
                        )
                    })
                    .when(!l.audio.is_empty(), |d| {
                        d.child(line(tr("Audio"), languages::name_list(&l.audio, 4)))
                    })
                    .when(!l.subtitles.is_empty(), |d| {
                        d.child(line(tr("Subtitles"), languages::name_list(&l.subtitles, 4)))
                    }),
            )
        })
        .when(!synopsis.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(t(12.5)))
                    .line_height(px(t(18.)))
                    .text_color(colors::text_secondary())
                    .child(synopsis),
            )
        });

    let (corner, at) = if on_left {
        (Corner::TopRight, point(card.left() - px(gap), card.top()))
    } else {
        (Corner::TopLeft, point(card.right() + px(gap), card.top()))
    };
    let placed = anchored()
        .anchor(corner)
        .position(at)
        .snap_to_window_with_margin(px(EDGE))
        .child(body);
    gpui::deferred(placed).with_priority(4).into_any_element()
}
