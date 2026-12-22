#![allow(dead_code)]

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, IntoElement,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, Render, ShapedLine, SharedString, Style, TextRun, UTF16Selection, Window,
    actions, div, fill, point, prelude::*, px, relative, rgba, size,
};
use std::ops::Range;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

use super::super::theme;

actions!(
    crusty_text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        MoveWordLeft,
        MoveWordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Submit,
        TabNext,
        TabPrev,
        ClearField,
    ]
);

pub const KEY_CONTEXT: &str = "CrustyTextInput";

#[derive(Clone, Debug)]
pub struct TextInputMenuRequest {
    pub entity: Entity<TextInput>,
    pub position: Point<Pixels>,
}

pub struct TextInputMenuBroker {
    open_cb: Rc<dyn Fn(TextInputMenuRequest, &mut App)>,
}

impl gpui::Global for TextInputMenuBroker {}

pub fn register_menu_broker(
    cx: &mut App,
    open_cb: impl Fn(TextInputMenuRequest, &mut App) + 'static,
) {
    cx.set_global(TextInputMenuBroker {
        open_cb: Rc::new(open_cb),
    });
}

pub fn register_key_bindings(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let word_left = "alt-left";
    #[cfg(not(target_os = "macos"))]
    let word_left = "ctrl-left";
    #[cfg(target_os = "macos")]
    let word_right = "alt-right";
    #[cfg(not(target_os = "macos"))]
    let word_right = "ctrl-right";
    #[cfg(target_os = "macos")]
    let sel_word_left = "alt-shift-left";
    #[cfg(not(target_os = "macos"))]
    let sel_word_left = "ctrl-shift-left";
    #[cfg(target_os = "macos")]
    let sel_word_right = "alt-shift-right";
    #[cfg(not(target_os = "macos"))]
    let sel_word_right = "ctrl-shift-right";
    #[cfg(target_os = "macos")]
    let del_word_left = "alt-backspace";
    #[cfg(not(target_os = "macos"))]
    let del_word_left = "ctrl-backspace";
    #[cfg(target_os = "macos")]
    let del_word_right = "alt-delete";
    #[cfg(not(target_os = "macos"))]
    let del_word_right = "ctrl-delete";

    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", Delete, Some(KEY_CONTEXT)),
        KeyBinding::new(del_word_left, DeleteWordLeft, Some(KEY_CONTEXT)),
        KeyBinding::new(del_word_right, DeleteWordRight, Some(KEY_CONTEXT)),
        KeyBinding::new("left", Left, Some(KEY_CONTEXT)),
        KeyBinding::new("right", Right, Some(KEY_CONTEXT)),
        KeyBinding::new(word_left, MoveWordLeft, Some(KEY_CONTEXT)),
        KeyBinding::new(word_right, MoveWordRight, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(KEY_CONTEXT)),
        KeyBinding::new(sel_word_left, SelectWordLeft, Some(KEY_CONTEXT)),
        KeyBinding::new(sel_word_right, SelectWordRight, Some(KEY_CONTEXT)),
        KeyBinding::new("home", Home, Some(KEY_CONTEXT)),
        KeyBinding::new("end", End, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(KEY_CONTEXT)),
        KeyBinding::new("secondary-a", SelectAll, Some(KEY_CONTEXT)),
        KeyBinding::new("secondary-v", Paste, Some(KEY_CONTEXT)),
        KeyBinding::new("secondary-c", Copy, Some(KEY_CONTEXT)),
        KeyBinding::new("secondary-x", Cut, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Submit, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", TabNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", TabPrev, Some(KEY_CONTEXT)),
    ]);
    if cfg!(target_os = "macos") {
        // A Mac keyboard has no Home or End: Cmd with an arrow goes to the start or end.
        cx.bind_keys([
            KeyBinding::new("cmd-left", Home, Some(KEY_CONTEXT)),
            KeyBinding::new("cmd-right", End, Some(KEY_CONTEXT)),
            KeyBinding::new("cmd-shift-left", SelectHome, Some(KEY_CONTEXT)),
            KeyBinding::new("cmd-shift-right", SelectEnd, Some(KEY_CONTEXT)),
        ]);
    }
}

#[derive(Debug, Clone)]
pub enum TextInputEvent {
    Change(String),
    Submit(String),
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_offset_x: Pixels,
    is_selecting: bool,
    is_password: bool,
    monospace: bool,
    centered: bool,
    text_size: Pixels,
    text_color: Hsla,
    placeholder_color: Hsla,
    selection_color: Hsla,
    cursor_color: Hsla,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: String::new(),
            placeholder: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_offset_x: px(0.),
            is_selecting: false,
            is_password: false,
            monospace: false,
            centered: false,
            text_size: px(14.),
            text_color: theme::colors::text_primary(),
            placeholder_color: theme::colors::text_subtle(),
            selection_color: rgba(0xFFFFFF38).into(),
            cursor_color: theme::colors::emerald_light(),
        }
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn with_initial_value(mut self, value: impl Into<String>) -> Self {
        let s = value.into();
        let len = s.len();
        self.content = s;
        self.selected_range = len..len;
        self
    }

    pub fn password(mut self, is_password: bool) -> Self {
        self.is_password = is_password;
        self
    }

    pub fn monospace(mut self, monospace: bool) -> Self {
        self.monospace = monospace;
        self
    }

    pub fn centered(mut self, centered: bool) -> Self {
        self.centered = centered;
        self
    }

    pub fn text_size(mut self, size: Pixels) -> Self {
        self.text_size = size;
        self
    }

    /// Updates the text size of a live input, e.g. after the font-scale preference changes.
    pub fn set_text_size(&mut self, size: Pixels, cx: &mut Context<Self>) {
        if self.text_size != size {
            self.text_size = size;
            cx.notify();
        }
    }

    pub fn text_color(mut self, color: Hsla) -> Self {
        self.text_color = color;
        self
    }

    pub fn placeholder_color(mut self, color: Hsla) -> Self {
        self.placeholder_color = color;
        self
    }

    pub fn cursor_color(mut self, color: Hsla) -> Self {
        self.cursor_color = color;
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_text(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        let s = value.into();
        let len = s.len();
        self.content = s;
        self.selected_range = len..len;
        self.marked_range = None;
        self.selection_reversed = false;
        self.scroll_offset_x = px(0.);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    pub fn has_selection(&self) -> bool {
        !self.selected_range.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub fn is_password_field(&self) -> bool {
        self.is_password
    }

    pub fn perform_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            if !self.is_password {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.content[self.selected_range.clone()].to_string(),
                ));
            }
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    pub fn perform_copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.is_password {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    pub fn perform_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let cleaned = text.replace(['\r', '\n'], "");
            self.replace_text_in_range(None, &cleaned, window, cx);
        }
    }

    pub fn perform_select_all(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    pub fn perform_clear(&mut self, cx: &mut Context<Self>) {
        if !self.content.is_empty() {
            self.set_text("", cx);
            cx.emit(TextInputEvent::Change(String::new()));
        }
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let clamped = self.clamp_to_char_boundary(offset);
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = self.clamp_to_char_boundary(offset);
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    fn clamp_to_char_boundary(&self, offset: usize) -> usize {
        let mut idx = offset.min(self.content.len());
        while idx > 0 && !self.content.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = self.clamp_to_char_boundary(offset);
        self.content[..offset]
            .grapheme_indices(true)
            .next_back()
            .map(|(idx, _)| idx)
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = self.clamp_to_char_boundary(offset);
        self.content[offset..]
            .grapheme_indices(true)
            .nth(1)
            .map(|(idx, _)| offset + idx)
            .unwrap_or(self.content.len())
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
    }

    fn move_word_left(&mut self, _: &MoveWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.is_password {
            0
        } else {
            previous_word_boundary(&self.content, self.cursor_offset())
        };
        self.move_to(target, cx);
    }

    fn move_word_right(&mut self, _: &MoveWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.is_password {
            self.content.len()
        } else {
            next_word_boundary(&self.content, self.cursor_offset())
        };
        self.move_to(target, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.is_password {
            0
        } else {
            previous_word_boundary(&self.content, self.cursor_offset())
        };
        self.select_to(target, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.is_password {
            self.content.len()
        } else {
            next_word_boundary(&self.content, self.cursor_offset())
        };
        self.select_to(target, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.perform_select_all(cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let target = if self.is_password {
                0
            } else {
                previous_word_boundary(&self.content, self.cursor_offset())
            };
            self.select_to(target, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let target = if self.is_password {
                self.content.len()
            } else {
                next_word_boundary(&self.content, self.cursor_offset())
            };
            self.select_to(target, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.perform_paste(window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.perform_copy(cx);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.perform_cut(window, cx);
    }

    fn clear_field(&mut self, _: &ClearField, _: &mut Window, cx: &mut Context<Self>) {
        self.perform_clear(cx);
    }

    fn tab_next(&mut self, _: &TabNext, window: &mut Window, cx: &mut Context<Self>) {
        window.focus_next();
        cx.stop_propagation();
    }

    fn tab_prev(&mut self, _: &TabPrev, window: &mut Window, cx: &mut Context<Self>) {
        window.focus_prev();
        cx.stop_propagation();
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submit(self.content.clone()));
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        self.is_selecting = true;
        if event.click_count >= 3 {
            self.selected_range = 0..self.content.len();
            self.selection_reversed = false;
            cx.notify();
            return;
        }
        let pos = self.index_for_mouse_position(event.position);
        if event.click_count == 2 && !self.is_password {
            self.selected_range = word_range_at(&self.content, pos);
            self.selection_reversed = false;
            cx.notify();
            return;
        }
        if event.modifiers.shift {
            self.select_to(pos, cx);
        } else {
            self.move_to(pos, cx);
        }
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        self.is_selecting = false;
        if self.selected_range.is_empty() {
            let pos = self.index_for_mouse_position(event.position);
            self.move_to(pos, cx);
        }
        let req = TextInputMenuRequest {
            entity: cx.entity(),
            position: event.position,
        };
        if let Some(cb) = cx
            .try_global::<TextInputMenuBroker>()
            .map(|b| b.open_cb.clone())
        {
            cb(req, cx);
        }
        cx.stop_propagation();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else {
            return 0;
        };
        let Some(line) = self.last_layout.as_ref() else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        let text_left = self.text_origin_x(bounds, line);
        let rel_x = position.x - text_left;
        let display_idx = line.closest_index_for_x(rel_x);
        display_offset_to_content_offset(&self.content, display_idx, self.is_password)
    }

    fn text_origin_x(&self, bounds: &Bounds<Pixels>, line: &ShapedLine) -> Pixels {
        if self.centered && !self.content.is_empty() {
            let line_w = line.width;
            if line_w < bounds.size.width {
                return bounds.left() + (bounds.size.width - line_w) * 0.5;
            }
        }
        bounds.left() - self.scroll_offset_x
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        utf16_offset_to_utf8(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        utf8_offset_to_utf16(&self.content, offset)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let a = self.offset_from_utf16(range_utf16.start);
        let b = self.offset_from_utf16(range_utf16.end);
        a.min(b)..a.max(b)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let a = self.offset_to_utf16(range.start);
        let b = self.offset_to_utf16(range.end);
        a.min(b)..a.max(b)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        if self.is_password {
            let masked_count = self.content[range].chars().count();
            Some("•".repeat(masked_count))
        } else {
            Some(self.content[range].to_string())
        }
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw_range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let start = raw_range.start.min(raw_range.end).min(self.content.len());
        let end = raw_range.start.max(raw_range.end).min(self.content.len());
        let start = if self.content.is_char_boundary(start) {
            start
        } else {
            0
        };
        let end = if self.content.is_char_boundary(end) {
            end
        } else {
            self.content.len()
        };
        let range = start.min(end)..start.max(end);

        let clean_insert = new_text.replace(['\r', '\n'], "");
        self.content = format!(
            "{}{}{}",
            &self.content[..range.start],
            clean_insert,
            &self.content[range.end..]
        );
        let cursor = range.start + clean_insert.len();
        self.selected_range = cursor..cursor;
        self.marked_range = None;
        self.selection_reversed = false;
        cx.emit(TextInputEvent::Change(self.content.clone()));
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw_range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let start = raw_range.start.min(raw_range.end).min(self.content.len());
        let end = raw_range.start.max(raw_range.end).min(self.content.len());
        let start = if self.content.is_char_boundary(start) {
            start
        } else {
            0
        };
        let end = if self.content.is_char_boundary(end) {
            end
        } else {
            self.content.len()
        };
        let range = start.min(end)..start.max(end);

        let clean_insert = new_text.replace(['\r', '\n'], "");
        self.content = format!(
            "{}{}{}",
            &self.content[..range.start],
            clean_insert,
            &self.content[range.end..]
        );
        if !clean_insert.is_empty() {
            self.marked_range = Some(range.start..range.start + clean_insert.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| {
                let rel_a = utf16_offset_to_utf8(&clean_insert, r.start);
                let rel_b = utf16_offset_to_utf8(&clean_insert, r.end);
                let s = (range.start + rel_a.min(rel_b)).min(self.content.len());
                let e = (range.start + rel_a.max(rel_b)).min(self.content.len());
                s.min(e)..s.max(e)
            })
            .unwrap_or_else(|| {
                let end = range.start + clean_insert.len();
                end..end
            });
        cx.emit(TextInputEvent::Change(self.content.clone()));
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let d_start =
            content_offset_to_display_offset(&self.content, range.start, self.is_password);
        let d_end = content_offset_to_display_offset(&self.content, range.end, self.is_password);
        let origin_x = self.text_origin_x(&bounds, line);
        let start_x = line.x_for_index(d_start);
        let end_x = line.x_for_index(d_end);
        Some(Bounds::from_corners(
            point(origin_x + start_x, bounds.top()),
            point(origin_x + end_x, bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line = self.last_layout.as_ref()?;
        let bounds = self.last_bounds.as_ref()?;
        let origin_x = self.text_origin_x(bounds, line);
        let rel_x = point.x - origin_x;
        let display_idx = line.closest_index_for_x(rel_x);
        let content_idx =
            display_offset_to_content_offset(&self.content, display_idx, self.is_password);
        Some(self.offset_to_utf16(content_idx))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = ElementId::Name(format!("text-input-{:?}", cx.entity_id()).into());
        div()
            .id(id)
            .flex()
            .items_center()
            .w_full()
            .h_full()
            .overflow_hidden()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::move_word_left))
            .on_action(cx.listener(Self::move_word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::clear_field))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::tab_next))
            .on_action(cx.listener(Self::tab_prev))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextInputCanvas {
                entity: cx.entity().clone(),
            })
    }
}

struct TextInputCanvas {
    entity: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl IntoElement for TextInputCanvas {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextInputCanvas {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let line_height = self.entity.read(cx).text_size * 1.45;
        style.size.height = line_height.into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.entity.read(cx);
        let is_empty = input.content.is_empty();
        let is_focused = input.focus_handle.is_focused(window);
        let display_text: SharedString = if is_empty {
            input.placeholder.clone()
        } else if input.is_password {
            build_masked_text(&input.content).into()
        } else {
            input.content.clone().into()
        };

        let text_color = if is_empty {
            theme::colors::text_subtle()
        } else {
            theme::colors::text_primary()
        };

        let mut text_style = window.text_style();
        text_style.font_family = if input.monospace {
            theme::FONT_MONO.into()
        } else {
            theme::interface_font().into()
        };
        text_style.font_size = input.text_size.into();

        let run = TextRun {
            len: display_text.len(),
            font: text_style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let font_size = input.text_size;
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &[run], None);

        let content_cursor = input.cursor_offset();
        let d_cursor = if is_empty {
            0
        } else {
            content_offset_to_display_offset(&input.content, content_cursor, input.is_password)
        };
        let d_sel_start = if is_empty {
            0
        } else {
            content_offset_to_display_offset(
                &input.content,
                input.selected_range.start,
                input.is_password,
            )
        };
        let d_sel_end = if is_empty {
            0
        } else {
            content_offset_to_display_offset(
                &input.content,
                input.selected_range.end,
                input.is_password,
            )
        };

        let cursor_pos_in_line = line.x_for_index(d_cursor);
        let mut next_scroll = input.scroll_offset_x;
        let view_w = bounds.size.width;
        if input.centered && line.width < view_w {
            next_scroll = px(0.);
        } else if view_w > px(4.) {
            if cursor_pos_in_line - next_scroll > view_w - px(4.) {
                next_scroll = cursor_pos_in_line - (view_w - px(6.));
            } else if cursor_pos_in_line < next_scroll {
                next_scroll = (cursor_pos_in_line - px(6.)).max(px(0.));
            }
            let max_scroll = (line.width - view_w + px(8.)).max(px(0.));
            if next_scroll > max_scroll {
                next_scroll = max_scroll;
            }
        }

        let origin_x = if input.centered && is_empty {
            bounds.left() + ((view_w - line.width) * 0.5).max(px(0.))
        } else if input.centered && line.width < view_w {
            bounds.left() + (view_w - line.width) * 0.5
        } else {
            bounds.left() - next_scroll
        };

        let (selection, cursor) = if is_focused && input.selected_range.is_empty() {
            let cx_pos = if is_empty && input.centered && !input.placeholder.is_empty() {
                // Sit just before the centred placeholder instead of striking through it.
                (origin_x - px(3.)).max(bounds.left())
            } else if is_empty && input.centered {
                bounds.left() + view_w * 0.5
            } else if is_empty {
                bounds.left()
            } else {
                origin_x + cursor_pos_in_line
            };
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(cx_pos, bounds.top() + px(2.)),
                        size(px(2.), (bounds.size.height - px(4.)).max(px(12.))),
                    ),
                    theme::colors::emerald_light(),
                )),
            )
        } else if is_focused && !is_empty && d_sel_end > d_sel_start {
            let sx = origin_x + line.x_for_index(d_sel_start);
            let ex = origin_x + line.x_for_index(d_sel_end);
            (
                Some(fill(
                    Bounds::from_corners(point(sx, bounds.top()), point(ex, bounds.bottom())),
                    theme::colors::input_selection(),
                )),
                None,
            )
        } else {
            (None, None)
        };

        self.entity.update(cx, |this, _| {
            this.scroll_offset_x = next_scroll;
        });

        PrepaintState {
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.entity.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.entity.clone()),
            cx,
        );

        if let Some(sel) = prepaint.selection.take() {
            window.paint_quad(sel);
        }

        let Some(line) = prepaint.line.take() else {
            return;
        };

        let (is_empty, origin_x, line_height, is_focused) = {
            let input = self.entity.read(cx);
            let is_empty = input.content.is_empty();
            let origin_x = if input.centered && line.width < bounds.size.width {
                bounds.left() + (bounds.size.width - line.width) * 0.5
            } else {
                bounds.left() - input.scroll_offset_x
            };
            let line_height = input.text_size * 1.45;
            let is_focused = focus_handle.is_focused(window);
            (is_empty, origin_x, line_height, is_focused)
        };
        let line_origin = point(origin_x, bounds.top());

        let _ = line.paint(line_origin, line_height, window, cx);

        if let Some(cursor) = prepaint.cursor.take()
            && (!is_empty || is_focused)
        {
            window.paint_quad(cursor);
        }

        self.entity.update(cx, |this, _| {
            this.last_layout = Some(line);
            this.last_bounds = Some(bounds);
        });
    }
}

pub fn build_masked_text(content: &str) -> String {
    let count = content.graphemes(true).count();
    "•".repeat(count)
}

pub fn content_offset_to_display_offset(
    content: &str,
    content_offset: usize,
    is_password: bool,
) -> usize {
    let mut clamped = content_offset.min(content.len());
    // Never slice inside a multi-byte character (a stale offset after an edit would panic).
    while clamped > 0 && !content.is_char_boundary(clamped) {
        clamped -= 1;
    }
    if !is_password {
        return clamped;
    }
    let prefix = &content[..clamped];
    prefix.graphemes(true).count() * '•'.len_utf8()
}

pub fn display_offset_to_content_offset(
    content: &str,
    display_offset: usize,
    is_password: bool,
) -> usize {
    if !is_password {
        let mut idx = display_offset.min(content.len());
        while idx > 0 && !content.is_char_boundary(idx) {
            idx -= 1;
        }
        return idx;
    }
    let bullet_len = '•'.len_utf8();
    let target_grapheme_idx = display_offset / bullet_len;
    content
        .grapheme_indices(true)
        .nth(target_grapheme_idx)
        .map(|(idx, _)| idx)
        .unwrap_or(content.len())
}

pub fn utf16_offset_to_utf8(content: &str, utf16_offset: usize) -> usize {
    let mut utf8_count = 0;
    let mut utf16_count = 0;
    for ch in content.chars() {
        if utf16_count >= utf16_offset {
            break;
        }
        utf16_count += ch.len_utf16();
        utf8_count += ch.len_utf8();
    }
    utf8_count.min(content.len())
}

pub fn utf8_offset_to_utf16(content: &str, utf8_offset: usize) -> usize {
    let clamped = utf8_offset.min(content.len());
    let mut utf16_count = 0;
    for (idx, ch) in content.char_indices() {
        if idx >= clamped {
            break;
        }
        utf16_count += ch.len_utf16();
    }
    utf16_count
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

pub fn previous_word_boundary(content: &str, offset: usize) -> usize {
    let mut idx = offset.min(content.len());
    while idx > 0 && !content.is_char_boundary(idx) {
        idx -= 1;
    }
    let prefix = &content[..idx];
    let mut iter = prefix.char_indices().rev().peekable();
    // Skip any whitespace immediately left of the cursor
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            iter.next();
        } else {
            break;
        }
    }
    let Some((last_idx, first_non_ws)) = iter.next() else {
        return 0;
    };
    let word_class = is_word_char(first_non_ws);
    let mut boundary = last_idx;
    for (ci, ch) in iter {
        if is_word_char(ch) != word_class || ch.is_whitespace() {
            break;
        }
        boundary = ci;
    }
    boundary
}

pub fn next_word_boundary(content: &str, offset: usize) -> usize {
    let mut idx = offset.min(content.len());
    while idx < content.len() && !content.is_char_boundary(idx) {
        idx += 1;
    }
    let suffix = &content[idx..];
    let mut iter = suffix.char_indices().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            iter.next();
        } else {
            break;
        }
    }
    let Some(&(_, first_non_ws)) = iter.peek() else {
        return content.len();
    };
    let word_class = is_word_char(first_non_ws);
    for (ci, ch) in iter {
        if is_word_char(ch) != word_class || ch.is_whitespace() {
            return idx + ci;
        }
    }
    content.len()
}

pub fn word_range_at(content: &str, offset: usize) -> Range<usize> {
    if content.is_empty() {
        return 0..0;
    }
    let idx = offset.min(content.len());
    let anchor_idx = if idx < content.len() {
        idx
    } else {
        content
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    };
    let mut ch_at = content[anchor_idx..].chars().next().unwrap_or(' ');
    let mut start = anchor_idx;
    if ch_at.is_whitespace()
        && anchor_idx > 0
        && let Some((prev_i, prev_ch)) = content[..anchor_idx].char_indices().next_back()
        && !prev_ch.is_whitespace()
    {
        start = prev_i;
        ch_at = prev_ch;
    }
    if ch_at.is_whitespace() {
        while start > 0 {
            let Some((pi, pch)) = content[..start].char_indices().next_back() else {
                break;
            };
            if !pch.is_whitespace() {
                break;
            }
            start = pi;
        }
        let mut end = start;
        for (ci, ch) in content[start..].char_indices() {
            if !ch.is_whitespace() {
                break;
            }
            end = start + ci + ch.len_utf8();
        }
        return start..end;
    }

    let word_class = is_word_char(ch_at);
    while start > 0 {
        let Some((pi, pch)) = content[..start].char_indices().next_back() else {
            break;
        };
        if pch.is_whitespace() || is_word_char(pch) != word_class {
            break;
        }
        start = pi;
    }
    let mut end = start;
    for (ci, ch) in content[start..].char_indices() {
        if ch.is_whitespace() || is_word_char(ch) != word_class {
            break;
        }
        end = start + ci + ch.len_utf8();
    }
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_offset_never_splits_a_multibyte_char() {
        let s = "aé🎬b"; // 'é' = 2 bytes, '🎬' = 4 bytes
        for off in 0..=s.len() + 2 {
            let masked = content_offset_to_display_offset(s, off, true);
            assert_eq!(masked % '•'.len_utf8(), 0);
            let plain = content_offset_to_display_offset(s, off, false);
            assert!(s.is_char_boundary(plain), "offset {off} -> {plain}");
        }
        assert_eq!(content_offset_to_display_offset(s, 2, true), '•'.len_utf8());
    }

    #[test]
    fn utf16_roundtrip_ascii_and_unicode() {
        let text = "Aé🎬Z";
        for (byte_idx, _) in text.char_indices() {
            let u16_pos = utf8_offset_to_utf16(text, byte_idx);
            let roundtrip = utf16_offset_to_utf8(text, u16_pos);
            assert_eq!(roundtrip, byte_idx);
        }
        assert_eq!(
            utf16_offset_to_utf8(text, utf8_offset_to_utf16(text, text.len())),
            text.len()
        );
    }

    #[test]
    fn password_mask_mapping_matches_grapheme_offsets() {
        let secret = "p@ssword123";
        let masked = build_masked_text(secret);
        assert_eq!(masked, "•••••••••••");
        assert_eq!(
            content_offset_to_display_offset(secret, 4, true),
            4 * '•'.len_utf8()
        );
        assert_eq!(
            display_offset_to_content_offset(secret, 4 * '•'.len_utf8(), true),
            4
        );
        assert_eq!(
            display_offset_to_content_offset(secret, masked.len(), true),
            secret.len()
        );
    }

    #[test]
    fn word_boundaries_and_double_click_range() {
        let sample = "http://192.168.1.50:8096 hello_world";
        assert_eq!(previous_word_boundary(sample, sample.len()), 25);
        assert_eq!(previous_word_boundary(sample, 25), 20);
        assert_eq!(next_word_boundary(sample, 0), 4);
        assert_eq!(next_word_boundary(sample, 4), 7);
        assert_eq!(word_range_at(sample, 27), 25..36);
        assert_eq!(&sample[word_range_at(sample, 1)], "http");
    }
}
