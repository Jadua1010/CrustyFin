//! Keeps the screen (or the computer) awake while media plays.
//!
//! The built-in player renders through libmpv's render API, so mpv has no window of its own and
//! its `stop-screensaver` option does nothing. Each player session holds a [`WakeLockGuard`] and
//! reports what it needs; one background thread turns the strongest request from all sessions
//! into the platform's power request, and drops it once every session is paused, finished or gone.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;

/// What a player session needs from the power manager.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum WakeMode {
    /// Nothing is playing: the display and the computer may sleep as usual.
    #[default]
    Off,
    /// Audio is playing: the computer must stay awake, the display may turn off.
    System,
    /// Video is playing: the display must stay on.
    Display,
}

/// The wake mode for a player in the given state.
pub fn wake_mode_for(
    file_loaded: bool,
    paused: bool,
    finished: bool,
    failed: bool,
    audio_only: bool,
) -> WakeMode {
    if !file_loaded || paused || finished || failed {
        WakeMode::Off
    } else if audio_only {
        WakeMode::System
    } else {
        WakeMode::Display
    }
}

struct Registry {
    next_id: u64,
    modes: HashMap<u64, WakeMode>,
    applied: WakeMode,
    tx: Option<Sender<WakeMode>>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<WakeMode>();
        let spawned = thread::Builder::new()
            .name("crustyfin-wake-lock".into())
            .spawn(move || {
                let mut inhibitor = platform::Inhibitor::default();
                while let Ok(mut mode) = rx.recv() {
                    // Only the latest request matters.
                    while let Ok(next) = rx.try_recv() {
                        mode = next;
                    }
                    inhibitor.apply(mode);
                }
                inhibitor.apply(WakeMode::Off);
            });
        if let Err(e) = &spawned {
            log::warn!(
                "Could not start the wake-lock thread; the screen may sleep during playback: {e}"
            );
        }
        Mutex::new(Registry {
            next_id: 1,
            modes: HashMap::new(),
            applied: WakeMode::Off,
            tx: spawned.ok().map(|_| tx),
        })
    })
}

fn publish(reg: &mut Registry) {
    let wanted = reg.modes.values().copied().max().unwrap_or_default();
    if wanted != reg.applied {
        reg.applied = wanted;
        if let Some(tx) = &reg.tx {
            let _ = tx.send(wanted);
        }
    }
}

/// One player's share of the wake lock. Dropping it withdraws that player's request.
pub struct WakeLockGuard {
    id: u64,
    mode: WakeMode,
}

impl WakeLockGuard {
    pub fn new() -> Self {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let id = reg.next_id;
        reg.next_id += 1;
        Self {
            id,
            mode: WakeMode::Off,
        }
    }

    /// Updates this player's request. Cheap to call on every loop iteration.
    pub fn set(&mut self, mode: WakeMode) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        if mode == WakeMode::Off {
            reg.modes.remove(&self.id);
        } else {
            reg.modes.insert(self.id, mode);
        }
        publish(&mut reg);
    }
}

impl Default for WakeLockGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WakeLockGuard {
    fn drop(&mut self) {
        self.set(WakeMode::Off);
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::WakeMode;
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };

    /// `SetThreadExecutionState` is tied to the calling thread, which is why every request goes
    /// through the one long-lived wake-lock thread.
    #[derive(Default)]
    pub struct Inhibitor {
        current: WakeMode,
    }

    impl Inhibitor {
        pub fn apply(&mut self, mode: WakeMode) {
            if mode == self.current {
                return;
            }
            let flags = match mode {
                WakeMode::Off => ES_CONTINUOUS,
                WakeMode::System => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
                WakeMode::Display => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            };
            let previous = unsafe { SetThreadExecutionState(flags) };
            if previous.0 == 0 {
                log::warn!("SetThreadExecutionState refused {mode:?}");
                return;
            }
            self.current = mode;
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::WakeMode;
    use std::ffi::{CString, c_char, c_void};

    type CFStringRef = *const c_void;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_IOPM_ASSERTION_LEVEL_ON: u32 = 255;
    const K_IO_RETURN_SUCCESS: i32 = 0;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(
            assertion_type: CFStringRef,
            level: u32,
            name: CFStringRef,
            assertion_id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(assertion_id: u32) -> i32;
    }

    fn cf_string(text: &str) -> Option<CFStringRef> {
        let c = CString::new(text).ok()?;
        let s = unsafe {
            CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), K_CF_STRING_ENCODING_UTF8)
        };
        (!s.is_null()).then_some(s)
    }

    #[derive(Default)]
    pub struct Inhibitor {
        current: WakeMode,
        assertion: Option<u32>,
    }

    impl Inhibitor {
        pub fn apply(&mut self, mode: WakeMode) {
            if mode == self.current {
                return;
            }
            if let Some(id) = self.assertion.take() {
                unsafe { IOPMAssertionRelease(id) };
            }
            self.current = WakeMode::Off;
            let (kind, reason) = match mode {
                WakeMode::Off => return,
                WakeMode::System => ("PreventUserIdleSystemSleep", "Jadua Media Client is playing audio"),
                WakeMode::Display => ("PreventUserIdleDisplaySleep", "Jadua Media Client is playing video"),
            };
            let (Some(kind_cf), Some(reason_cf)) = (cf_string(kind), cf_string(reason)) else {
                return;
            };
            let mut id: u32 = 0;
            let rc = unsafe {
                IOPMAssertionCreateWithName(kind_cf, K_IOPM_ASSERTION_LEVEL_ON, reason_cf, &mut id)
            };
            unsafe {
                CFRelease(kind_cf);
                CFRelease(reason_cf);
            }
            if rc == K_IO_RETURN_SUCCESS {
                self.assertion = Some(id);
                self.current = mode;
            } else {
                log::warn!("IOPMAssertionCreateWithName failed ({rc}) for {mode:?}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::WakeMode;
    use std::collections::HashMap;
    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedObjectPath, Value};

    const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    /// `org.freedesktop.portal.Inhibit` flags.
    const INHIBIT_SUSPEND: u32 = 4;
    const INHIBIT_IDLE: u32 = 8;

    enum Held {
        /// A request from the XDG desktop portal (GNOME, KDE and others, X11 or Wayland).
        Portal(OwnedObjectPath),
        /// A cookie from the older `org.freedesktop.ScreenSaver` service.
        ScreenSaver(u32),
    }

    /// Inhibitions last as long as the D-Bus connection that made them, so it is kept open.
    #[derive(Default)]
    pub struct Inhibitor {
        current: WakeMode,
        conn: Option<Connection>,
        held: Option<Held>,
    }

    impl Inhibitor {
        pub fn apply(&mut self, mode: WakeMode) {
            if mode == self.current {
                return;
            }
            self.release();
            self.current = WakeMode::Off;
            if mode == WakeMode::Off {
                return;
            }
            if self.conn.is_none() {
                match Connection::session() {
                    Ok(c) => self.conn = Some(c),
                    Err(e) => {
                        log::warn!(
                            "No D-Bus session bus, so the screen may sleep during playback: {e}"
                        );
                        return;
                    }
                }
            }
            let Some(conn) = self.conn.as_ref() else {
                return;
            };
            let (flags, reason) = match mode {
                WakeMode::System => (INHIBIT_SUSPEND, "Playing audio"),
                _ => (INHIBIT_SUSPEND | INHIBIT_IDLE, "Playing video"),
            };
            match portal_inhibit(conn, flags, reason) {
                Ok(handle) => {
                    self.held = Some(Held::Portal(handle));
                    self.current = mode;
                    return;
                }
                Err(e) => {
                    log::debug!("Portal inhibit failed, trying org.freedesktop.ScreenSaver: {e}")
                }
            }
            // The ScreenSaver service only covers screen blanking, so it is not used for audio.
            if mode == WakeMode::Display {
                match screensaver_inhibit(conn, reason) {
                    Ok(cookie) => {
                        self.held = Some(Held::ScreenSaver(cookie));
                        self.current = mode;
                    }
                    Err(e) => log::warn!("Could not stop the screen from sleeping: {e}"),
                }
            }
        }

        fn release(&mut self) {
            let (Some(conn), Some(held)) = (self.conn.as_ref(), self.held.take()) else {
                return;
            };
            let result = match &held {
                Held::Portal(handle) => conn
                    .call_method(
                        Some(PORTAL_DEST),
                        handle.as_str(),
                        Some("org.freedesktop.portal.Request"),
                        "Close",
                        &(),
                    )
                    .map(|_| ()),
                Held::ScreenSaver(cookie) => conn
                    .call_method(
                        Some("org.freedesktop.ScreenSaver"),
                        "/org/freedesktop/ScreenSaver",
                        Some("org.freedesktop.ScreenSaver"),
                        "UnInhibit",
                        &(*cookie,),
                    )
                    .map(|_| ()),
            };
            if let Err(e) = result {
                // Dropping the connection is the only other way to end an inhibition.
                log::warn!("Releasing the wake lock failed, reconnecting to D-Bus: {e}");
                self.conn = None;
            }
        }
    }

    fn portal_inhibit(
        conn: &Connection,
        flags: u32,
        reason: &str,
    ) -> zbus::Result<OwnedObjectPath> {
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("reason", Value::from(reason));
        let reply = conn.call_method(
            Some(PORTAL_DEST),
            PORTAL_PATH,
            Some("org.freedesktop.portal.Inhibit"),
            "Inhibit",
            &("", flags, options),
        )?;
        reply.body().deserialize::<OwnedObjectPath>()
    }

    fn screensaver_inhibit(conn: &Connection, reason: &str) -> zbus::Result<u32> {
        let reply = conn.call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "Inhibit",
            &("Jadua Media Client", reason),
        )?;
        reply.body().deserialize::<u32>()
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod platform {
    use super::WakeMode;

    #[derive(Default)]
    pub struct Inhibitor;

    impl Inhibitor {
        pub fn apply(&mut self, _mode: WakeMode) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unpaused_loaded_playback_keeps_things_awake() {
        assert_eq!(
            wake_mode_for(true, false, false, false, false),
            WakeMode::Display
        );
        assert_eq!(
            wake_mode_for(true, false, false, false, true),
            WakeMode::System
        );
        assert_eq!(
            wake_mode_for(false, false, false, false, false),
            WakeMode::Off
        );
        assert_eq!(
            wake_mode_for(true, true, false, false, false),
            WakeMode::Off
        );
        assert_eq!(
            wake_mode_for(true, false, true, false, false),
            WakeMode::Off
        );
        assert_eq!(
            wake_mode_for(true, false, false, true, false),
            WakeMode::Off
        );
    }

    #[test]
    fn strongest_request_wins_and_dropping_a_guard_withdraws_it() {
        let mut video = WakeLockGuard::new();
        let mut music = WakeLockGuard::new();
        music.set(WakeMode::System);
        video.set(WakeMode::Display);
        let applied = |r: &Mutex<Registry>| r.lock().unwrap().applied;
        assert_eq!(applied(registry()), WakeMode::Display);
        drop(video);
        assert_eq!(applied(registry()), WakeMode::System);
        music.set(WakeMode::Off);
        assert_eq!(applied(registry()), WakeMode::Off);
    }
}
