//! What the picture-in-picture window needs from the desktop beyond what GPUI offers everywhere:
//! moving it by dragging anywhere on the picture, keeping it above other windows, and keeping its
//! shape to the video's while it is resized.
//!
//! - Windows: the move is the system's own title-bar drag (with snapping), the shape is kept while
//!   `WM_SIZING` reports each step of a resize, and "on top" is the topmost z-order band.
//! - macOS: the move is the system's window drag, the shape is the content aspect ratio AppKit
//!   keeps from any edge, and "on top" is the floating window level.
//! - Linux: the move is the desktop's interactive move. Wayland has no way for an app to keep a
//!   window on top or keep its shape, and GPUI doesn't expose the X11 window to set those hints, so
//!   there the desktop decides (most offer "Always on Top" in the window menu, Alt+Space).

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
/// `current` the content size before this step and `min_width` the narrowest content allowed.
///
/// A side edge sets the width and a top or bottom edge the height; a corner follows whichever of
/// the two the pointer has changed more. Only the edges being dragged move, plus the bottom (for a
/// side edge) or the right (for a top or bottom edge).
pub fn keep_aspect_while_sizing(
    rect: [i32; 4],
    edge: SizingEdge,
    frame: (i32, i32),
    current: (i32, i32),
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
            let cur_w = f64::from(current.0.max(1));
            let cur_h = f64::from(current.1.max(1));
            (content_w - cur_w).abs() / cur_w >= (content_h - cur_h).abs() / cur_h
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
/// own close and return buttons where they would sit) and lists it in Mission Control.
pub fn prepare(window: &mut Window) {
    imp::prepare(window);
}

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui::{App, Window};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, PostMessageW,
        SC_MOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WM_NCDESTROY, WM_SIZING,
        WM_SYSCOMMAND,
    };

    use super::{SizingEdge, keep_aspect_while_sizing, min_size_for};

    const SUBCLASS_ID: usize = 0x5049_5021;

    /// The shape the picture-in-picture window keeps, as `f64` bits; zero for none. There is one
    /// such window at a time.
    static ASPECT_BITS: AtomicU64 = AtomicU64::new(0);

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
        ASPECT_BITS.store(aspect.to_bits(), Ordering::Relaxed);
        // Installing it again with the same procedure and id only updates it.
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0);
        }
    }

    pub(super) fn prepare(_window: &mut Window) {}

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        match msg {
            WM_SIZING => {
                let aspect = f64::from_bits(ASPECT_BITS.load(Ordering::Relaxed));
                if aspect > 0.0
                    && let Some(edge) = edge_from_wmsz(wparam.0)
                    && lparam.0 != 0
                {
                    unsafe { reshape(hwnd, edge, aspect, &mut *(lparam.0 as *mut RECT)) };
                    return LRESULT(1);
                }
            }
            WM_NCDESTROY => unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
                ASPECT_BITS.store(0, Ordering::Relaxed);
            },
            _ => {}
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    unsafe fn reshape(hwnd: HWND, edge: SizingEdge, aspect: f64, rect: &mut RECT) {
        let mut window_rect = RECT::default();
        let mut client_rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut window_rect) }.is_err()
            || unsafe { GetClientRect(hwnd, &mut client_rect) }.is_err()
        {
            return;
        }
        let frame = (
            (window_rect.right - window_rect.left) - client_rect.right,
            (window_rect.bottom - window_rect.top) - client_rect.bottom,
        );
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
        let [left, top, right, bottom] = keep_aspect_while_sizing(
            [rect.left, rect.top, rect.right, rect.bottom],
            edge,
            frame,
            (client_rect.right, client_rect.bottom),
            aspect,
            (min_size_for(aspect).0 * scale).ceil(),
        );
        *rect = RECT {
            left,
            top,
            right,
            bottom,
        };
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
    use cocoa::appkit::{NSWindow, NSWindowCollectionBehavior};
    use cocoa::base::{YES, id, nil};
    use cocoa::foundation::NSSize;
    use gpui::{App, Window};
    use objc::{class, msg_send, sel, sel_impl};

    use super::min_size_for;

    /// NSNormalWindowLevel and NSFloatingWindowLevel.
    const NORMAL_LEVEL: i64 = 0;
    const FLOATING_LEVEL: i64 = 3;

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
            let event: id = msg_send![event, retain];
            let ns_window: id = msg_send![ns_window, retain];
            (event, ns_window)
        };
        // Started once this event is handled, so nothing of the app is busy while the window
        // server moves the window.
        cx.spawn(async move |_| unsafe {
            let _: () = msg_send![ns_window, performWindowDragWithEvent: event];
            let _: () = msg_send![event, release];
            let _: () = msg_send![ns_window, release];
        })
        .detach();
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
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use gpui::{App, Window};

    pub(super) fn begin_move(window: &mut Window, _cx: &mut App) {
        window.start_window_move();
    }

    pub(super) fn set_on_top(_window: &mut Window, _on_top: bool) {}

    pub(super) fn keep_aspect(_window: &mut Window, _aspect: f64) {}

    pub(super) fn prepare(_window: &mut Window) {}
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
}
