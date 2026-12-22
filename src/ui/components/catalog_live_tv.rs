use gpui::{
    CursorStyle, Entity, IntoElement, ObjectFit, SharedString, SharedUri, div, img, prelude::*, px,
};

use crate::i18n::{tr, trf};
use crate::backend::models::LiveTvChannel;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon, spinner};
use crate::ui::theme::{
    self, DisplayMetrics, colors, hover_glow, hover_pill_layer, lerp_f32, lerp_hsla, radii,
    with_alpha,
};
use crate::ui::transitions;
use crate::ui::widgets::ellipsis_text::ellipsis;

/// The Live TV library: every channel with what it is showing now. A click tunes it.
pub fn render_live_tv_catalog(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let title = state.active_view_title(tr("Live TV"));
    let channels = &state.live_tv_channels;
    let loading = state.live_tv_loading && channels.is_empty();
    let now = chrono::Utc::now();
    let ui_scale = metrics.scale;
    let card_h = (metrics.wide_card_h * 0.72).round();

    let header = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(metrics.section_title_px + metrics.s(8.0)))
                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                .text_color(colors::text_primary())
                .child(title),
        )
        .when(!channels.is_empty(), |d| {
            d.child(
                div()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(radii::pill())
                    .bg(colors::pill_surface())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .text_size(px(crate::ui::theme::ft(11.)))
                    .text_color(colors::text_muted())
                    .child(trf("{} channels", &[&channels.len()])),
            )
        });

    let body = if loading {
        notice(IconName::Loader2, tr("Loading channels…"), None).into_any_element()
    } else if let Some(err) = state.live_tv_error.as_ref().filter(|_| channels.is_empty()) {
        let st = entity.clone();
        notice(IconName::AlertCircle, tr("Couldn't load Live TV"), Some(err.clone()))
            .child(retry_button(move |cx| st.update(cx, |s, cx| s.load_live_tv(cx))))
            .into_any_element()
    } else if channels.is_empty() {
        notice(
            IconName::Radio,
            tr("No channels"),
            Some(tr("Set up a tuner and a guide under Dashboard → Live TV on your server, then refresh.").into()),
        )
        .into_any_element()
    } else {
        div()
            .grid()
            .grid_cols(metrics.wide_cols)
            .gap(px(16.))
            .children(channels.iter().map(|ch| {
                let tuning = state.live_tv_tuning.as_deref() == Some(ch.ui_key().as_str());
                channel_card(ch, card_h, ui_scale, now, tuning, entity.clone())
            }))
            .into_any_element()
    };

    div()
        .w_full()
        .pt(px(metrics.nav_height + 16.0))
        .pb(px(48.))
        .px(px(metrics.page_pad_x))
        .flex()
        .flex_col()
        .gap(px(22.))
        .child(header)
        .child(body)
}

fn channel_card(
    ch: &LiveTvChannel,
    card_h: f32,
    ui_scale: f32,
    now: chrono::DateTime<chrono::Utc>,
    tuning: bool,
    entity: Entity<CrustyFinState>,
) -> impl IntoElement {
    let key = format!("live-ch-{}", ch.ui_key());
    let hover_key = key.clone();
    let t = transitions::is_hover_animated(&key);
    let grow = lerp_f32(0.0, 3.5 * ui_scale, t);
    let channel = ch.clone();
    let name = ch.name.clone();
    let program = ch.program.clone();
    let progress = program.as_ref().and_then(|p| p.progress_at(now));

    let logo = match ch.logo_url.clone() {
        Some(url) => {
            let fallback_name = name.clone();
            img(SharedUri::from(url))
                .id(SharedString::from(format!("live-logo-{}", ch.ui_key())))
                .max_w(px(card_h * 1.25))
                .max_h(px(card_h * 0.5))
                .object_fit(ObjectFit::Contain)
                .with_fallback(move || channel_name_art(fallback_name.clone()).into_any_element())
                .into_any_element()
        }
        None => channel_name_art(name.clone()).into_any_element(),
    };

    div()
        .id(SharedString::from(format!("live-wrap-{}", ch.ui_key())))
        .flex()
        .flex_col()
        .gap(px(10. * ui_scale))
        .child(
            div().relative().w_full().h(px(card_h)).child(
                div()
                    .id(SharedString::from(key))
                    .absolute()
                    .top(px(-grow))
                    .bottom(px(-grow))
                    .left(px(-grow))
                    .right(px(-grow))
                    .cursor(CursorStyle::PointingHand)
                    .rounded(radii::media_card())
                    .bg(colors::card_placeholder())
                    .border_1()
                    .border_color(lerp_hsla(colors::border_faint(), colors::accent(), t))
                    .shadow(hover_glow(colors::hover_glow(), t, 0.34))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_hover(move |h, window, cx| {
                        transitions::set_target(
                            &hover_key,
                            if *h { 1.0 } else { 0.0 },
                            175,
                            window,
                            cx,
                        );
                    })
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |s, cx| s.play_live_channel(channel.clone(), cx));
                    })
                    .child(logo)
                    .when_some(ch.number.clone(), |d, num| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(10.))
                                .left(px(10.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(radii::pill())
                                .bg(colors::cream_badge())
                                .font_family(theme::FONT_MONO)
                                .text_size(px(crate::ui::theme::ft(10.)))
                                .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                .text_color(colors::white())
                                .child(num)
                                .child(div().size(px(6.)).rounded(radii::pill()).bg(gpui::rgb(0xEF4444)))
                                .child(tr("LIVE")),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px(10.))
                            .right(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(7.))
                            .py(px(3.))
                            .rounded(radii::pill())
                            .bg(gpui::rgba(0x000000A0))
                            .text_size(px(crate::ui::theme::ft(10.)))
                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                            .text_color(colors::white())
                            .child(
                                div()
                                    .size(px(6.))
                                    .rounded(radii::pill())
                                    .bg(gpui::rgb(0xEF4444)),
                            )
                            .child("LIVE"),
                    )
                    .when_some(progress, |d, frac| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(3.))
                                .bg(with_alpha(colors::white(), 0.12))
                                .child(div().h_full().w(gpui::relative(frac)).bg(colors::accent())),
                        )
                    })
                    .child(
                        // Play circle on hover, or a tuning note while the server opens it.
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(tuning, |d| {
                                d.bg(gpui::rgba(0x000000A8))
                                    .gap(px(8.))
                                    .text_size(px(crate::ui::theme::ft(13.)))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(colors::white())
                                    .child(spinner(
                                        SharedString::from(format!("live-tune-{}", ch.ui_key())),
                                        14.,
                                        colors::white(),
                                    ))
                                    .child("Tuning…")
                            })
                            .when(!tuning, |d| {
                                d.opacity(t * 0.96).child(
                                    div()
                                        .relative()
                                        .size(px(42. * ui_scale))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(hover_pill_layer(
                                            t,
                                            lerp_f32(0.0, 3.0 * ui_scale, t),
                                            radii::pill(),
                                            colors::white(),
                                            colors::white(),
                                            colors::white(),
                                            1.1,
                                        ))
                                        .child(tr("Tuning…"))
                                })
                                .when(!tuning, |d| {
                                    d.opacity(t * 0.96).child(
                                        div()
                                            .relative()
                                            .size(px(42. * ui_scale))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(hover_pill_layer(
                                                t,
                                                lerp_f32(0.0, 3.0 * ui_scale, t),
                                                radii::pill(),
                                                colors::white(),
                                                colors::white(),
                                                colors::white(),
                                                1.1,
                                            ))
                                            .child(icon(IconName::PlayFilled, 16. * ui_scale, colors::black())),
                                    )
                                }),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(2.))
                .child(
                    div()
                        .text_size(px(crate::ui::theme::ft(14. * ui_scale)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors::text_primary())
                        .truncate()
                        .child(ellipsis(
                            program
                                .as_ref()
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| name.clone()),
                        )),
                )
                .child(
                    div()
                        .text_size(px(crate::ui::theme::ft(12. * ui_scale)))
                        .text_color(colors::text_muted())
                        .truncate()
                        .child(ellipsis(match &program {
                            Some(p) => [
                                Some(name.clone()),
                                p.episode_title.clone(),
                                p.time_range_label(),
                            ]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                            .join(" · "),
                            None => tr("No guide information").to_string(),
                        })),
                ),
        )
}

/// Stands in for a channel without a logo (or whose logo didn't load).
fn channel_name_art(name: String) -> impl IntoElement {
    div()
        .px(px(16.))
        .text_size(px(crate::ui::theme::ft(20.)))
        .font_weight(gpui::FontWeight::EXTRA_BOLD)
        .text_color(colors::text_secondary())
        .child(name)
}

fn notice(ic: IconName, title: &str, detail: Option<String>) -> gpui::Div {
    div()
        .w_full()
        .py(px(64.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .child(if matches!(ic, IconName::Loader2) {
            spinner("live-notice-spinner", 28., colors::text_muted()).into_any_element()
        } else {
            icon(ic, 28., colors::text_muted()).into_any_element()
        })
        .child(
            div()
                .text_size(px(crate::ui::theme::ft(16.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_primary())
                .child(title.to_string()),
        )
        .when_some(detail, |d, text| {
            d.child(
                div()
                    .max_w(px(460.))
                    .text_center()
                    .text_size(px(crate::ui::theme::ft(13.)))
                    .text_color(colors::text_muted())
                    .child(text),
            )
        })
}

fn retry_button(on_click: impl Fn(&mut gpui::App) + 'static) -> impl IntoElement {
    let t = transitions::is_hover_animated("live-retry");
    div()
        .id("live-retry")
        .mt(px(6.))
        .px(px(16.))
        .py(px(7.))
        .rounded(radii::pill())
        .cursor(CursorStyle::PointingHand)
        .border_1()
        .border_color(lerp_hsla(colors::border_medium(), colors::accent(), t))
        .text_size(px(crate::ui::theme::ft(13.)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(colors::text_primary())
        .on_hover(|h, window, cx| {
            transitions::set_target("live-retry", if *h { 1.0 } else { 0.0 }, 150, window, cx);
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(tr("Try again"))
}
