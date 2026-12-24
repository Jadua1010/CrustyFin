use gpui::{CursorStyle, Entity, IntoElement, SharedString, div, prelude::*, px};

use crate::backend::downloads::{DownloadStatus, format_bytes};
use crate::i18n::{tr, trf};
use crate::ui::{
    app_state::CrustyFinState,
    icons::{IconName, icon},
    theme::{DisplayMetrics, colors, radii},
};

pub fn render_downloads_page(
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    metrics: &DisplayMetrics,
) -> impl IntoElement {
    let downloads = state.downloads.clone();
    let auto_remove = state.auto_remove_downloads_when_watched;
    let setup_error = state.downloads_error.clone();

    div()
        .w_full()
        .px(px(metrics.page_pad_x))
        .pt(px(metrics.nav_height + metrics.s(16.0)))
        .pb(px(metrics.s(48.0)))
        .flex()
        .flex_col()
        .gap(px(metrics.s(18.0)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(metrics.s(10.0)))
                .child(icon(
                    IconName::CloudDownload,
                    metrics.s(23.0),
                    colors::text_primary(),
                ))
                .child(
                    div()
                        .text_size(px(metrics.t(24.0)))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(tr("Downloads")),
                ),
        )
        .child({
            let st = entity.clone();
            div()
                .id("downloads-auto-remove-setting")
                .cursor(CursorStyle::PointingHand)
                .p(px(metrics.s(14.0)))
                .rounded(radii::control())
                .bg(colors::ink_alpha(0.04))
                .border_1()
                .border_color(colors::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(metrics.s(12.0)))
                .on_click(move |_, _, cx| {
                    st.update(cx, |state, cx| {
                        state.set_auto_remove_downloads_when_watched(!auto_remove, cx);
                    });
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(metrics.s(3.0)))
                        .child(
                            div()
                                .text_size(px(metrics.t(13.0)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors::text_primary())
                                .child(tr("Remove downloads after watching")),
                        )
                        .child(
                            div()
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_muted())
                                .child(tr(
                                    "Automatically delete a completed download when you mark it as watched.",
                                )),
                        ),
                )
                .child(
                    div()
                        .px(px(metrics.s(10.0)))
                        .py(px(metrics.s(5.0)))
                        .rounded(radii::pill())
                        .bg(if auto_remove {
                            colors::emerald_tint()
                        } else {
                            colors::ink_alpha(0.08)
                        })
                        .border_1()
                        .border_color(if auto_remove {
                            colors::emerald_border()
                        } else {
                            colors::border_subtle()
                        })
                        .text_size(px(metrics.t(11.0)))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(if auto_remove {
                            colors::emerald_light()
                        } else {
                            colors::text_muted()
                        })
                        .child(tr(if auto_remove { "On" } else { "Off" })),
                )
        })
        .when_some(setup_error, |this, error| {
            this.child(
                div()
                    .p(px(metrics.s(12.0)))
                    .rounded(radii::control())
                    .bg(colors::rose_tint())
                    .text_color(colors::rose())
                    .text_size(px(metrics.t(12.0)))
                    .child(trf(
                        "Encrypted downloads are unavailable: {}",
                        &[&error],
                    )),
            )
        })
        .when(downloads.is_empty(), |this| {
            this.child(
                div()
                    .w_full()
                    .py(px(metrics.s(48.0)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(metrics.s(9.0)))
                    .text_color(colors::text_muted())
                    .child(icon(
                        IconName::CloudDownload,
                        metrics.s(32.0),
                        colors::text_muted(),
                    ))
                    .child(
                        div()
                            .text_size(px(metrics.t(14.0)))
                            .child(tr("No downloads yet")),
                    )
                    .child(
                        div()
                            .text_size(px(metrics.t(12.0)))
                            .child(tr("Download a movie or an episode to see its progress here.")),
                    ),
            )
        })
        .children(downloads.into_iter().map(|download| {
            let title = download.display_title();
            let status = download.status;
            let percent = download.progress_pct();
            let size = match download.total_bytes {
                Some(total) => format!(
                    "{} / {}",
                    format_bytes(download.downloaded_bytes),
                    format_bytes(total)
                ),
                None => format_bytes(download.downloaded_bytes),
            };
            let error = download.error.clone();
            let filled_segments = percent.unwrap_or(0) as usize / 5;
            let action: gpui::AnyElement = match status {
                DownloadStatus::Queued
                | DownloadStatus::Downloading
                | DownloadStatus::Encrypting
                | DownloadStatus::CancelRequested => {
                    let st = entity.clone();
                    let id = download.id.clone();
                    div()
                        .id(SharedString::from(format!("download-cancel-{}", download.id)))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(metrics.s(11.0)))
                        .py(px(metrics.s(6.0)))
                        .rounded(radii::pill())
                        .bg(colors::ink_alpha(0.08))
                        .border_1()
                        .border_color(colors::border_subtle())
                        .text_size(px(metrics.t(11.0)))
                        .text_color(colors::text_primary())
                        .child(tr("Cancel"))
                        .on_click(move |_, _, cx| {
                            st.update(cx, |state, cx| state.cancel_download(&id, cx));
                        })
                        .into_any_element()
                }
                DownloadStatus::Complete => {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(6.0)))
                        .child({
                            let st = entity.clone();
                            let id = download.id.clone();
                            div()
                                .id(SharedString::from(format!("download-play-{}", download.id)))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(metrics.s(11.0)))
                                .py(px(metrics.s(6.0)))
                                .rounded(radii::pill())
                                .bg(colors::accent_tint())
                                .border_1()
                                .border_color(colors::accent())
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_primary())
                                .child(tr("Play"))
                                .on_click(move |_, _, cx| {
                                    st.update(cx, |state, cx| state.play_download(&id, cx));
                                })
                        })
                        .child({
                            let st = entity.clone();
                            let id = download.id.clone();
                            div()
                                .id(SharedString::from(format!("download-remove-{}", download.id)))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(metrics.s(11.0)))
                                .py(px(metrics.s(6.0)))
                                .rounded(radii::pill())
                                .bg(colors::ink_alpha(0.08))
                                .border_1()
                                .border_color(colors::border_subtle())
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_primary())
                                .child(tr("Remove"))
                                .on_click(move |_, _, cx| {
                                    st.update(cx, |state, cx| state.remove_download(&id, cx));
                                })
                        })
                        .into_any_element()
                }
                DownloadStatus::Failed | DownloadStatus::Cancelled => {
                    let retry_state = entity.clone();
                    let retry_id = download.id.clone();
                    let remove_state = entity.clone();
                    let remove_id = download.id.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(metrics.s(6.0)))
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "download-retry-{}",
                                    download.id
                                )))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(metrics.s(11.0)))
                                .py(px(metrics.s(6.0)))
                                .rounded(radii::pill())
                                .bg(colors::ink_alpha(0.08))
                                .border_1()
                                .border_color(colors::border_subtle())
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_primary())
                                .child(tr("Retry"))
                                .on_click(move |_, _, cx| {
                                    retry_state.update(cx, |state, cx| {
                                        state.retry_download(&retry_id, cx)
                                    });
                                }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "download-remove-{}",
                                    download.id
                                )))
                                .cursor(CursorStyle::PointingHand)
                                .px(px(metrics.s(11.0)))
                                .py(px(metrics.s(6.0)))
                                .rounded(radii::pill())
                                .bg(colors::ink_alpha(0.08))
                                .border_1()
                                .border_color(colors::border_subtle())
                                .text_size(px(metrics.t(11.0)))
                                .text_color(colors::text_primary())
                                .child(tr("Remove"))
                                .on_click(move |_, _, cx| {
                                    remove_state.update(cx, |state, cx| {
                                        state.remove_download(&remove_id, cx)
                                    });
                                }),
                        )
                        .into_any_element()
                }
            };

            div()
                .w_full()
                .p(px(metrics.s(14.0)))
                .rounded(radii::control())
                .bg(colors::ink_alpha(0.035))
                .border_1()
                .border_color(colors::border_subtle())
                .flex()
                .flex_col()
                .gap(px(metrics.s(9.0)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(metrics.s(14.0)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(metrics.s(4.0)))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(metrics.t(13.0)))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors::text_primary())
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(metrics.s(8.0)))
                                        .text_size(px(metrics.t(11.0)))
                                        .text_color(colors::text_muted())
                                        .child(tr(status.label()))
                                        .child("·")
                                        .child(size)
                                        .when_some(percent, |row, pct| {
                                            row.child("·").child(format!("{pct}%"))
                                        }),
                                ),
                        )
                        .child(action),
                )
                .when(status.is_active() || status == DownloadStatus::Complete, |row| {
                    row.child(
                        div()
                            .h(px(metrics.s(4.0)))
                            .w_full()
                            .rounded(radii::pill())
                            .bg(colors::ink_alpha(0.08))
                    .flex()
                    .gap(px(1.0))
                    .children((0..20).map(|segment| {
                        div()
                            .flex_1()
                            .h_full()
                            .rounded(radii::pill())
                            .bg(if segment < filled_segments {
                                if status == DownloadStatus::Complete {
                                    colors::emerald_light()
                                } else {
                                    colors::accent()
                                }
                            } else {
                                colors::ink_alpha(0.08)
                            })
                    })),
                    )
                })
                .when_some(error, |row, error| {
                    row.child(
                        div()
                            .text_size(px(metrics.t(11.0)))
                            .text_color(colors::rose())
                            .child(error),
                    )
                })
        }))
}
