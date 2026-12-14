use gpui::{AnimationExt, ClipboardItem, Context, CursorStyle, Entity, IntoElement, Window, div, prelude::*, px};
use crate::ui::widgets::ellipsis_text::ellipsis;

use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{self, colors, format_bytes, format_kbps, radii};

pub struct MediaInfoModal {
    app_state: Entity<CrustyFinState>,
    item_id: String,
    details: Option<MediaItem>,
    loading: bool,
    error_msg: Option<String>,
}

impl MediaInfoModal {
    pub fn new(app_state: Entity<CrustyFinState>, item_id: String, cx: &mut Context<Self>) -> Self {
        let preloaded = {
            let st = app_state.read(cx);
            st.selected_media_for_details
                .as_ref()
                .filter(|m| m.id == item_id && m.media_sources.is_some())
                .cloned()
        };

        let mut this = Self {
            app_state,
            item_id: item_id.clone(),
            details: preloaded.clone(),
            loading: preloaded.is_none(),
            error_msg: None,
        };

        if preloaded.is_none() {
            this.fetch_details(cx);
        }
        this
    }

    fn fetch_details(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.app_state.read(cx).active_session.clone() else {
            self.loading = false;
            return;
        };
        let jf = self.app_state.read(cx).jellyfin.clone();
        let iid = self.item_id.clone();

        cx.spawn(async move |this, cx| {
            let res = crate::tokio_rt::run_tokio(async move {
                jf.fetch_typed_item_details(&sess.server_url, &sess.user_id, &iid, &sess.token)
                    .await
            })
            .await;

            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match res {
                    Ok(m) => {
                        this.details = Some(m);
                        this.error_msg = None;
                    }
                    Err(e) => {
                        this.error_msg = Some(format!("Failed loading media info: {}", crate::backend::jellyfin::user_facing_error(&e)));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for MediaInfoModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("mi-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(colors::overlay_backdrop())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.app_state.update(cx, |s, cx| {
                    s.active_modal = None;
                    cx.notify();
                });
            }))
            .child(
                div()
                    .id("mi-panel")
                    .w(px(768.))
                    .max_w_full()
                    .max_h(px(760.))
                    .max_h_full()
                    .rounded(radii::modal())
                    .bg(colors::modal_media_info())
                    .border_1()
                    .border_color(colors::border_subtle())
                    .shadow_2xl()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(24.))
                            .py(px(18.))
                            .border_b_1()
                            .border_color(colors::border_faint())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(div().flex_shrink_0().child(icon(IconName::Info, 17., colors::blue_light())))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_size(px(crate::ui::theme::ft(16.)))
                                            .font_weight(gpui::FontWeight::BLACK)
                                            .text_color(colors::text_primary())
                                            .child(
                                                ellipsis(self.details
                                                    .as_ref()
                                                    .map(|d| format!("Media Info — {}", d.title))
                                                    .unwrap_or_else(|| "Media Info".into())),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("mi-close")
                                    .flex_shrink_0()
                                    .cursor(CursorStyle::PointingHand)
                                    .size(px(32.))
                                    .rounded(radii::pill())
                                    .bg(colors::pill_surface())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.app_state.update(cx, |s, cx| {
                                            s.active_modal = None;
                                            cx.notify();
                                        });
                                    }))
                                    .child(icon(IconName::X, 15., colors::text_secondary())),
                            ),
                    )
                    .child(
                        div()
                            .id("mi-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .p(px(24.))
                            .map(|body| {
                                if self.loading {
                                    return body.child(
                                        div()
                                            .py(px(64.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(8.))
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .text_color(colors::text_muted())
                                            .child(icon(IconName::Loader2, 16., colors::blue_light()))
                                            .child("Reading media containers & streams..."),
                                    );
                                }
                                let Some(item) = self.details.as_ref() else {
                                    return body.child(
                                        div()
                                            .py(px(48.))
                                            .text_center()
                                            .text_size(px(crate::ui::theme::ft(13.)))
                                            .text_color(if self.error_msg.is_some() {
                                                colors::red_light()
                                            } else {
                                                colors::text_muted()
                                            })
                                            .child(
                                                self.error_msg
                                                    .clone()
                                                    .unwrap_or_else(|| "No stream telemetry available.".into()),
                                            ),
                                    );
                                };

                                let selected_src_id = self
                                    .app_state
                                    .read(cx)
                                    .selected_media_source_id
                                    .clone();
                                let src = item.media_sources.as_ref().and_then(|v| {
                                    selected_src_id
                                        .as_deref()
                                        .and_then(|sid| v.iter().find(|s| s.id == sid))
                                        .or_else(|| v.first())
                                });
                                let streams = src
                                    .map(|s| s.media_streams.as_slice())
                                    .or(item.media_streams.as_deref())
                                    .unwrap_or(&[]);
                                let videos: Vec<_> = streams
                                    .iter()
                                    .filter(|t| t.stream_type.eq_ignore_ascii_case("Video"))
                                    .collect();
                                let audios: Vec<_> = streams
                                    .iter()
                                    .filter(|t| t.stream_type.eq_ignore_ascii_case("Audio"))
                                    .collect();
                                let subs: Vec<_> = streams
                                    .iter()
                                    .filter(|t| t.stream_type.eq_ignore_ascii_case("Subtitle"))
                                    .collect();

                                let real_path = src.and_then(|s| s.path.clone()).filter(|p| !p.trim().is_empty());
                                let path_str = real_path
                                    .clone()
                                    .unwrap_or_else(|| "Remote Stream (server path unavailable)".into());
                                let path_copy = real_path;

                                body.flex()
                                    .flex_col()
                                    .gap(px(20.))
                                    // File Specifications
                                    .child(
                                        div()
                                            .p(px(16.))
                                            .rounded(radii::control())
                                            .bg(colors::modal_wizard())
                                            .border_1()
                                            .border_color(colors::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .text_size(px(crate::ui::theme::ft(12.)))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(colors::text_muted())
                                                    .child("FILE SPECIFICATIONS"),
                                            )
                                            .child(
                                                div()
                                                    .grid()
                                                    .grid_cols(3)
                                                    .gap(px(12.))
                                                    .child(mi_cell(
                                                        "CONTAINER",
                                                        src.and_then(|s| s.container.as_deref())
                                                            .unwrap_or("—")
                                                            .to_uppercase(),
                                                    ))
                                                    .child(mi_cell(
                                                        "FILE SIZE",
                                                        format_bytes(src.and_then(|s| s.size)),
                                                    ))
                                                    .child(mi_cell(
                                                        "OVERALL BITRATE",
                                                        format_kbps(src.and_then(|s| s.bitrate)),
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .px(px(12.))
                                                    .py(px(8.))
                                                    .rounded(px(8.))
                                                    .bg(colors::canvas())
                                                    .border_1()
                                                    .border_color(colors::border_faint())
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(10.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .font_family(theme::FONT_MONO)
                                                            .text_size(px(crate::ui::theme::ft(11.)))
                                                            .text_color(colors::text_secondary())
                                                            .truncate()
                                                            .child(ellipsis(path_str)),
                                                    )
                                                    .when_some(path_copy, |row, p_copy| {
                                                        row.child(
                                                            div()
                                                                .id("mi-copy-path")
                                                                .flex_shrink_0()
                                                                .cursor(CursorStyle::PointingHand)
                                                                .size(px(28.))
                                                                .rounded(px(6.))
                                                                .bg(colors::pill_surface())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                                                        p_copy.clone(),
                                                                    ));
                                                                    this.app_state.update(cx, |s, cx| {
                                                                        s.show_toast("Copied server file path", false, cx);
                                                                    });
                                                                }))
                                                                .child(icon(IconName::Copy, 12., colors::text_muted())),
                                                        )
                                                    }),
                                            ),
                                    )
                                    // Video Streams
                                    .when(!videos.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child("VIDEO STREAMS"),
                                                )
                                                .children(videos.into_iter().map(|v| {
                                                    let dims = match (v.width, v.height) {
                                                        (Some(w), Some(h)) => format!("{}×{}", w, h),
                                                        _ => "—".into(),
                                                    };
                                                    div()
                                                        .p(px(12.))
                                                        .rounded(radii::control())
                                                        .bg(colors::modal_wizard())
                                                        .border_1()
                                                        .border_color(colors::border_subtle())
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(12.))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(crate::ui::theme::ft(13.)))
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(colors::text_primary())
                                                                .child(
                                                                    ellipsis(v.display_title
                                                                        .clone()
                                                                        .unwrap_or_else(|| v.codec.to_uppercase())),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .font_family(theme::FONT_MONO)
                                                                .text_size(px(crate::ui::theme::ft(11.)))
                                                                .text_color(colors::text_muted())
                                                                .child(format!(
                                                                    "{} • {} • {}",
                                                                    v.codec.to_uppercase(),
                                                                    dims,
                                                                    format_kbps(v.bit_rate)
                                                                )),
                                                        )
                                                })),
                                        )
                                    })
                                    // Audio Tracks (2-col)
                                    .when(!audios.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child(format!("AUDIO TRACKS ({})", audios.len())),
                                                )
                                                .child(
                                                    div()
                                                        .grid()
                                                        .grid_cols(2)
                                                        .gap(px(10.))
                                                        .children(audios.into_iter().map(|a| {
                                                            div()
                                                                .p(px(12.))
                                                                .rounded(radii::control())
                                                                .bg(colors::modal_wizard())
                                                                .border_1()
                                                                .border_color(colors::border_subtle())
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(4.))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(colors::text_primary())
                                                                        .truncate()
                                                                        .child(
                                                                            ellipsis(a.display_title
                                                                                .clone()
                                                                                .unwrap_or_else(|| a.codec.to_uppercase())),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .font_family(theme::FONT_MONO)
                                                                        .text_size(px(crate::ui::theme::ft(10.)))
                                                                        .text_color(colors::text_muted())
                                                                        .child(format!(
                                                                            "{} • {}ch • {}",
                                                                            a.language.as_deref().unwrap_or("und").to_uppercase(),
                                                                            a.channels.unwrap_or(2),
                                                                            a.codec.to_uppercase()
                                                                        )),
                                                                )
                                                        })),
                                                ),
                                        )
                                    })
                                    // Subtitles (3-col)
                                    .when(!subs.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(colors::text_muted())
                                                        .child(format!("SUBTITLES ({})", subs.len())),
                                                )
                                                .child(
                                                    div()
                                                        .grid()
                                                        .grid_cols(3)
                                                        .gap(px(10.))
                                                        .children(subs.into_iter().map(|s| {
                                                            div()
                                                                .p(px(10.))
                                                                .rounded(radii::control())
                                                                .bg(colors::modal_wizard())
                                                                .border_1()
                                                                .border_color(colors::border_subtle())
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::ui::theme::ft(12.)))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(colors::text_primary())
                                                                        .truncate()
                                                                        .child(
                                                                            ellipsis(s.display_title
                                                                                .clone()
                                                                                .or(s.language.clone())
                                                                                .unwrap_or_else(|| "Subtitle".into())),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .font_family(theme::FONT_MONO)
                                                                        .text_size(px(crate::ui::theme::ft(10.)))
                                                                        .text_color(colors::text_muted())
                                                                        .child(format!(
                                                                            "{}{}",
                                                                            s.codec.to_uppercase(),
                                                                            if s.is_forced.unwrap_or(false) { " • FORCED" } else { "" }
                                                                        )),
                                                                )
                                                        })),
                                                ),
                                        )
                                    })
                            }),
                    )
                    .with_animation(
                        "mi-fade-in",
                        gpui::Animation::new(std::time::Duration::from_millis(160))
                            .with_easing(gpui::ease_out_quint()),
                        |el, delta| el.opacity(0.15 + delta * 0.85),
                    ),
            )
    }
}

fn mi_cell(label: &'static str, val: String) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(crate::ui::theme::ft(10.)))
                .text_color(colors::text_muted())
                .child(label),
        )
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(crate::ui::theme::ft(12.)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors::text_primary())
                .child(val),
        )
}
