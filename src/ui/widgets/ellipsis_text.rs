//! A single-line text element that adds its own "…" when it does not fit.
//!
//! GPUI 0.2.2's `truncate()` only ellipsizes when the text's width is known on
//! the first measure of a frame. Its `TextLayout` caches that first, usually
//! unbounded, measure for nowrap text, so most labels in flex rows were just
//! clipped mid-glyph. This element measures itself without that cache, lets
//! flex shrink it (like CSS `overflow: hidden` items), and truncates against
//! its final bounds at prepaint.
//!
//! Use it as the text child of a `.truncate()` div:
//! `div().min_w_0().truncate().child(ellipsis(title))`.
//!
//! When that div is sized by its text inside a flex row (no `flex_1`, say a name followed by a
//! tag), make it `.flex()` too. Taffy's sizing pass on a block div lays its child out again at
//! min-content width, and a cached final layout of the div then keeps the label at "…".

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, ShapedLine, SharedString, Size, TextAlign, TextRun, Window,
    point, px,
};

const SUFFIX: &str = "…";

/// Wrap a label so it ellipsizes to whatever width layout gives it.
pub fn ellipsis(text: impl Into<SharedString>) -> EllipsisText {
    EllipsisText {
        text: single_line(text.into()),
    }
}

pub struct EllipsisText {
    text: SharedString,
}

/// `shape_line` panics on newlines, and a one-line label should never wrap.
fn single_line(text: SharedString) -> SharedString {
    if text.contains(['\n', '\r']) {
        SharedString::from(text.replace(['\r', '\n'], " "))
    } else {
        text
    }
}

/// Width the measure closure reports for a given constraint.
fn measured_width(
    known: Option<Pixels>,
    available: AvailableSpace,
    full: Pixels,
    min_content: Pixels,
) -> Pixels {
    if let Some(w) = known {
        return w;
    }
    match available {
        AvailableSpace::Definite(x) => full.min(x).max(px(0.)),
        AvailableSpace::MinContent => min_content,
        AvailableSpace::MaxContent => full,
    }
}

pub struct EllipsisLayout {
    full: ShapedLine,
    full_width: Pixels,
    font: gpui::Font,
    font_size: Pixels,
    line_height: Pixels,
    align: TextAlign,
    run: TextRun,
}

impl IntoElement for EllipsisText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EllipsisText {
    type RequestLayoutState = EllipsisLayout;
    type PrepaintState = Option<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let rem = window.rem_size();
        let font_size = style.font_size.to_pixels(rem);
        let line_height = style.line_height.to_pixels(font_size.into(), rem);
        let run = style.to_run(self.text.len());

        let full = window.text_system().shape_line(
            self.text.clone(),
            font_size,
            std::slice::from_ref(&run),
            None,
        );
        let full_width = full.width.ceil();
        let suffix_run = style.to_run(SUFFIX.len());
        let suffix_width = window
            .text_system()
            .shape_line(SUFFIX.into(), font_size, &[suffix_run], None)
            .width
            .ceil();
        let min_content = full_width.min(suffix_width);

        // Default style: flex_shrink 1, so a row can squeeze the label down to its "…".
        let layout_id = window.request_measured_layout(
            gpui::Style::default(),
            move |known, available, _, _| Size {
                width: measured_width(known.width, available.width, full_width, min_content),
                height: known.height.unwrap_or(line_height),
            },
        );

        (
            layout_id,
            EllipsisLayout {
                full,
                full_width,
                font: style.font(),
                font_size,
                line_height,
                align: style.text_align,
                run,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Half a pixel of slack absorbs layout rounding so text that fits keeps its last glyph.
        if layout.full_width <= bounds.size.width + px(0.5) {
            return None;
        }
        let mut runs = vec![layout.run.clone()];
        let shortened = cx
            .text_system()
            .line_wrapper(layout.font.clone(), layout.font_size)
            .truncate_line(self.text.clone(), bounds.size.width, SUFFIX, &mut runs);
        Some(
            window
                .text_system()
                .shape_line(shortened, layout.font_size, &runs, None),
        )
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        shortened: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line = shortened.as_ref().unwrap_or(&layout.full);
        let slack = (bounds.size.width - line.width).max(px(0.));
        let dx = match layout.align {
            TextAlign::Left => px(0.),
            TextAlign::Center => slack / 2.,
            TextAlign::Right => slack,
        };
        let origin = point(bounds.origin.x + dx, bounds.origin.y);
        let _ = line.paint(origin, layout.line_height, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_never_exceeds_the_offered_width() {
        let full = px(240.);
        let min = px(12.);
        assert_eq!(
            measured_width(None, AvailableSpace::Definite(px(100.)), full, min),
            px(100.)
        );
        assert_eq!(
            measured_width(None, AvailableSpace::Definite(px(400.)), full, min),
            full
        );
        assert_eq!(
            measured_width(None, AvailableSpace::MaxContent, full, min),
            full
        );
        assert_eq!(
            measured_width(None, AvailableSpace::MinContent, full, min),
            min
        );
        assert_eq!(
            measured_width(Some(px(80.)), AvailableSpace::MaxContent, full, min),
            px(80.)
        );
    }

    #[test]
    fn newlines_are_flattened() {
        assert_eq!(single_line("a\r\nb\nc".into()).as_ref(), "a  b c");
        assert_eq!(single_line("plain".into()).as_ref(), "plain");
    }
}
