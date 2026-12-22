//! Building only what is near the screen.
//!
//! GPUI lays out and paints every element it is given on every frame, visible or not. So:
//! - `virtual_grid`: the library grids build only the rows near the screen. They grow 80 cards at a
//!   time as you near the end; building every loaded card on every frame made scrolling choppy
//!   (issue #9), most of all with a trackpad.
//! - `lazy_section`: Home builds only the sections near the screen.
//! - `strip_items`: horizontally scrolled rows build only the cards near their visible part.
//!
//! What is skipped is replaced by spacers of the same size, so pages keep their length and scroll
//! positions.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    AnyElement, IntoElement, ParentElement, ScrollHandle, SharedString, Styled, canvas, div,
    prelude::FluentBuilder, px,
};

/// Rows built beyond each edge of the screen. Rendering reads this frame's scroll offset, so one
/// row covers what a single frame of scrolling can reveal.
const BUFFER_ROWS: usize = 1;
/// Limit the first frame to a few screens while the grid's row height is measured.
const INITIAL_ITEMS: usize = 80;
/// Cards built beyond each side of a horizontal strip's visible part.
const BUFFER_ITEMS: usize = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Measured {
    /// Top of the grid within the scrolled page.
    content_top: f32,
    /// One row plus the gap below it.
    stride: f32,
    cols: u16,
}

/// Where a lazy section sat in the page, and the window size it was measured at.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Section {
    content_top: f32,
    height: f32,
    viewport_w: f32,
    viewport_h: f32,
}

thread_local! {
    /// The page's scroll offset (zero or negative), the window height and width, for this frame.
    static FRAME: Cell<(f32, f32, f32)> = const { Cell::new((0.0, 0.0, 0.0)) };
    /// Each grid's layout as measured in the previous frame.
    static MEASURED: RefCell<HashMap<&'static str, Measured>> = RefCell::new(HashMap::new());
    /// Each lazy section as measured the last time it was built.
    static SECTIONS: RefCell<HashMap<SharedString, Section>> = RefCell::new(HashMap::new());
}

/// Call once a frame, before the page is built, with the page's scroll offset and window size.
pub fn begin_frame(scroll_y: f32, viewport_h: f32, viewport_w: f32) {
    FRAME.set((scroll_y, viewport_h, viewport_w));
}

/// Forgets measurements after navigating: grids and sections may sit elsewhere on the new page.
pub fn reset() {
    MEASURED.with_borrow_mut(HashMap::clear);
    SECTIONS.with_borrow_mut(HashMap::clear);
}

/// Which rows to build: those within the window plus a buffer, or all of them until the grid has
/// been measured once.
fn rows_to_build(
    measured: Option<Measured>,
    cols: u16,
    rows: usize,
    scroll_y: f32,
    viewport_h: f32,
) -> Range<usize> {
    let Some(m) = measured.filter(|m| m.cols == cols && m.stride > 1.0) else {
        return 0..rows.min(INITIAL_ITEMS.div_ceil(cols.max(1) as usize));
    };
    if rows == 0 {
        return 0..0;
    }
    let top = m.content_top + scroll_y;
    let first = ((-top) / m.stride).floor().max(0.0) as usize;
    let last = ((viewport_h - top) / m.stride).ceil().max(0.0) as usize;
    let first = first.saturating_sub(BUFFER_ROWS).min(rows - 1);
    let last = (last + BUFFER_ROWS).clamp(first + 1, rows);
    first..last
}

/// A grid of `count` cards in `cols` columns with `gap` between them, built through `card`. Each
/// `id` must be unique among the grids on screen. Rows must all have the same height.
pub fn virtual_grid(
    id: &'static str,
    count: usize,
    cols: u16,
    gap: f32,
    mut card: impl FnMut(usize) -> AnyElement,
) -> impl IntoElement {
    let cols = cols.max(1);
    let rows = count.div_ceil(cols as usize);
    let (scroll_y, viewport_h, _) = FRAME.get();
    let measured = MEASURED.with_borrow(|m| m.get(id).copied());
    let needs_measurement = measured
        .filter(|m| m.cols == cols && m.stride > 1.0)
        .is_none();
    let built = rows_to_build(measured, cols, rows, scroll_y, viewport_h);
    let stride = measured.map(|m| m.stride).unwrap_or(0.0);
    let (top_pad, bottom_pad) = if built == (0..rows) {
        (0.0, 0.0)
    } else {
        (
            built.start as f32 * stride,
            (rows - built.end) as f32 * stride,
        )
    };
    let first = built.start * cols as usize;
    let end = (built.end * cols as usize).min(count);
    let built_rows = built.len();

    div()
        .w_full()
        .flex()
        .flex_col()
        .when(top_pad > 0.0, |d| {
            d.child(div().flex_shrink_0().h(px(top_pad)))
        })
        .child(
            div()
                .relative()
                .grid()
                .grid_cols(cols)
                .gap(px(gap))
                .children((first..end).map(&mut card))
                .child(
                    canvas(
                        move |bounds, window, _| {
                            if built_rows == 0 {
                                return;
                            }
                            let stride = (f32::from(bounds.size.height) + gap) / built_rows as f32;
                            let laid_out = laid_out_scroll_y(window);
                            let content_top = f32::from(bounds.origin.y) - laid_out - top_pad;
                            // GPUI clamped the scroll offset after the rows were chosen (the grid
                            // got shorter while scrolled to its end): choose them again.
                            if needs_measurement || (laid_out - scroll_y).abs() > 0.5 {
                                window.request_animation_frame();
                            }
                            MEASURED.with_borrow_mut(|m| {
                                m.insert(
                                    id,
                                    Measured {
                                        content_top,
                                        stride,
                                        cols,
                                    },
                                );
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                ),
        )
        .when(bottom_pad > 0.0, |d| {
            d.child(div().flex_shrink_0().h(px(bottom_pad)))
        })
}

/// The page's scroll offset as laid out, for a canvas's prepaint. It can differ from the offset
/// the frame was built with: GPUI clamps the offset when it lays out a page that got shorter.
fn laid_out_scroll_y(window: &gpui::Window) -> f32 {
    f32::from(window.element_offset().y)
}

/// Whether a measured section is far enough off screen to stand in a spacer: more than half a
/// window beyond either edge, and measured at this window size (Home's hero follows the height).
fn section_is_far(m: Option<Section>, scroll_y: f32, viewport_h: f32, viewport_w: f32) -> bool {
    let Some(m) =
        m.filter(|m| m.viewport_w == viewport_w && m.viewport_h == viewport_h && m.height > 0.0)
    else {
        return false;
    };
    is_far_from_screen(m.content_top, m.height, scroll_y, viewport_h)
}

fn is_far_from_screen(content_top: f32, height: f32, scroll_y: f32, viewport_h: f32) -> bool {
    let margin = viewport_h * 0.5;
    let top = content_top + scroll_y;
    top > viewport_h + margin || top + height < -margin
}

/// Whether page content `height` tall, `content_top` down the page, is more than half a window off
/// screen this frame. False before `begin_frame` has a window size.
pub fn content_is_far(content_top: f32, height: f32) -> bool {
    let (scroll_y, viewport_h, _) = FRAME.get();
    viewport_h > 0.0 && is_far_from_screen(content_top, height, scroll_y, viewport_h)
}

/// A page section that is only built while near the screen; elsewhere a spacer of its last
/// measured height stands in. `key` must change when the section's contents change size (for
/// example, include its item count and the display settings that size it), so a stale height is
/// never used. Measurements are also dropped when the window changes size.
pub fn lazy_section(key: SharedString, build: impl FnOnce() -> AnyElement) -> AnyElement {
    let (scroll_y, viewport_h, viewport_w) = FRAME.get();
    let measured = SECTIONS.with_borrow(|m| m.get(&key).copied());
    if section_is_far(measured, scroll_y, viewport_h, viewport_w)
        && let Some(m) = measured
    {
        // The spacer keeps the measured height but checks where it now sits: something above it
        // may have changed size, or GPUI may have clamped the scroll offset (the page got shorter
        // while scrolled to its end). If that brought it near the screen, build it next frame.
        return canvas(
            move |bounds, window, _| {
                let laid_out = laid_out_scroll_y(window);
                let content_top = f32::from(bounds.origin.y) - laid_out;
                let moved = (content_top - m.content_top).abs() > 0.5;
                let clamped = (laid_out - scroll_y).abs() > 0.5;
                if !moved && !clamped {
                    return;
                }
                let now = Section { content_top, ..m };
                if moved {
                    SECTIONS.with_borrow_mut(|s| {
                        s.insert(key, now);
                    });
                }
                if !section_is_far(Some(now), laid_out, viewport_h, viewport_w) {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .w_full()
        .flex_shrink_0()
        .h(px(m.height))
        .into_any_element();
    }
    div()
        .w_full()
        .relative()
        .child(build())
        .child(
            canvas(
                move |bounds, window, _| {
                    let section = Section {
                        content_top: f32::from(bounds.origin.y) - laid_out_scroll_y(window),
                        height: f32::from(bounds.size.height),
                        viewport_w,
                        viewport_h,
                    };
                    SECTIONS.with_borrow_mut(|m| {
                        m.insert(key, section);
                    });
                },
                |_, _, _, _| {},
            )
            // Pinned to the top: an absolute child with no offsets sits where it would flow, which
            // here is below the section, and every section then measured one height too low.
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

/// Which of `count` items, `stride` apart with `pad` of padding on each side and `gap` between
/// them, a strip `width` wide and scrolled to `offset_x` (zero or negative) should build.
/// Everything until it has a width.
fn strip_range(
    width: f32,
    offset_x: f32,
    count: usize,
    pad: f32,
    stride: f32,
    gap: f32,
) -> Range<usize> {
    if width <= 0.0 || stride <= 0.0 || count == 0 {
        return 0..count;
    }
    // GPUI clamps the offset when it lays the strip out, after this frame is built: clamp it here
    // too, so a strip whose list got shorter, or that got wider, builds what will be on screen.
    let max_scroll = (2.0 * pad + count as f32 * stride - gap - width).max(0.0);
    let left = -offset_x.clamp(-max_scroll, 0.0) - pad;
    let first = (left / stride).floor().max(0.0) as usize;
    let last = ((left + width) / stride).ceil().max(0.0) as usize;
    let first = first.saturating_sub(BUFFER_ITEMS).min(count - 1);
    let last = (last + BUFFER_ITEMS).clamp(first + 1, count);
    first..last
}

/// The children of a horizontally scrolled strip of `count` items, each `item_w` wide with `gap`
/// between them and `lead` of padding on each side, scrolled by `handle`. Only the items near the
/// visible part are built through `build`; spacers keep the strip's width.
pub fn strip_items(
    handle: &ScrollHandle,
    count: usize,
    lead: f32,
    item_w: f32,
    gap: f32,
    mut build: impl FnMut(usize) -> AnyElement,
) -> Vec<AnyElement> {
    let stride = item_w + gap;
    // The strip's laid-out width is last frame's, which lags a resize. Strips span the window, so
    // the window's width this frame is never narrower: building for it covers what will show.
    let (_, _, viewport_w) = FRAME.get();
    let width = f32::from(handle.bounds().size.width).max(viewport_w);
    let range = strip_range(
        width,
        f32::from(handle.offset().x),
        count,
        lead,
        stride,
        gap,
    );
    let mut out = Vec::with_capacity(range.len() + 2);
    if range.start > 0 {
        out.push(spacer_w(range.start as f32 * stride - gap));
    }
    out.extend(range.clone().map(&mut build));
    if range.end < count {
        out.push(spacer_w((count - range.end) as f32 * stride - gap));
    }
    out
}

fn spacer_w(w: f32) -> AnyElement {
    div().flex_shrink_0().w(px(w.max(0.0))).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_build_the_visible_items_plus_a_buffer() {
        // Not laid out yet: everything.
        assert_eq!(strip_range(0.0, 0.0, 20, 8.0, 200.0, 16.0), 0..20);
        // 1400 px wide, items 200 px apart: 0..7 on screen, plus two.
        assert_eq!(strip_range(1400.0, 0.0, 20, 8.0, 200.0, 16.0), 0..9);
        // Scrolled 1000 px: items 4..12 are on screen.
        assert_eq!(strip_range(1400.0, -1000.0, 20, 8.0, 200.0, 16.0), 2..14);
        // At the end: the strip is 4000 px wide, so it scrolls at most 2600 px.
        assert_eq!(strip_range(1400.0, -2600.0, 20, 8.0, 200.0, 16.0), 10..20);
        assert_eq!(strip_range(1400.0, 0.0, 3, 8.0, 200.0, 16.0), 0..3);
    }

    #[test]
    fn strips_build_for_the_offset_gpui_will_clamp_to() {
        // Scrolled to the end of 20 items, then the list shrinks to 12: GPUI will clamp the offset
        // to 1000 px, where items 4..12 show.
        assert_eq!(strip_range(1400.0, -2600.0, 12, 8.0, 200.0, 16.0), 2..12);
        // To 5 items, which fit without scrolling.
        assert_eq!(strip_range(1400.0, -2600.0, 5, 8.0, 200.0, 16.0), 0..5);
    }

    #[test]
    fn sections_stand_in_only_when_far_and_measured_at_this_width() {
        let m = |top: f32| {
            Some(Section {
                content_top: top,
                height: 400.0,
                viewport_w: 1440.0,
                viewport_h: 900.0,
            })
        };
        // Window 900 tall: a section starting at 1300 is within half a window below.
        assert!(!section_is_far(m(1300.0), 0.0, 900.0, 1440.0));
        assert!(section_is_far(m(1500.0), 0.0, 900.0, 1440.0));
        // Scrolled 3000 px: a section at 2000..2400 is 600 above the window, more than 450.
        assert!(section_is_far(m(2000.0), -3000.0, 900.0, 1440.0));
        assert!(!section_is_far(m(2200.0), -3000.0, 900.0, 1440.0));
        // Measured at another width or height, or never: build it.
        assert!(!section_is_far(m(5000.0), 0.0, 900.0, 1280.0));
        assert!(!section_is_far(m(5000.0), 0.0, 640.0, 1440.0));
        assert!(!section_is_far(None, 0.0, 900.0, 1440.0));
    }

    fn m(content_top: f32, stride: f32) -> Option<Measured> {
        Some(Measured {
            content_top,
            stride,
            cols: 6,
        })
    }

    #[test]
    fn limits_initial_rows_until_measured() {
        assert_eq!(rows_to_build(None, 6, 40, 0.0, 900.0), 0..14);
        // A new column count changes the row height: measure again.
        let other_cols = Some(Measured {
            content_top: 200.0,
            stride: 400.0,
            cols: 5,
        });
        assert_eq!(rows_to_build(other_cols, 6, 40, 0.0, 900.0), 0..14);
    }

    #[test]
    fn builds_the_rows_on_screen_plus_a_buffer() {
        // Grid starts 200 px down the page; rows are 400 px apart; window 900 px tall.
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 40, 0.0, 900.0), 0..3);
        // Scrolled 4000 px: rows 9 to 11 are on screen.
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 40, -4000.0, 900.0), 8..13);
        // Near the end the range stops at the last row.
        assert_eq!(
            rows_to_build(m(200.0, 400.0), 6, 40, -15600.0, 900.0),
            37..40
        );
    }

    #[test]
    fn always_builds_a_row_to_measure() {
        // Scrolled past the whole grid.
        let r = rows_to_build(m(200.0, 400.0), 6, 10, -50_000.0, 900.0);
        assert_eq!(r, 9..10);
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 0, 0.0, 900.0), 0..0);
    }
}
