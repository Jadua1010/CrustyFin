use gpui::{Entity, IntoElement, ScrollHandle, SharedString, div, prelude::*, px};

use crate::backend::models::MediaItem;
use crate::ui::app_state::CrustyFinState;
use crate::ui::theme::{DisplayMetrics, colors};
use crate::ui::transitions;
use crate::ui::widgets::hover_info::HoverInfo;
use crate::ui::widgets::media_card::render_poster_card_with_info_and_download;
use crate::ui::widgets::scroll_controls::horizontal_scroll_arrows;

pub fn render_recently_added_feed(
    title: &str,
    id_prefix: &str,
    items: &[MediaItem],
    state: &CrustyFinState,
    entity: Entity<CrustyFinState>,
    scroll_handle: &ScrollHandle,
    metrics: &DisplayMetrics,
    info: Option<&HoverInfo>,
) -> impl IntoElement {
    if items.is_empty() {
        return div().into_any_element();
    }

    let sh_track = scroll_handle.clone();
    let card_w = metrics.rec_card_w;
    let card_h = metrics.rec_card_h;
    let pad_x = metrics.page_pad_x;
    let gap = metrics.s(18.0);
    let step = (card_w + gap) * 3.0;
    let title_px = metrics.section_title_px;
    let card_title_px = metrics.card_title_px;
    let card_sub_px = metrics.card_sub_px;
    let arrow_sz = metrics.s(30.0);
    let arrow_icon_sz = metrics.s(14.0);
    let ui_scale = metrics.scale;
    // Smaller Home cards get smaller buttons and text to match, within reason.
    let card_scale = metrics.home_card_factor.clamp(0.7, 1.0);
    let prev_id = SharedString::from(format!("{}-scroll-prev", id_prefix));
    let next_id = SharedString::from(format!("{}-scroll-next", id_prefix));
    let scroll_anim_key = SharedString::from(format!("{}-scroll", id_prefix));
    let scroll_anim_wheel = scroll_anim_key.clone();
    let track_pad = metrics.s(8.0);
    let outer_pad_x = (pad_x - track_pad).max(12.0);
    let header_pad_x = pad_x - outer_pad_x;

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(outer_pad_x))
        .flex()
        .flex_col()
        .gap(px((metrics.s(14.) - metrics.s(8.)).max(4.0)))
        .child(
            div()
                .px(px(header_pad_x))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(title_px))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors::text_primary())
                        .child(title.to_string()),
                )
                .child(horizontal_scroll_arrows(
                    scroll_anim_key,
                    prev_id,
                    next_id,
                    scroll_handle.clone(),
                    step,
                    arrow_sz,
                    arrow_icon_sz,
                    ui_scale,
                )),
        )
        .child(
            div()
                .id(SharedString::from(format!("{}-scroll-row", id_prefix)))
                .w_full()
                .map(|row| transitions::horizontal_strip(row, &sh_track, scroll_anim_wheel))
                .pt(px(metrics.s(8.)))
                .pb(px(metrics.s(14.)))
                .px(px(header_pad_x))
                .flex()
                .flex_row()
                .gap(px(gap))
                .children(crate::ui::widgets::virtual_grid::strip_items(
                    scroll_handle,
                    items.len(),
                    header_pad_x,
                    card_w,
                    gap,
                    |i| {
                        render_poster_card_with_info_and_download(
                            &items[i],
                            id_prefix,
                            Some(card_w),
                            card_h,
                            (card_title_px * card_scale.max(0.85)).round(),
                            (card_sub_px * card_scale.max(0.85)).round(),
                            ui_scale * card_scale,
                            state,
                            entity.clone(),
                            info,
                        )
                        .into_any_element()
                    },
                )),
        )
        .into_any_element()
}
