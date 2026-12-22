//! A title bar and resize edges for desktops that leave window decorations to the app.
//!
//! GNOME on Wayland draws no title bar, buttons or resize borders for other apps' windows. Windows
//! opened there ask for client-side decorations (see `decorations_to_request`), GPUI then reports
//! them as client-side, and this module draws them. Everywhere else (Windows, macOS, KDE, X11) the
//! desktop draws them, `title_bar_height()` stays zero and nothing here renders.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{
    AnyElement, App, CursorStyle, Decorations, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, ResizeEdge, StatefulInteractiveElement, Styled, Tiling, Window,
    WindowDecorations, div, prelude::FluentBuilder, px,
};

use crate::ui::icons::{IconName, icon};
use crate::ui::theme::colors;

/// Height of the app-drawn title bar, in pixels.
const BAR_HEIGHT: f32 = 36.0;
/// How far into the window the invisible resize edges reach.
const EDGE: f32 = 5.0;
/// Corners are larger than edges so diagonal resizing is easy to grab.
const CORNER: f32 = 12.0;

/// What a title bar button does when clicked.
pub type WindowAction = Rc<dyn Fn(&mut Window, &mut App)>;

static TITLE_BAR_HEIGHT: AtomicU32 = AtomicU32::new(0);

/// How far the pointer must travel with the button held before a press on the title bar becomes
/// a window move.
const DRAG_THRESHOLD: f32 = 4.0;

thread_local! {
    /// Where the last press on the title bar landed, until the pointer moves away far enough to
    /// hand the move to the desktop. Starting the move on the press, or on the first movement,
    /// swallowed double-clicks: on Wayland the desktop takes the pointer for the move, so the app
    /// never saw the button come up, and a mouse or touchpad often reports a tiny movement between
    /// the two clicks.
    static PRESSED_AT: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
}

/// Whether the pointer has gone far enough from the press for a drag rather than a click.
fn past_drag_threshold(pressed_at: Point<Pixels>, now: Point<Pixels>) -> bool {
    let dx = f32::from(now.x - pressed_at.x);
    let dy = f32::from(now.y - pressed_at.y);
    dx * dx + dy * dy > DRAG_THRESHOLD * DRAG_THRESHOLD
}

/// Height the main window's title bar takes at the top: zero when the desktop draws its own.
/// Page layouts reserve it under the top nav; the player keeps its header below it.
pub fn title_bar_height() -> f32 {
    f32::from_bits(TITLE_BAR_HEIGHT.load(Ordering::Relaxed))
}

/// The decorations to ask for in `WindowOptions`. GPUI asks the desktop to draw them unless told
/// otherwise, and on Wayland it goes on reporting server-side decorations even when the compositor
/// has no xdg-decoration protocol to agree with (GNOME's Mutter). Then nothing draws a title bar or
/// resize borders, so on those compositors ask for client-side decorations and draw them here.
/// Compositors with the protocol keep drawing their own unless they ask the app to.
pub fn decorations_to_request() -> Option<WindowDecorations> {
    compositor_leaves_decorations_to_apps().then_some(WindowDecorations::Client)
}

#[cfg(target_os = "linux")]
fn compositor_leaves_decorations_to_apps() -> bool {
    static LEAVES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEAVES.get_or_init(|| {
        // Same choice GPUI makes between its Wayland and X11 backends. X11 window managers draw
        // decorations themselves.
        gpui::guess_compositor() == "Wayland" && wayland_offers_server_decorations() == Some(false)
    })
}

#[cfg(not(target_os = "linux"))]
fn compositor_leaves_decorations_to_apps() -> bool {
    false
}

/// Whether the Wayland compositor advertises `zxdg_decoration_manager_v1`, from a short-lived
/// connection of our own. `None` when it can't be asked, which keeps GPUI's default.
#[cfg(target_os = "linux")]
fn wayland_offers_server_decorations() -> Option<bool> {
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::{Connection, Dispatch, QueueHandle};

    struct Probe;
    impl Dispatch<WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    // A WAYLAND_SOCKET is a single inherited connection; taking it here would leave none for GPUI.
    // main() runs this before GPUI connects, so the variable is still set when there is one.
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return None;
    }
    let conn = Connection::connect_to_env().ok()?;
    let (globals, _queue) = registry_queue_init::<Probe>(&conn).ok()?;
    Some(globals.contents().with_list(|list| {
        list.iter()
            .any(|global| global.interface == "zxdg_decoration_manager_v1")
    }))
}

/// The window's tiling when the app must draw its own decorations.
fn client_side(window: &Window) -> Option<Tiling> {
    // Debug builds can show the app-drawn frame anywhere, to check its layout without GNOME.
    if cfg!(debug_assertions) && std::env::var_os("CRUSTYFIN_FORCE_CSD").is_some() {
        return Some(Tiling::default());
    }
    match window.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    }
}

/// Records, for this frame, whether the main window needs an app-drawn title bar. Call it before
/// computing the frame's layout metrics.
pub fn sync_main_window(window: &Window) {
    let height = if client_side(window).is_some() && !window.is_fullscreen() {
        BAR_HEIGHT
    } else {
        0.0
    };
    TITLE_BAR_HEIGHT.store(height.to_bits(), Ordering::Relaxed);
}

/// How the bar sits on what's behind it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BarSurface {
    /// Over the app's own pages: the top nav behind it provides the background.
    Page,
    /// Over video: light controls on a darkened strip.
    Video,
}

/// The title bar: the app name, a drag area and minimize/maximize/close buttons. `on_close` runs
/// in place of the desktop's close button, so it must finish anything the window owns first.
pub fn title_bar(
    window: &Window,
    surface: BarSurface,
    on_close: WindowAction,
) -> impl IntoElement + use<> {
    let controls = window.window_controls();
    let maximized = window.is_maximized();
    let (fg, fg_strong): (Hsla, Hsla) = match surface {
        BarSurface::Page => (colors::text_muted(), colors::text_primary()),
        BarSurface::Video => (gpui::rgba(0xFFFFFFB3).into(), gpui::rgba(0xFFFFFFFF).into()),
    };

    div()
        .id("csd-title-bar")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(BAR_HEIGHT))
        .flex()
        .items_center()
        .when(surface == BarSurface::Video, |bar| {
            bar.bg(gpui::rgba(0x00000066))
        })
        .child(
            div()
                .id("csd-drag-area")
                .flex_1()
                .h_full()
                .pl(px(14.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(fg)
                .child("Jadua Media player")
                .on_mouse_down(MouseButton::Left, |event, window, cx| {
                    cx.stop_propagation();
                    // The second press of a double-click maximizes or restores at once, without
                    // waiting for the button to come up.
                    if event.click_count == 2 {
                        PRESSED_AT.set(None);
                        window.zoom_window();
                    } else {
                        PRESSED_AT.set((event.click_count == 1).then_some(event.position));
                    }
                })
                .on_mouse_up(MouseButton::Left, |_, _, _| PRESSED_AT.set(None))
                .on_mouse_down_out(|_, _, _| PRESSED_AT.set(None))
                .on_mouse_move(|event, window, _| {
                    let Some(pressed_at) = PRESSED_AT.get() else {
                        return;
                    };
                    if event.pressed_button != Some(MouseButton::Left) {
                        PRESSED_AT.set(None);
                    } else if past_drag_threshold(pressed_at, event.position) {
                        PRESSED_AT.set(None);
                        window.start_window_move();
                    }
                })
                .when(controls.window_menu, |area| {
                    area.on_mouse_down(MouseButton::Right, |event, window, cx| {
                        window.show_window_menu(event.position);
                        cx.stop_propagation();
                    })
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pr(px(10.))
                .when(controls.minimize, |row| {
                    row.child(control_button(
                        "csd-minimize",
                        IconName::WindowMinimize,
                        fg,
                        fg_strong,
                        surface,
                        Rc::new(|window, _| window.minimize_window()),
                    ))
                })
                .when(controls.maximize, |row| {
                    row.child(control_button(
                        "csd-maximize",
                        if maximized {
                            IconName::WindowRestore
                        } else {
                            IconName::WindowMaximize
                        },
                        fg,
                        fg_strong,
                        surface,
                        Rc::new(|window, _| window.zoom_window()),
                    ))
                })
                .child(control_button(
                    "csd-close",
                    IconName::X,
                    fg,
                    fg_strong,
                    surface,
                    on_close,
                )),
        )
}

fn control_button(
    id: &'static str,
    name: IconName,
    fg: Hsla,
    fg_hover: Hsla,
    surface: BarSurface,
    action: WindowAction,
) -> impl IntoElement {
    let hover_bg: Hsla = match surface {
        BarSurface::Page => colors::pill_hover(),
        BarSurface::Video => gpui::rgba(0xFFFFFF2E).into(),
    };
    div()
        .id(id)
        .size(px(24.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .bg(match surface {
            BarSurface::Page => colors::pill_surface(),
            BarSurface::Video => gpui::rgba(0xFFFFFF14).into(),
        })
        .hover(move |s| s.bg(hover_bg))
        .group(id)
        .child(
            div()
                .group_hover(id, move |s| s.text_color(fg_hover))
                .child(icon(name, 13., fg)),
        )
        // The press must not start a window move or reach the page underneath.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            action(window, cx);
        })
}

/// Invisible strips along the window's edges that start a resize. None when the desktop resizes
/// the window itself, or when it is maximized or in fullscreen; tiled edges get none either.
pub fn resize_edges(window: &Window) -> Vec<AnyElement> {
    let Some(tiling) = client_side(window) else {
        return Vec::new();
    };
    if window.is_maximized() || window.is_fullscreen() {
        return Vec::new();
    }
    let (top, bottom, left, right) = (!tiling.top, !tiling.bottom, !tiling.left, !tiling.right);
    let mut edges = Vec::new();
    let mut add =
        |id: &'static str,
         edge: ResizeEdge,
         place: fn(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>| {
            let cursor = match edge {
                ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
                ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
                ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
            };
            edges.push(
                place(div().id(id).absolute())
                    .occlude()
                    .cursor(cursor)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.start_window_resize(edge);
                        cx.stop_propagation();
                    })
                    .into_any_element(),
            );
        };
    if top {
        add("csd-edge-top", ResizeEdge::Top, |d| {
            d.top_0().left(px(CORNER)).right(px(CORNER)).h(px(EDGE))
        });
    }
    if bottom {
        add("csd-edge-bottom", ResizeEdge::Bottom, |d| {
            d.bottom_0().left(px(CORNER)).right(px(CORNER)).h(px(EDGE))
        });
    }
    if left {
        add("csd-edge-left", ResizeEdge::Left, |d| {
            d.left_0().top(px(CORNER)).bottom(px(CORNER)).w(px(EDGE))
        });
    }
    if right {
        add("csd-edge-right", ResizeEdge::Right, |d| {
            d.right_0().top(px(CORNER)).bottom(px(CORNER)).w(px(EDGE))
        });
    }
    if top && left {
        add("csd-corner-tl", ResizeEdge::TopLeft, |d| {
            d.top_0().left_0().size(px(CORNER))
        });
    }
    if top && right {
        add("csd-corner-tr", ResizeEdge::TopRight, |d| {
            d.top_0().right_0().size(px(CORNER))
        });
    }
    if bottom && left {
        add("csd-corner-bl", ResizeEdge::BottomLeft, |d| {
            d.bottom_0().left_0().size(px(CORNER))
        });
    }
    if bottom && right {
        add("csd-corner-br", ResizeEdge::BottomRight, |d| {
            d.bottom_0().right_0().size(px(CORNER))
        });
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    #[test]
    fn a_small_wobble_between_clicks_is_not_a_drag() {
        let pressed = point(px(300.), px(18.));
        assert!(!past_drag_threshold(pressed, pressed));
        assert!(!past_drag_threshold(pressed, point(px(302.), px(19.))));
        assert!(!past_drag_threshold(pressed, point(px(300.), px(22.))));
        assert!(past_drag_threshold(pressed, point(px(305.), px(18.))));
        assert!(past_drag_threshold(pressed, point(px(297.), px(14.))));
    }
}
