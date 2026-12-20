//! What the picture-in-picture window needs from the desktop beyond what GPUI offers everywhere:
//! moving it by dragging anywhere on the picture, keeping it above other windows, and keeping its
//! shape to the video's while it is resized.
//!
//! - Windows: the move is the system's own title-bar drag, the shape is kept while `WM_SIZING`
//!   reports each step of a resize (and when Snap or a display change resizes it), and "on top" is
//!   the topmost z-order band. It can't be maximized: its return button goes to the full player.
//! - macOS: the move is the system's window drag, the shape is the content aspect ratio AppKit
//!   keeps from any edge, and "on top" is the floating window level.
//! - Linux: the move is the desktop's interactive move. Wayland has no way for an app to keep a
//!   window on top or keep its shape, and GPUI doesn't expose the X11 window to set those hints, so
//!   there the desktop decides (most offer "Always on Top" in the window menu, Alt+Space).

use std::time::Duration;

use gpui::{App, Window};

/// Content size of a new picture-in-picture window for 16:9 video, in logical pixels. Other
/// shapes get about the same area.
pub const DEFAULT_SIZE: (f64, f64) = (464.0, 261.0);
/// Smallest content size at 16:9; other shapes keep at least this width and height so the controls
/// still fit.
pub const MIN_SIZE: (f64, f64) = (320.0, 180.0);

/// Smallest content size of `aspect` (width / height) that is at least `MIN_SIZE` both ways.
pub fn min_size_for(aspect: f64) -> (f64, f64) {
    let w = MIN_SIZE.0.max(MIN_SIZE.1 * aspect);
    (w, w / aspect)
}

/// Content size for a picture of `aspect` with the area `area`, but no smaller than `min_size_for`.
pub fn size_for(aspect: f64, area: f64) -> (f64, f64) {
    let w = (area * aspect).sqrt().max(min_size_for(aspect).0);
    (w, w / aspect)
}

/// The edge or corner a window is being resized from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizingEdge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl SizingEdge {
    fn moves_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    fn moves_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }
}

/// Reshapes a window rectangle `[left, top, right, bottom]` proposed during a resize from `edge` so
/// its content keeps `aspect`. `frame` is what the window adds around its content (width, height),
/// `start` the content size when the resize began and `min_width` the narrowest content allowed.
///
/// A side edge sets the width and a top or bottom edge the height; a corner follows whichever of
/// the two the pointer has changed more since the resize began. That depends only on where the
/// pointer is, never on the shape this gave the step before, so the corner doesn't flip between
/// the two as it moves. Only the edges being dragged move, plus the bottom (for a side edge) or the
/// right (for a top or bottom edge).
pub fn keep_aspect_while_sizing(
    rect: [i32; 4],
    edge: SizingEdge,
    frame: (i32, i32),
    start: (i32, i32),
    aspect: f64,
    min_width: f64,
) -> [i32; 4] {
    let [mut left, mut top, mut right, mut bottom] = rect;
    let content_w = f64::from(right - left - frame.0);
    let content_h = f64::from(bottom - top - frame.1);
    let width_leads = match edge {
        SizingEdge::Left | SizingEdge::Right => true,
        SizingEdge::Top | SizingEdge::Bottom => false,
        _ => {
            let start_w = f64::from(start.0.max(1));
            let start_h = f64::from(start.1.max(1));
            (content_w - start_w).abs() / start_w >= (content_h - start_h).abs() / start_h
        }
    };
    let mut w = if width_leads {
        content_w
    } else {
        content_h * aspect
    };
    w = w.max(min_width);
    let h = w / aspect;
    let outer_w = w.round() as i32 + frame.0;
    let outer_h = h.round() as i32 + frame.1;
    if edge.moves_left() {
        left = right - outer_w;
    } else {
        right = left + outer_w;
    }
    if edge.moves_top() {
        top = bottom - outer_h;
    } else {
        bottom = top + outer_h;
    }
    [left, top, right, bottom]
}

/// Fits a window rectangle `[left, top, right, bottom]` that the desktop proposes some other way
/// than a resize from an edge (Snap, for one) to `aspect`: the largest content of that shape that
/// fits, but no narrower than `min_width`, centred where the rectangle was.
pub fn fit_aspect(rect: [i32; 4], frame: (i32, i32), aspect: f64, min_width: f64) -> [i32; 4] {
    let [left, top, right, bottom] = rect;
    let content_w = f64::from(right - left - frame.0).max(1.0);
    let content_h = f64::from(bottom - top - frame.1).max(1.0);
    let w = content_w.min(content_h * aspect).max(min_width);
    let outer_w = w.round() as i32 + frame.0;
    let outer_h = (w / aspect).round() as i32 + frame.1;
    let left = left + (right - left - outer_w) / 2;
    let top = top + (bottom - top - outer_h) / 2;
    [left, top, left + outer_w, top + outer_h]
}

/// Starts moving the window with the pointer. Call it from a mouse move while the left button,
/// pressed on the window, is still down.
pub fn begin_move(window: &mut Window, cx: &mut App) {
    imp::begin_move(window, cx);
}

/// Whether `set_on_top` does anything on this desktop.
pub fn can_stay_on_top() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// Keeps the window above other windows, or lets them cover it.
pub fn set_on_top(window: &mut Window, on_top: bool) {
    imp::set_on_top(window, on_top);
}

/// Keeps the window's content at `aspect` (width / height) while it is resized from any edge.
pub fn keep_aspect(window: &mut Window, aspect: f64) {
    imp::keep_aspect(window, aspect);
}

/// Window setup that differs by desktop: on macOS, hides the title bar buttons (the window has its
/// own close and return buttons where they would sit) and lists it in Mission Control; on Windows,
/// stops it being maximized.
pub fn prepare(window: &mut Window) {
    imp::prepare(window);
}

/// The longest time between two clicks that the desktop counts as a double-click.
pub fn double_click_time() -> Duration {
    imp::double_click_time()
}

#[cfg(target_os = "windows")]
mod imp {
    use std::cell::Cell;
    use std::time::Duration;

    use gpui::{App, Window};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, ReleaseCapture};
    use windows::Win32::UI::Shell::{
        DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, HTCAPTION, HWND_NOTOPMOST,
        HWND_TOPMOST, IsIconic, IsZoomed, MINMAXINFO, PostMessageW, SC_MOVE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, WINDOWPOS, WM_ENTERSIZEMOVE,
        WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_NCDESTROY, WM_SIZING, WM_SYSCOMMAND,
        WM_WINDOWPOSCHANGING, WS_MAXIMIZEBOX,
    };

    use super::{SizingEdge, fit_aspect, keep_aspect_while_sizing, min_size_for};

    const SUBCLASS_ID: usize = 0x5049_5021;

    /// What a picture-in-picture window's subclass keeps between messages. Only the window's own
    /// thread touches it, and the subclass frees it when the window is destroyed.
    struct Shape {
        /// Width / height of the content.
        aspect: Cell<f64>,
        /// Content size when the current move or resize began.
        start: Cell<(i32, i32)>,
        /// Inside a resize from an edge, which `WM_SIZING` already shapes.
        sizing: Cell<bool>,
    }

    pub(super) fn hwnd(window: &Window) -> Option<HWND> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(win32) => Some(HWND(win32.hwnd.get() as *mut core::ffi::c_void)),
            _ => None,
        }
    }

    pub(super) fn begin_move(window: &mut Window, _cx: &mut App) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        // Posted, not sent: the move loop then runs after this event is handled, so GPUI keeps
        // drawing the video while the window moves. It is the same drag as the title bar's.
        unsafe {
            let _ = ReleaseCapture();
            let _ = PostMessageW(
                Some(hwnd),
                WM_SYSCOMMAND,
                WPARAM((SC_MOVE | HTCAPTION) as usize),
                LPARAM(0),
            );
        }
    }

    pub(super) fn set_on_top(window: &mut Window, on_top: bool) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) fn keep_aspect(window: &mut Window, aspect: f64) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            let mut data = 0usize;
            if GetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, Some(&mut data)).as_bool()
                && data != 0
            {
                (*(data as *const Shape)).aspect.set(aspect);
                return;
            }
            let shape = Box::into_raw(Box::new(Shape {
                aspect: Cell::new(aspect),
                start: Cell::new((0, 0)),
                sizing: Cell::new(false),
            }));
            if !SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, shape as usize).as_bool()
            {
                drop(Box::from_raw(shape));
            }
        }
    }

    pub(super) fn prepare(window: &mut Window) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        // Win+Up, or dragging it to the top of the screen, would otherwise fill the screen with it
        // in the wrong shape. Its return button is the way to the full player.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_MAXIMIZEBOX.0 as isize));
        }
    }

    pub(super) fn double_click_time() -> Duration {
        Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }))
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        if msg == WM_NCDESTROY {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
                if data != 0 {
                    drop(Box::from_raw(data as *mut Shape));
                }
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
        }
        if data == 0 {
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }
        let shape = unsafe { &*(data as *const Shape) };
        let aspect = shape.aspect.get();
        match msg {
            WM_ENTERSIZEMOVE => {
                shape.sizing.set(false);
                if let Some(client) = client_size(hwnd) {
                    shape.start.set(client);
                }
            }
            WM_EXITSIZEMOVE => shape.sizing.set(false),
            WM_SIZING if aspect > 0.0 && lparam.0 != 0 => {
                if let Some(edge) = edge_from_wmsz(wparam.0) {
                    shape.sizing.set(true);
                    let rect = unsafe { &mut *(lparam.0 as *mut RECT) };
                    reshape(hwnd, edge, aspect, shape.start.get(), rect);
                    return LRESULT(1);
                }
            }
            // GPUI sets the smallest size from the shape the window opened in; keep it to this one.
            WM_GETMINMAXINFO if aspect > 0.0 && lparam.0 != 0 => {
                let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                if let Some((frame, min_width)) = frame_and_min_width(hwnd, aspect) {
                    let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                    info.ptMinTrackSize.x = min_width as i32 + frame.0;
                    info.ptMinTrackSize.y = (min_width / aspect).ceil() as i32 + frame.1;
                }
                return result;
            }
            // Sizes from anything but an edge being dragged: Snap, the app, a display change.
            WM_WINDOWPOSCHANGING if aspect > 0.0 && lparam.0 != 0 && !shape.sizing.get() => {
                let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
                fit(hwnd, aspect, pos);
            }
            _ => {}
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    fn client_size(hwnd: HWND) -> Option<(i32, i32)> {
        let mut client = RECT::default();
        unsafe { GetClientRect(hwnd, &mut client) }.ok()?;
        Some((client.right, client.bottom))
    }

    /// What the window adds around its content, and the narrowest content `aspect` allows, both in
    /// physical pixels.
    fn frame_and_min_width(hwnd: HWND, aspect: f64) -> Option<((i32, i32), f64)> {
        let mut window_rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut window_rect) }.ok()?;
        let (client_w, client_h) = client_size(hwnd)?;
        let frame = (
            (window_rect.right - window_rect.left) - client_w,
            (window_rect.bottom - window_rect.top) - client_h,
        );
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
        Some((frame, (min_size_for(aspect).0 * scale).ceil()))
    }

    fn reshape(hwnd: HWND, edge: SizingEdge, aspect: f64, start: (i32, i32), rect: &mut RECT) {
        let Some((frame, min_width)) = frame_and_min_width(hwnd, aspect) else {
            return;
        };
        // Started some way that WM_ENTERSIZEMOVE didn't announce: measure from here.
        let start = if start.0 > 0 && start.1 > 0 {
            start
        } else {
            client_size(hwnd).unwrap_or((rect.right - rect.left, rect.bottom - rect.top))
        };
        let [left, top, right, bottom] = keep_aspect_while_sizing(
            [rect.left, rect.top, rect.right, rect.bottom],
            edge,
            frame,
            start,
            aspect,
            min_width,
        );
        *rect = RECT {
            left,
            top,
            right,
            bottom,
        };
    }

    fn fit(hwnd: HWND, aspect: f64, pos: &mut WINDOWPOS) {
        if pos.flags.0 & SWP_NOSIZE.0 != 0
            || unsafe { IsIconic(hwnd) }.as_bool()
            || unsafe { IsZoomed(hwnd) }.as_bool()
        {
            return;
        }
        let mut window_rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut window_rect) }.is_err()
            || (pos.cx, pos.cy)
                == (
                    window_rect.right - window_rect.left,
                    window_rect.bottom - window_rect.top,
                )
        {
            return;
        }
        let Some((frame, min_width)) = frame_and_min_width(hwnd, aspect) else {
            return;
        };
        let [left, top, right, bottom] = fit_aspect(
            [pos.x, pos.y, pos.x + pos.cx, pos.y + pos.cy],
            frame,
            aspect,
            min_width,
        );
        if pos.flags.0 & SWP_NOMOVE.0 == 0 {
            pos.x = left;
            pos.y = top;
        }
        pos.cx = right - left;
        pos.cy = bottom - top;
    }

    fn edge_from_wmsz(wmsz: usize) -> Option<SizingEdge> {
        // WMSZ_LEFT .. WMSZ_BOTTOMRIGHT
        Some(match wmsz {
            1 => SizingEdge::Left,
            2 => SizingEdge::Right,
            3 => SizingEdge::Top,
            4 => SizingEdge::TopLeft,
            5 => SizingEdge::TopRight,
            6 => SizingEdge::Bottom,
            7 => SizingEdge::BottomLeft,
            8 => SizingEdge::BottomRight,
            _ => return None,
        })
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
mod imp {
    use std::time::Duration;

    use cocoa::appkit::{NSWindow, NSWindowCollectionBehavior};
    use cocoa::base::{NO, YES, id, nil};
    use cocoa::foundation::{NSInteger, NSPoint, NSSize, NSUInteger};
    use gpui::{App, Window};
    use objc::{class, msg_send, sel, sel_impl};

    use super::min_size_for;

    /// NSNormalWindowLevel and NSFloatingWindowLevel.
    const NORMAL_LEVEL: i64 = 0;
    const FLOATING_LEVEL: i64 = 3;

    /// NSEventTypeLeftMouseDown, NSEventTypeLeftMouseUp and NSEventTypeLeftMouseDragged.
    const LEFT_MOUSE_DOWN: NSUInteger = 1;
    const LEFT_MOUSE_UP: NSUInteger = 2;
    const LEFT_MOUSE_DRAGGED: NSUInteger = 6;

    pub(super) fn ns_window(window: &Window) -> Option<id> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::AppKit(appkit) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let ns_view = appkit.ns_view.as_ptr() as id;
        let ns_window: id = unsafe { msg_send![ns_view, window] };
        (ns_window != nil).then_some(ns_window)
    }

    pub(super) fn begin_move(window: &mut Window, cx: &mut App) {
        let Some(ns_window) = ns_window(window) else {
            return;
        };
        let (event, ns_window) = unsafe {
            let app: id = msg_send![class!(NSApplication), sharedApplication];
            let event: id = msg_send![app, currentEvent];
            if event == nil {
                return;
            }
            // Only a real press or drag of the left button can start the system's drag.
            let kind: NSUInteger = msg_send![event, type];
            if kind != LEFT_MOUSE_DOWN && kind != LEFT_MOUSE_DRAGGED {
                return;
            }
            let event: id = msg_send![event, retain];
            let ns_window: id = msg_send![ns_window, retain];
            (event, ns_window)
        };
        // Started once this event is handled, so nothing of the app is busy while the window
        // server moves the window.
        cx.spawn(async move |_| unsafe {
            let _: () = msg_send![ns_window, performWindowDragWithEvent: event];
            // The window server keeps the button's release once it moves the window, and GPUI,
            // not seeing the button come up, would keep repeating the last move with it held.
            post_left_mouse_up(ns_window);
            let _: () = msg_send![event, release];
            let _: () = msg_send![ns_window, release];
        })
        .detach();
    }

    /// Queues a release of the left button at the pointer, for `ns_window`.
    unsafe fn post_left_mouse_up(ns_window: id) {
        unsafe {
            let location: NSPoint = msg_send![ns_window, mouseLocationOutsideOfEventStream];
            let number: NSInteger = msg_send![ns_window, windowNumber];
            let info: id = msg_send![class!(NSProcessInfo), processInfo];
            let now: f64 = msg_send![info, systemUptime];
            let no_modifiers: NSUInteger = 0;
            let event_number: NSInteger = 0;
            let clicks: NSInteger = 1;
            let pressure: f32 = 0.0;
            let up: id = msg_send![class!(NSEvent),
                mouseEventWithType: LEFT_MOUSE_UP
                location: location
                modifierFlags: no_modifiers
                timestamp: now
                windowNumber: number
                context: nil
                eventNumber: event_number
                clickCount: clicks
                pressure: pressure];
            if up != nil {
                let app: id = msg_send![class!(NSApplication), sharedApplication];
                let _: () = msg_send![app, postEvent: up atStart: NO];
            }
        }
    }

    pub(super) fn set_on_top(window: &mut Window, on_top: bool) {
        let Some(ns_window) = ns_window(window) else {
            return;
        };
        unsafe {
            NSWindow::setLevel_(
                ns_window,
                if on_top { FLOATING_LEVEL } else { NORMAL_LEVEL },
            );
            // Windows above the normal level are left out of Mission Control unless they say they
            // take part. On top, it follows the user to every desktop (Space) and can sit beside a
            // fullscreen window, as the system's picture-in-picture does (issue #6).
            let mut behavior = NSWindowCollectionBehavior::NSWindowCollectionBehaviorManaged
                | NSWindowCollectionBehavior::NSWindowCollectionBehaviorFullScreenAuxiliary;
            if on_top {
                behavior |= NSWindowCollectionBehavior::NSWindowCollectionBehaviorCanJoinAllSpaces;
            }
            NSWindow::setCollectionBehavior_(ns_window, behavior);
        }
    }

    pub(super) fn keep_aspect(window: &mut Window, aspect: f64) {
        let Some(ns_window) = ns_window(window) else {
            return;
        };
        let (min_w, min_h) = min_size_for(aspect);
        unsafe {
            NSWindow::setContentMinSize_(ns_window, NSSize::new(min_w, min_h));
            NSWindow::setContentAspectRatio_(ns_window, NSSize::new(aspect * 1000.0, 1000.0));
        }
    }

    pub(super) fn prepare(window: &mut Window) {
        let Some(ns_window) = ns_window(window) else {
            return;
        };
        unsafe {
            // Close, minimize and zoom: 0, 1 and 2.
            for kind in 0u64..3 {
                let button: id = msg_send![ns_window, standardWindowButton: kind];
                if button != nil {
                    let _: () = msg_send![button, setHidden: YES];
                }
            }
        }
    }

    pub(super) fn double_click_time() -> Duration {
        let secs: f64 = unsafe { msg_send![class!(NSEvent), doubleClickInterval] };
        Duration::from_secs_f64(if secs.is_finite() && secs > 0.0 {
            secs
        } else {
            0.5
        })
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use std::time::Duration;

    use gpui::{App, Window};

    pub(super) fn begin_move(window: &mut Window, _cx: &mut App) {
        window.start_window_move();
    }

    pub(super) fn set_on_top(_window: &mut Window, _on_top: bool) {}

    pub(super) fn keep_aspect(_window: &mut Window, _aspect: f64) {}

    pub(super) fn prepare(_window: &mut Window) {}

    pub(super) fn double_click_time() -> Duration {
        Duration::from_millis(500)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f64 = 16.0 / 9.0;

    fn content(rect: [i32; 4], frame: (i32, i32)) -> (i32, i32) {
        (rect[2] - rect[0] - frame.0, rect[3] - rect[1] - frame.1)
    }

    #[test]
    fn min_size_keeps_room_for_the_controls_in_any_shape() {
        assert_eq!(min_size_for(WIDE), (320.0, 180.0));
        // Scope: the height is the limit, so it is wider.
        let (w, h) = min_size_for(2.4);
        assert_eq!((w.round(), h.round()), (432.0, 180.0));
        // 4:3 and portrait: the width is the limit, so it is taller.
        assert_eq!(min_size_for(4.0 / 3.0), (320.0, 240.0));
        let (w, h) = min_size_for(9.0 / 16.0);
        assert_eq!((w, h.round()), (320.0, 569.0));
    }

    #[test]
    fn new_windows_keep_the_default_area_in_the_video_shape() {
        let area = DEFAULT_SIZE.0 * DEFAULT_SIZE.1;
        let (w, h) = size_for(WIDE, area);
        assert!(
            (w - 464.0).abs() < 0.5 && (h - 261.0).abs() < 0.5,
            "{w}x{h}"
        );
        let (w, h) = size_for(2.4, area);
        assert!((w * h - area).abs() < 1.0 && (w / h - 2.4).abs() < 1e-9);
        // Too small at that area for a portrait picture: the minimum wins.
        assert_eq!(size_for(9.0 / 16.0, area).0, 320.0);
    }

    #[test]
    fn side_edges_set_the_width_and_move_the_bottom() {
        let frame = (16, 8);
        // Dragging the right edge from 480 to 640 wide.
        let r = keep_aspect_while_sizing(
            [100, 100, 756, 378],
            SizingEdge::Right,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!((r[0], r[1], r[2]), (100, 100, 756));
        assert_eq!(content(r, frame), (640, 360));
        // The left edge: the left side stays where it was dragged to.
        let r = keep_aspect_while_sizing(
            [0, 100, 596, 378],
            SizingEdge::Left,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!((r[0], r[1], r[2]), (0, 100, 596));
        assert_eq!(content(r, frame), (580, 326));
    }

    #[test]
    fn top_and_bottom_edges_set_the_height_and_move_the_right() {
        let frame = (16, 8);
        let r = keep_aspect_while_sizing(
            [100, 100, 596, 468],
            SizingEdge::Bottom,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!((r[0], r[1], r[3]), (100, 100, 468));
        assert_eq!(content(r, frame), (640, 360));
        let r = keep_aspect_while_sizing(
            [100, 18, 596, 378],
            SizingEdge::Top,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!((r[0], r[1], r[3]), (100, 18, 378));
        assert_eq!(content(r, frame), (626, 352));
    }

    #[test]
    fn corners_follow_the_dimension_the_pointer_changed_more() {
        let frame = (0, 0);
        // Mostly wider: the width leads, the bottom follows.
        let r = keep_aspect_while_sizing(
            [0, 0, 640, 280],
            SizingEdge::BottomRight,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!(r, [0, 0, 640, 360]);
        // Mostly taller, from the top-left corner: the height leads, the left side follows.
        let r = keep_aspect_while_sizing(
            [400, 0, 880, 540],
            SizingEdge::TopLeft,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!(r, [-80, 0, 880, 540]);
    }

    /// Windows proposes each step of a corner drag from where the pointer is, keeping the shape the
    /// step before gave the window for the edges not being dragged. The corner must keep following
    /// the same dimension as the pointer moves on, not flip because the last step changed the other.
    #[test]
    fn a_corner_drag_follows_the_pointer_without_flipping() {
        let frame = (16, 8);
        let start = (480, 270);
        let mut rect = [100, 100, 100 + 480 + 16, 100 + 270 + 8];
        // The pointer heads right, then down: the width has changed more all along, so it leads
        // at every step, even where the step itself only went down (measured from the step before,
        // that would read as the height shrinking and snap the window narrower).
        for (dx, dy) in [(80, 5), (160, 10), (160, 40), (165, 60), (170, 70)] {
            let proposed = [rect[0], rect[1], 596 + dx, 378 + dy];
            rect = keep_aspect_while_sizing(
                proposed,
                SizingEdge::BottomRight,
                frame,
                start,
                WIDE,
                320.0,
            );
            let (w, h) = content(rect, frame);
            assert_eq!(w, 480 + dx, "step ({dx}, {dy})");
            assert!((f64::from(w) / f64::from(h) - WIDE).abs() < 0.01);
        }
    }

    #[test]
    fn sizing_never_goes_below_the_minimum() {
        let frame = (0, 0);
        let r = keep_aspect_while_sizing(
            [0, 0, 200, 270],
            SizingEdge::Right,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!(r, [0, 0, 320, 180]);
        let r = keep_aspect_while_sizing(
            [0, 300, 480, 400],
            SizingEdge::Top,
            frame,
            (480, 270),
            WIDE,
            320.0,
        );
        assert_eq!(r, [0, 220, 320, 400]);
    }

    #[test]
    fn snapped_sizes_fit_the_shape_inside_and_centred() {
        let frame = (16, 8);
        // The right half of a 1920 x 1040 work area.
        let r = fit_aspect([960, 0, 1920, 1040], frame, WIDE, 320.0);
        assert_eq!(content(r, frame), (944, 531));
        assert_eq!((r[0], r[2]), (960, 1920));
        assert_eq!(r[1], (1040 - (531 + 8)) / 2);
        // A wide strip: the height limits it, centred across.
        let r = fit_aspect([0, 0, 1916, 368], frame, WIDE, 320.0);
        assert_eq!(content(r, frame), (640, 360));
        assert_eq!(r[0], (1916 - 656) / 2);
        // Already the right shape: unchanged.
        let r = fit_aspect([10, 20, 10 + 480 + 16, 20 + 270 + 8], frame, WIDE, 320.0);
        assert_eq!(r, [10, 20, 10 + 480 + 16, 20 + 270 + 8]);
    }
}
