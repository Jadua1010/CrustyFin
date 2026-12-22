use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Hsla, IntoElement, Pixels, SharedString, div,
    linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::app_logo;
use crate::ui::theme::{DisplayMetrics, colors, radii};

fn shimmer_block(
    id: SharedString,
    w: Pixels,
    h: Pixels,
    radius: Pixels,
    base: Hsla,
    duration_ms: u64,
) -> AnyElement {
    div()
        .w(w)
        .h(h)
        .flex_shrink_0()
        .rounded(radius)
        .bg(base)
        .border_1()
        .border_color(colors::border_faint())
        .with_animation(
            id,
            Animation::new(Duration::from_millis(duration_ms))
                .repeat()
                .with_easing(gpui::pulsating_between(0.42, 0.96)),
            |el, delta| el.opacity(delta),
        )
        .into_any_element()
}

fn shimmer_flex_box(
    id: SharedString,
    h: Pixels,
    radius: Pixels,
    base: Hsla,
    duration_ms: u64,
) -> impl IntoElement {
    div()
        .w_full()
        .h(h)
        .rounded(radius)
        .bg(base)
        .border_1()
        .border_color(colors::border_faint())
        .with_animation(
            id,
            Animation::new(Duration::from_millis(duration_ms))
                .repeat()
                .with_easing(gpui::pulsating_between(0.40, 0.94)),
            |el, delta| el.opacity(delta),
        )
}

/// Compact frosted pill with a smoothly breathing indicator dot + status copy.
pub fn status_loading_pill(id: &str, label: String, s: f32) -> impl IntoElement {
    div()
        .h(px(30.0 * s))
        .px(px(13.0 * s))
        .rounded(radii::pill())
        .bg(colors::nav_pill_bg())
        .border_1()
        .border_color(colors::border_subtle())
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .child(
            div()
                .size(px(8.0 * s))
                .rounded(radii::pill())
                .bg(colors::text_secondary())
                .with_animation(
                    SharedString::from(format!("{}-dot", id)),
                    Animation::new(Duration::from_millis(1100))
                        .repeat()
                        .with_easing(gpui::pulsating_between(0.35, 1.0)),
                    |el, delta| el.opacity(delta),
                ),
        )
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(12.0 * s)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors::text_secondary())
                .child(label),
        )
}

/// Atmospheric Hero Banner skeleton used both on initial Home load and when Spotlight is syncing.
pub fn render_hero_loading_skeleton(
    _state: &CrustyFinState,
    metrics: &DisplayMetrics,
    hero_h: f32,
) -> AnyElement {
    let s = metrics.scale;
    let pad_x = metrics.page_pad_x;

    div()
        .relative()
        .w_full()
        .h(px(hero_h))
        .flex_shrink_0()
        .overflow_hidden()
        // Subtle dark theater ambient gradient fading seamlessly into canvas
        .child(div().absolute().inset_0().bg(linear_gradient(
            135.0,
            linear_color_stop(colors::surface(), 0.0),
            linear_color_stop(colors::canvas(), 0.78),
        )))
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(hero_h * 0.45))
                .bg(linear_gradient(
                    0.0,
                    linear_color_stop(colors::canvas(), 0.08),
                    linear_color_stop(colors::canvas_alpha(0.0), 1.0),
                )),
        )
        // Bottom-left hero metadata + actions skeleton aligned with real Hero Spotlight
        .child(
            div()
                .size_full()
                .px(px(pad_x))
                .pb(px(34.0 * s))
                .flex()
                .flex_col()
                .justify_end()
                .gap(px(14.0 * s))
                // Eyebrow bar
                .child(shimmer_block(
                    "hero-sk-eyebrow".into(),
                    px(118.0 * s),
                    px(11.0 * s),
                    radii::pill(),
                    colors::ink_alpha(0.095),
                    1450,
                ))
                // Cinematic title silhouette
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0 * s))
                        .child(shimmer_block(
                            "hero-sk-title1".into(),
                            px(340.0 * s),
                            px(44.0 * s),
                            px(12.0 * s),
                            colors::ink_alpha(0.11),
                            1550,
                        ))
                        .child(shimmer_block(
                            "hero-sk-title2".into(),
                            px(210.0 * s),
                            px(22.0 * s),
                            px(8.0 * s),
                            colors::ink_alpha(0.08),
                            1650,
                        )),
                )
                // Metadata pill chips
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0 * s))
                        .child(shimmer_block(
                            "hero-sk-m1".into(),
                            px(52.0 * s),
                            px(22.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.08),
                            1500,
                        ))
                        .child(shimmer_block(
                            "hero-sk-m2".into(),
                            px(70.0 * s),
                            px(22.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.07),
                            1620,
                        ))
                        .child(shimmer_block(
                            "hero-sk-m3".into(),
                            px(58.0 * s),
                            px(22.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.07),
                            1740,
                        )),
                )
                // Overview lines
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.0 * s))
                        .child(shimmer_block(
                            "hero-sk-ov1".into(),
                            px(420.0 * s),
                            px(11.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.07),
                            1600,
                        ))
                        .child(shimmer_block(
                            "hero-sk-ov2".into(),
                            px(300.0 * s),
                            px(11.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.06),
                            1720,
                        )),
                )
                // Primary buttons + right-aligned carousel dots
                .child(
                    div()
                        .pt(px(6.0 * s))
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0 * s))
                                .child(shimmer_block(
                                    "hero-sk-play".into(),
                                    px(116.0 * s),
                                    px(42.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.16),
                                    1480,
                                ))
                                .child(shimmer_block(
                                    "hero-sk-c1".into(),
                                    px(42.0 * s),
                                    px(42.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.08),
                                    1580,
                                ))
                                .child(shimmer_block(
                                    "hero-sk-c2".into(),
                                    px(42.0 * s),
                                    px(42.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.08),
                                    1680,
                                ))
                                .child(shimmer_block(
                                    "hero-sk-det".into(),
                                    px(96.0 * s),
                                    px(42.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.08),
                                    1760,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0 * s))
                                .child(shimmer_block(
                                    "hero-sk-d0".into(),
                                    px(24.0 * s),
                                    px(7.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.19),
                                    1500,
                                ))
                                .child(shimmer_block(
                                    "hero-sk-d1".into(),
                                    px(7.0 * s),
                                    px(7.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.095),
                                    1600,
                                ))
                                .child(shimmer_block(
                                    "hero-sk-d2".into(),
                                    px(7.0 * s),
                                    px(7.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.095),
                                    1700,
                                ))
                                .child(shimmer_block(
                                    "hero-sk-d3".into(),
                                    px(7.0 * s),
                                    px(7.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.095),
                                    1800,
                                )),
                        ),
                ),
        )
        .into_any_element()
}

/// Full-page cinematic Home loading screen (Hero skeleton + Continue Watching + Poster shelf skeletons).
pub fn render_home_loading_screen(state: &CrustyFinState, metrics: &DisplayMetrics) -> AnyElement {
    let s = metrics.scale;
    let pad_x = metrics.page_pad_x;
    let hero_h = (metrics.hero_height - metrics.s(28.0)).max(metrics.s(290.0));
    let gap = metrics.s(18.0);
    let arrow_sz = metrics.s(30.0);

    div()
        .w_full()
        .pb(px(metrics.s(56.0)))
        .flex()
        .flex_col()
        .gap(px(metrics.s(24.0)))
        .when(state.is_initializing, |screen| {
            screen.child(
                div()
                    .w_full()
                    .h(px(metrics.s(88.0)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        app_logo(metrics.s(56.0)).with_animation(
                            "startup-logo-pulse",
                            Animation::new(Duration::from_millis(1200))
                                .repeat()
                                .with_easing(gpui::pulsating_between(0.68, 1.0)),
                            |logo, delta| logo.opacity(delta),
                        ),
                    ),
            )
        })
        .child(render_hero_loading_skeleton(state, metrics, hero_h))
        // Continue Watching (16:9) Shelf Skeleton
        .child(
            div()
                .w_full()
                .px(px(pad_x))
                .flex()
                .flex_col()
                .gap(px(12.0 * s))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(shimmer_block(
                            "cw-sk-title".into(),
                            px(185.0 * s),
                            px(20.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.095),
                            1500,
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0 * s))
                                .child(shimmer_block(
                                    "cw-sk-p".into(),
                                    px(arrow_sz),
                                    px(arrow_sz),
                                    radii::pill(),
                                    colors::ink_alpha(0.07),
                                    1500,
                                ))
                                .child(shimmer_block(
                                    "cw-sk-n".into(),
                                    px(arrow_sz),
                                    px(arrow_sz),
                                    radii::pill(),
                                    colors::ink_alpha(0.07),
                                    1600,
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .gap(px(gap))
                        .children((0..5usize).map(|idx| {
                            let dur = 1420 + (idx as u64) * 110;
                            div()
                                .w(px(metrics.cw_card_w))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap(px(9.0 * s))
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(metrics.cw_card_h))
                                        .rounded(radii::media_card())
                                        .bg(colors::surface())
                                        .border_1()
                                        .border_color(colors::border_faint())
                                        .p(px(12.0 * s))
                                        .flex()
                                        .flex_col()
                                        .justify_end()
                                        .child(shimmer_block(
                                            SharedString::from(format!("cw-sk-bar-{}", idx)),
                                            px(metrics.cw_card_w * 0.62),
                                            px(4.0 * s),
                                            radii::pill(),
                                            colors::ink_alpha(0.125),
                                            dur,
                                        ))
                                        .with_animation(
                                            SharedString::from(format!("cw-sk-card-{}", idx)),
                                            Animation::new(Duration::from_millis(dur))
                                                .repeat()
                                                .with_easing(gpui::pulsating_between(0.40, 0.94)),
                                            |el, delta| el.opacity(delta),
                                        ),
                                )
                                .child(shimmer_block(
                                    SharedString::from(format!("cw-sk-t1-{}", idx)),
                                    px(metrics.cw_card_w * 0.66),
                                    px(12.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.085),
                                    dur + 60,
                                ))
                                .child(shimmer_block(
                                    SharedString::from(format!("cw-sk-t2-{}", idx)),
                                    px(metrics.cw_card_w * 0.42),
                                    px(10.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.06),
                                    dur + 120,
                                ))
                        })),
                ),
        )
        // Recently Added (2:3 Poster) Shelf Skeleton
        .child(
            div()
                .w_full()
                .px(px(pad_x))
                .flex()
                .flex_col()
                .gap(px(12.0 * s))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(shimmer_block(
                            "rec-sk-title".into(),
                            px(210.0 * s),
                            px(20.0 * s),
                            radii::pill(),
                            colors::ink_alpha(0.095),
                            1550,
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0 * s))
                                .child(shimmer_block(
                                    "rec-sk-p".into(),
                                    px(arrow_sz),
                                    px(arrow_sz),
                                    radii::pill(),
                                    colors::ink_alpha(0.07),
                                    1550,
                                ))
                                .child(shimmer_block(
                                    "rec-sk-n".into(),
                                    px(arrow_sz),
                                    px(arrow_sz),
                                    radii::pill(),
                                    colors::ink_alpha(0.07),
                                    1650,
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .gap(px(gap))
                        .children((0..7usize).map(|idx| {
                            let dur = 1480 + (idx as u64) * 95;
                            div()
                                .w(px(metrics.rec_card_w))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap(px(9.0 * s))
                                .child(shimmer_block(
                                    SharedString::from(format!("rec-sk-card-{}", idx)),
                                    px(metrics.rec_card_w),
                                    px(metrics.rec_card_h),
                                    radii::media_card(),
                                    colors::surface(),
                                    dur,
                                ))
                                .child(shimmer_block(
                                    SharedString::from(format!("rec-sk-t1-{}", idx)),
                                    px(metrics.rec_card_w * 0.72),
                                    px(12.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.08),
                                    dur + 60,
                                ))
                                .child(shimmer_block(
                                    SharedString::from(format!("rec-sk-t2-{}", idx)),
                                    px(metrics.rec_card_w * 0.45),
                                    px(10.0 * s),
                                    radii::pill(),
                                    colors::ink_alpha(0.055),
                                    dur + 120,
                                ))
                        })),
                ),
        )
        .into_any_element()
}

/// Responsive 2:3 poster grid skeleton for Movies / Shows / Music / Playlists while syncing.
pub fn render_poster_grid_skeleton(
    id_prefix: &'static str,
    metrics: &DisplayMetrics,
    rows: usize,
) -> AnyElement {
    let s = metrics.scale;
    let cols = metrics.poster_cols.max(2);
    let cols_usize = cols as usize;
    let count = cols_usize * rows.max(1);

    div()
        .w_full()
        .grid()
        .grid_cols(cols)
        .gap(px(18.0 * s))
        .children((0..count).map(|idx| {
            let dur = 1400 + ((idx % cols_usize) as u64) * 110 + ((idx / cols_usize) as u64) * 90;
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(9.0 * s))
                .child(shimmer_flex_box(
                    SharedString::from(format!("{}-card-{}", id_prefix, idx)),
                    px(metrics.poster_card_h),
                    radii::media_card(),
                    colors::surface(),
                    dur,
                ))
                .child(shimmer_flex_box(
                    SharedString::from(format!("{}-t1-{}", id_prefix, idx)),
                    px(12.0 * s),
                    radii::pill(),
                    colors::ink_alpha(0.08),
                    dur + 70,
                ))
        }))
        .into_any_element()
}

/// Responsive 16:9 widescreen grid skeleton for Details Episodes and YouTube grids while loading.
pub fn render_wide_grid_skeleton(
    id_prefix: &'static str,
    metrics: &DisplayMetrics,
    rows: usize,
) -> AnyElement {
    let s = metrics.scale;
    let cols = metrics.wide_cols.max(2);
    let cols_usize = cols as usize;
    let count = cols_usize * rows.max(1);

    div()
        .w_full()
        .grid()
        .grid_cols(cols)
        .gap(px(16.0 * s))
        .children((0..count).map(|idx| {
            let dur = 1380 + ((idx % cols_usize) as u64) * 120 + ((idx / cols_usize) as u64) * 90;
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(9.0 * s))
                .child(shimmer_flex_box(
                    SharedString::from(format!("{}-card-{}", id_prefix, idx)),
                    px(metrics.wide_card_h.round()),
                    radii::media_card(),
                    colors::pill_surface(),
                    dur,
                ))
                .child(shimmer_flex_box(
                    SharedString::from(format!("{}-t1-{}", id_prefix, idx)),
                    px(12.0 * s),
                    radii::pill(),
                    colors::ink_alpha(0.08),
                    dur + 60,
                ))
                .child(shimmer_block(
                    SharedString::from(format!("{}-t2-{}", id_prefix, idx)),
                    px(140.0 * s),
                    px(10.0 * s),
                    radii::pill(),
                    colors::ink_alpha(0.055),
                    dur + 120,
                ))
        }))
        .into_any_element()
}
