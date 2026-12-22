use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, Div, ScrollHandle, SharedString, Stateful, Window, point, prelude::*, px};

#[derive(Debug, Clone)]
struct TransitionEntry {
    current: f32,
    start: f32,
    target: f32,
    started_at: Instant,
    duration_ms: u64,
    /// Read through `is_hover_animated`, so `begin_frame` drops it once a frame stops reading it.
    hover: bool,
    /// The frame that last read it.
    seen: u64,
}

#[derive(Default)]
struct TransitionStore {
    entries: HashMap<String, TransitionEntry>,
    ticker_active: bool,
    /// Counts main-window frames; see `begin_frame`.
    frame: u64,
}

static STORE: LazyLock<Mutex<TransitionStore>> =
    LazyLock::new(|| Mutex::new(TransitionStore::default()));

fn ease_out_quint(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u * u * u
}

pub fn get_or_init(key: &str, default_value: f32) -> f32 {
    read(key, default_value, false)
}

fn read(key: &str, default_value: f32, hover: bool) -> f32 {
    let mut store = STORE.lock().unwrap();
    let frame = store.frame;
    if let Some(entry) = store.entries.get_mut(key) {
        entry.seen = frame;
        entry.hover |= hover;
        if (entry.current - entry.target).abs() > 0.001 {
            let elapsed = entry.started_at.elapsed().as_secs_f32() * 1000.0;
            let raw_t = if entry.duration_ms == 0 {
                1.0
            } else {
                (elapsed / entry.duration_ms as f32).clamp(0.0, 1.0)
            };
            let eased = ease_out_quint(raw_t);
            entry.current = entry.start + (entry.target - entry.start) * eased;
            if raw_t >= 1.0 {
                entry.current = entry.target;
            }
        }
        entry.current
    } else {
        store.entries.insert(
            key.to_string(),
            TransitionEntry {
                current: default_value,
                start: default_value,
                target: default_value,
                started_at: Instant::now(),
                duration_ms: 0,
                hover,
                seen: frame,
            },
        );
        default_value
    }
}

pub fn set_target(key: &str, target: f32, duration_ms: u64, window: &mut Window, cx: &App) {
    let mut need_spawn = false;
    {
        let mut store = STORE.lock().unwrap();
        let frame = store.frame;
        let now = Instant::now();
        let cur = if let Some(entry) = store.entries.get_mut(key) {
            if (entry.target - target).abs() < 0.001 {
                return;
            }
            let elapsed = entry.started_at.elapsed().as_secs_f32() * 1000.0;
            let raw_t = if entry.duration_ms == 0 {
                1.0
            } else {
                (elapsed / entry.duration_ms as f32).clamp(0.0, 1.0)
            };
            entry.current = entry.start + (entry.target - entry.start) * ease_out_quint(raw_t);
            entry.start = entry.current;
            entry.target = target;
            entry.started_at = now;
            entry.duration_ms = duration_ms;
            entry.current
        } else {
            let start = target;
            store.entries.insert(
                key.to_string(),
                TransitionEntry {
                    current: start,
                    start,
                    target,
                    started_at: now,
                    duration_ms,
                    hover: false,
                    seen: frame,
                },
            );
            start
        };

        if (cur - target).abs() > 0.001 && !store.ticker_active {
            store.ticker_active = true;
            need_spawn = true;
        }
    }

    if need_spawn {
        window
            .spawn(cx, async move |cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(8))
                        .await;

                    let any_active = {
                        let mut store = STORE.lock().unwrap();
                        let mut moving = false;
                        for entry in store.entries.values_mut() {
                            if (entry.current - entry.target).abs() > 0.001 {
                                let elapsed = entry.started_at.elapsed().as_secs_f32() * 1000.0;
                                let raw_t = if entry.duration_ms == 0 {
                                    1.0
                                } else {
                                    (elapsed / entry.duration_ms as f32).clamp(0.0, 1.0)
                                };
                                entry.current = entry.start
                                    + (entry.target - entry.start) * ease_out_quint(raw_t);
                                if raw_t >= 1.0 {
                                    entry.current = entry.target;
                                } else {
                                    moving = true;
                                }
                            }
                        }
                        if !moving {
                            store
                                .entries
                                .retain(|_, e| e.target > 0.001 || e.current > 0.001);
                            store.ticker_active = false;
                        }
                        moving
                    };

                    let updated = cx.update(|window, _| {
                        window.refresh();
                    });
                    if updated.is_err() || !any_active {
                        if !any_active {
                            STORE.lock().unwrap().ticker_active = false;
                        }
                        break;
                    }
                }
            })
            .detach();
    }
}

pub fn is_hover_animated(key: &str) -> f32 {
    read(key, 0.0, true)
}

/// Call once at the start of each main-window frame. GPUI tells an element its hover ended only
/// while the element is built, so a hovered card or button that stops being built (scrolled out of
/// a virtualized grid, strip or Home section, or under the player) would keep its hover look when
/// it comes back. GPUI forgets that element's hover state then too, so forget ours: drop the hover
/// entries the last frame did not read. Every reader of `is_hover_animated` renders in the main
/// window (the picture-in-picture window uses none), so the last frame read every one still shown.
pub fn begin_frame() {
    let mut store = STORE.lock().unwrap();
    let frame = store.frame;
    store.entries.retain(|_, e| !e.hover || e.seen == frame);
    store.frame = frame.wrapping_add(1);
}

#[derive(Debug, Clone)]
struct HorizontalScrollAnim {
    target: f32,
    started_at: Instant,
    duration_ms: u64,
    generation: u64,
}

static HSCROLL_STORE: LazyLock<Mutex<HashMap<String, HorizontalScrollAnim>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Pure target calculation for horizontal smooth scroll animations.
/// Accumulates `delta_x` onto any active in-flight target and clamps cleanly to `[0.0, max_scroll]`.
pub fn compute_horizontal_scroll_target(
    cur_pos: f32,
    active_target: Option<f32>,
    delta_x: f32,
    max_scroll: f32,
) -> Option<f32> {
    let max_scroll = max_scroll.max(0.0);
    if max_scroll <= 1.0 {
        return None;
    }
    let clamped_cur = cur_pos.clamp(0.0, max_scroll);
    let base = active_target.unwrap_or(clamped_cur).clamp(0.0, max_scroll);
    let next = (base + delta_x).clamp(0.0, max_scroll);
    if (next - clamped_cur).abs() < 1.0 {
        return None;
    }
    Some(next)
}

fn horizontal_delta(x: f32, y: f32, shift: bool) -> f32 {
    if x.abs() > y.abs() {
        x
    } else if shift {
        // Some platforms already translate Shift+wheel to an X delta.
        y
    } else {
        0.0
    }
}

/// GPUI's built-in X scroller applies even the tiny X component of a vertical
/// swipe. Track the clipped row ourselves so only intentional X gestures move
/// it, and let the page handle vertical gestures over the cards.
pub fn horizontal_strip(
    row: Stateful<Div>,
    handle: &ScrollHandle,
    key: impl Into<SharedString>,
) -> Stateful<Div> {
    let handle = handle.clone();
    let key = key.into();
    row.overflow_hidden()
        .track_scroll(&handle)
        .on_scroll_wheel(move |event, window, cx| {
            let delta = event.delta.pixel_delta(window.line_height());
            let dx = horizontal_delta(delta.x.into(), delta.y.into(), event.modifiers.shift);
            if dx == 0.0 {
                return;
            }
            cx.stop_propagation();
            cancel_horizontal_scroll(key.as_ref());
            let offset = handle.offset();
            let x = (offset.x + px(dx)).clamp(-handle.max_offset().width, px(0.));
            if x != offset.x {
                handle.set_offset(point(x, offset.y));
                window.refresh();
            }
        })
}

/// Immediately cancels any active button-triggered horizontal scroll animation for `key`
/// so manual wheel/trackpad scrolling takes over smoothly without contention.
pub fn cancel_horizontal_scroll(key: &str) {
    let mut store = HSCROLL_STORE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = store.get_mut(key) {
        entry.generation = entry.generation.wrapping_add(1);
        entry.duration_ms = 0;
    }
}

/// Smoothly animates a `ScrollHandle` horizontally by `delta_x` (`+` right, `-` left)
/// using a 120fps `ease_out_quint` curve, accumulating targets across rapid clicks.
pub fn animate_horizontal_scroll(
    key: &str,
    scroll_handle: ScrollHandle,
    delta_x: f32,
    duration_ms: u64,
    window: &mut Window,
    cx: &App,
) {
    let max_scroll = f32::from(scroll_handle.max_offset().width).max(0.0);
    let cur_pos = (-f32::from(scroll_handle.offset().x)).max(0.0);
    let now = Instant::now();

    let (start_pos, target_pos, my_gen) = {
        let mut store = HSCROLL_STORE.lock().unwrap_or_else(|e| e.into_inner());
        let active_target = store.get(key).and_then(|e| {
            let dur = Duration::from_millis(e.duration_ms);
            if e.duration_ms > 0 && e.started_at.elapsed() < dur {
                Some(e.target)
            } else {
                None
            }
        });
        let Some(next_target) =
            compute_horizontal_scroll_target(cur_pos, active_target, delta_x, max_scroll)
        else {
            return;
        };
        let prev_gen = store.get(key).map(|e| e.generation).unwrap_or(0);
        let next_gen = prev_gen.wrapping_add(1);
        store.insert(
            key.to_string(),
            HorizontalScrollAnim {
                target: next_target,
                started_at: now,
                duration_ms: duration_ms.max(16),
                generation: next_gen,
            },
        );
        (cur_pos.clamp(0.0, max_scroll), next_target, next_gen)
    };

    let key_owned = key.to_string();
    let dur_ms = duration_ms.max(16) as f32;

    window
        .spawn(cx, async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;

                let active_check = {
                    let store = HSCROLL_STORE.lock().unwrap_or_else(|e| e.into_inner());
                    store
                        .get(&key_owned)
                        .map(|e| e.generation == my_gen)
                        .unwrap_or(false)
                };
                if !active_check {
                    break;
                }

                let elapsed = now.elapsed().as_secs_f32() * 1000.0;
                let raw_t = (elapsed / dur_ms).clamp(0.0, 1.0);
                let eased = ease_out_quint(raw_t);
                let next_pos = start_pos + (target_pos - start_pos) * eased;
                let cur_y = scroll_handle.offset().y;
                scroll_handle.set_offset(point(px(-next_pos), cur_y));

                if raw_t >= 1.0 {
                    let mut store = HSCROLL_STORE.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(e) = store.get_mut(&key_owned)
                        && e.generation == my_gen
                    {
                        e.duration_ms = 0;
                    }
                    let _ = cx.update(|w, _| w.refresh());
                    break;
                }

                if cx.update(|w, _| w.refresh()).is_err() {
                    break;
                }
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::{
        STORE, begin_frame, compute_horizontal_scroll_target, ease_out_quint, get_or_init,
        horizontal_delta, is_hover_animated,
    };

    #[test]
    fn a_frame_forgets_the_hover_entries_the_last_frame_did_not_read() {
        let has = |key: &str| STORE.lock().unwrap().entries.contains_key(key);
        // One frame reads all three; the next reads only one hover entry.
        is_hover_animated("test-frame-hover-gone");
        is_hover_animated("test-frame-hover-kept");
        get_or_init("test-frame-plain", 0.5);
        begin_frame();
        is_hover_animated("test-frame-hover-kept");
        begin_frame();
        assert!(!has("test-frame-hover-gone"));
        assert!(has("test-frame-hover-kept"));
        // Entries not read for hover (ambient fades, the nav's alpha) are kept.
        assert!(has("test-frame-plain"));
    }

    #[test]
    fn trackpad_drift_passes_vertical_swipes_to_the_page() {
        for (x, y) in [(0., -10.), (0.3, -12.), (-1., 16.), (4., 4.), (0., 0.)] {
            assert_eq!(horizontal_delta(x, y, false), 0.);
        }
        assert_eq!(horizontal_delta(-8., 1., false), -8.);
        assert_eq!(horizontal_delta(8., -2., false), 8.);
        assert_eq!(horizontal_delta(0., -20., true), -20.);
        assert_eq!(horizontal_delta(20., 0., true), 20.);
    }

    #[test]
    fn ease_out_quint_is_monotonic_and_clamped() {
        assert_eq!(ease_out_quint(-0.5), 0.0);
        assert_eq!(ease_out_quint(0.0), 0.0);
        assert!(ease_out_quint(0.25) > 0.7);
        assert!(ease_out_quint(0.5) > ease_out_quint(0.25));
        assert_eq!(ease_out_quint(1.0), 1.0);
        assert_eq!(ease_out_quint(2.0), 1.0);
    }

    #[test]
    fn horizontal_scroll_target_clamps_and_accumulates() {
        // Nothing scrollable
        assert_eq!(
            compute_horizontal_scroll_target(0.0, None, 400.0, 0.0),
            None
        );
        // At start scrolling left -> no-op
        assert_eq!(
            compute_horizontal_scroll_target(0.0, None, -400.0, 1200.0),
            None
        );
        // Normal scroll right
        assert_eq!(
            compute_horizontal_scroll_target(0.0, None, 450.0, 1200.0),
            Some(450.0)
        );
        // Rapid double click mid-flight accumulates from active_target (450 -> 900)
        assert_eq!(
            compute_horizontal_scroll_target(180.0, Some(450.0), 450.0, 1200.0),
            Some(900.0)
        );
        // Near end clamps to max_scroll
        assert_eq!(
            compute_horizontal_scroll_target(900.0, None, 500.0, 1200.0),
            Some(1200.0)
        );
        // Already at end -> no-op
        assert_eq!(
            compute_horizontal_scroll_target(1200.0, None, 400.0, 1200.0),
            None
        );
    }
}
