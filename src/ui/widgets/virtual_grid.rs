//! A poster grid that only builds the rows near the screen.
//!
//! The library pages scroll as one page, and their grids grow 80 cards at a time as you near the
//! end. Building every loaded card on every frame made scrolling choppy (issue #9), most of all
//! with a trackpad, which delivers a frame's worth of scrolling at a high rate. Rows off screen are
//! replaced by spacers of the same height, so the page keeps its length and scroll position.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

use gpui::{AnyElement, IntoElement, ParentElement, Styled, canvas, div, prelude::FluentBuilder, px};

/// Rows built beyond each edge of the screen, so fast flicks don't reveal empty space.
const BUFFER_ROWS: usize = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Measured {
    /// Top of the grid within the scrolled page.
    content_top: f32,
    /// One row plus the gap below it.
    stride: f32,
    cols: u16,
}

thread_local! {
    /// The page's scroll offset (zero or negative) and the window height, for this frame.
    static FRAME: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
    /// Each grid's layout as measured in the previous frame.
    static MEASURED: RefCell<HashMap<&'static str, Measured>> = RefCell::new(HashMap::new());
}

/// Call once a frame, before the page is built, with the page's scroll offset and window height.
pub fn begin_frame(scroll_y: f32, viewport_h: f32) {
    FRAME.set((scroll_y, viewport_h));
}

/// Forgets measurements after navigating: the grid may sit elsewhere on the new page.
pub fn reset() {
    MEASURED.with_borrow_mut(HashMap::clear);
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
        return 0..rows;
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
    let (scroll_y, viewport_h) = FRAME.get();
    let measured = MEASURED.with_borrow(|m| m.get(id).copied());
    let built = rows_to_build(measured, cols, rows, scroll_y, viewport_h);
    let stride = measured.map(|m| m.stride).unwrap_or(0.0);
    let (top_pad, bottom_pad) = if built == (0..rows) {
        (0.0, 0.0)
    } else {
        (built.start as f32 * stride, (rows - built.end) as f32 * stride)
    };
    let first = built.start * cols as usize;
    let end = (built.end * cols as usize).min(count);
    let built_rows = built.len();

    div()
        .w_full()
        .flex()
        .flex_col()
        .when(top_pad > 0.0, |d| d.child(div().flex_shrink_0().h(px(top_pad))))
        .child(
            div()
                .relative()
                .grid()
                .grid_cols(cols)
                .gap(px(gap))
                .children((first..end).map(&mut card))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            if built_rows == 0 {
                                return;
                            }
                            let stride = (f32::from(bounds.size.height) + gap) / built_rows as f32;
                            let content_top = f32::from(bounds.origin.y) - scroll_y - top_pad;
                            MEASURED.with_borrow_mut(|m| {
                                m.insert(id, Measured { content_top, stride, cols });
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                ),
        )
        .when(bottom_pad > 0.0, |d| d.child(div().flex_shrink_0().h(px(bottom_pad))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(content_top: f32, stride: f32) -> Option<Measured> {
        Some(Measured { content_top, stride, cols: 6 })
    }

    #[test]
    fn builds_everything_until_measured() {
        assert_eq!(rows_to_build(None, 6, 40, 0.0, 900.0), 0..40);
        // A new column count changes the row height: measure again.
        let other_cols = Some(Measured { content_top: 200.0, stride: 400.0, cols: 5 });
        assert_eq!(rows_to_build(other_cols, 6, 40, 0.0, 900.0), 0..40);
    }

    #[test]
    fn builds_the_rows_on_screen_plus_a_buffer() {
        // Grid starts 200 px down the page; rows are 400 px apart; window 900 px tall.
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 40, 0.0, 900.0), 0..4);
        // Scrolled 4000 px: rows 9 to 11 are on screen.
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 40, -4000.0, 900.0), 7..14);
        // Near the end the range stops at the last row.
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 40, -15600.0, 900.0), 36..40);
    }

    #[test]
    fn always_builds_a_row_to_measure() {
        // Scrolled past the whole grid.
        let r = rows_to_build(m(200.0, 400.0), 6, 10, -50_000.0, 900.0);
        assert_eq!(r, 9..10);
        assert_eq!(rows_to_build(m(200.0, 400.0), 6, 0, 0.0, 900.0), 0..0);
    }
}
