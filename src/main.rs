#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod assets;
mod audio;
mod backend;
mod http;
mod i18n;
mod perf;
mod tokio_rt;
mod ui;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, Window, WindowBounds, WindowOptions,
    actions, px, size,
};

use assets::{EmbeddedAssets, load_bundled_fonts};
use http::ReqwestHttpClient;

actions!(
    crusty_global,
    [
        Quit,
        QuickSearch,
        EscapePressed,
        ToggleFullscreen,
        OpenSettings,
        RefreshView,
        GoBack,
        GoForward,
    ]
);

/// Release builds have no console (`windows_subsystem = "windows"`), so without this a panic would
/// vanish without a trace. Append a token-redacted report to `<cache dir>/crash.log`, then defer
/// to the default hook.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let report = format!(
            "[{}] Jadua Media Client {} panic on thread '{}': {}\nBacktrace:\n{}\n",
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            env!("CARGO_PKG_VERSION"),
            thread.name().unwrap_or("<unnamed>"),
            info,
            std::backtrace::Backtrace::force_capture()
        );
        let report = backend::normalizer::redact_secrets_in_text(&report);
        let dir = backend::cache::default_cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("crash.log");
        // Keep the log bounded: start over once it grows past 1 MB.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1024 * 1024) {
            let _ = std::fs::remove_file(&path);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            use std::io::Write as _;
            let _ = f.write_all(report.as_bytes());
        }
        default_hook(info);
    }));
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    install_panic_hook();
    backend::app_updater::cleanup_old_updater_files();
    // Ask the compositor about window decorations before GPUI connects to it: GPUI takes an
    // inherited WAYLAND_SOCKET for itself, and the probe has to see that variable to leave it be.
    let _ = ui::widgets::window_frame::decorations_to_request();

    Application::new()
        .with_assets(EmbeddedAssets)
        .run(|cx: &mut App| {
            load_bundled_fonts(cx);
            cx.set_http_client(ReqwestHttpClient::new());
            ui::widgets::text_input::register_key_bindings(cx);

            if cfg!(target_os = "macos") {
                // Application-wide, including when the player, PiP or a dialog has focus.
                cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
                cx.on_action(|_: &Quit, cx| audio::quit_after_menu_music(cx));
                cx.set_menus(vec![gpui::Menu {
                    name: "Jadua Media Client".into(),
                    items: vec![
                        gpui::MenuItem::os_submenu("Services", gpui::SystemMenuType::Services),
                        gpui::MenuItem::separator(),
                        gpui::MenuItem::action("Quit Jadua Media Client", Quit),
                    ],
                }]);
            }

            cx.bind_keys([
                gpui::KeyBinding::new("secondary-k", QuickSearch, None),
                gpui::KeyBinding::new("escape", EscapePressed, None),
                gpui::KeyBinding::new("f11", ToggleFullscreen, None),
                gpui::KeyBinding::new("secondary-,", OpenSettings, None),
                gpui::KeyBinding::new("secondary-r", RefreshView, None),
                gpui::KeyBinding::new("f5", RefreshView, None),
                gpui::KeyBinding::new("alt-left", GoBack, None),
                gpui::KeyBinding::new("alt-right", GoForward, None),
            ]);
            if cfg!(target_os = "macos") {
                // The Mac's own keys for these, as in Finder and Safari. F11 usually shows the
                // desktop on a Mac.
                cx.bind_keys([
                    gpui::KeyBinding::new("cmd-[", GoBack, None),
                    gpui::KeyBinding::new("cmd-]", GoForward, None),
                    gpui::KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
                ]);
            }

            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(MAIN_WINDOW_TITLE.into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_id: Some("com.crustyfin.desktop".into()),
                window_decorations: ui::widgets::window_frame::decorations_to_request(),
                ..Default::default()
            };

            cx.open_window(options, |window, cx| {
                apply_window_title(window, MAIN_WINDOW_TITLE);
                let sys_is_light = matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
                );
                let app = cx.new(|cx| ui::app_view::CrustyFinApp::new(sys_is_light, cx));
                let app_state = app.read(cx).state_entity();
                let state = app_state.downgrade();
                configure_native_window_chrome(window, !ui::theme::is_light_mode());
                ui::media_controls::attach(window, state.clone(), cx);
                let finish_playback = move |cx: &mut App| {
                    if let Some(state) = state.upgrade() {
                        ui::app_view::finish_playback_before_close(&state, cx);
                    }
                };
                // macOS application termination can bypass the window close callback.
                if cfg!(target_os = "macos") {
                    let finish = finish_playback.clone();
                    cx.on_app_quit(move |cx| {
                        finish(cx);
                        std::future::ready(())
                    })
                    .detach();
                }
                window.on_window_should_close(cx, move |window, cx| {
                    finish_playback(cx);
                    audio::close_window_and_finish_menu_music(window, cx);
                    false
                });
                let app_state = app_state.read(cx);
                match app_state.music_mode {
                    backend::models::MusicMode::StartupAndMenu => {
                        if let Err(error) =
                            audio::start_startup_menu_music(app_state.music_volume_pct)
                        {
                            log::warn!("Could not start menu music playback: {error:#}");
                        }
                    }
                    backend::models::MusicMode::StartupOnly => {
                        if let Err(error) = audio::play_startup_sound(app_state.music_volume_pct) {
                            log::warn!("Could not start startup sound playback: {error:#}");
                        }
                    }
                    backend::models::MusicMode::Off => {}
                }
                app
            })
            .expect("Failed to open Jadua Media Client main window");

            cx.activate(true);
        });
}

#[cfg(target_os = "windows")]
fn configure_native_window_chrome(window: &mut Window, dark_mode: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let wanted = WS_CAPTION.0 as isize;
        if (style & wanted) != wanted {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style | wanted);
        }
        let dark_val: i32 = if dark_mode { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn update_native_window_theme(window: &Window, dark_mode: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
    unsafe {
        let dark_val: i32 = if dark_mode { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Takes the title bar off the window, or puts it back, keeping the picture where it is on
/// screen: the window grows or shrinks around its unchanged client area.
#[cfg(target_os = "windows")]
pub(crate) fn set_native_title_bar_hidden(window: &Window, hidden: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CAPTION,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let caption = WS_CAPTION.0 as isize;
        let new_style = if hidden {
            style & !caption
        } else {
            style | caption
        };
        if new_style == style {
            return;
        }
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_err() {
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(hwnd, &mut origin);
        let mut outer = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + client.right,
            bottom: origin.y + client.bottom,
        };
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let adjusted = AdjustWindowRectExForDpi(
            &mut outer,
            WINDOW_STYLE(new_style as u32),
            false,
            WINDOW_EX_STYLE(ex_style as u32),
            GetDpiForWindow(hwnd),
        );
        SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
        if adjusted.is_ok() {
            let _ = SetWindowPos(
                hwnd,
                None,
                outer.left,
                outer.top,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn set_native_title_bar_hidden(_window: &Window, _hidden: bool) {}

const MAIN_WINDOW_TITLE: &str = "Jadua Media Client";

/// Gives a new window its title on Linux. GPUI's Wayland backend ignores
/// `TitlebarOptions::title`, so without this the compositor never gets a title and taskbars and
/// window lists show the window as untitled. On X11, GPUI sets only the legacy `WM_NAME` when it
/// creates the window; this also sets `_NET_WM_NAME`, so titles outside Latin-1 show correctly.
/// macOS and Windows apply the title when the window is created.
pub(crate) fn apply_window_title(window: &mut Window, title: &str) {
    if cfg!(target_os = "linux") {
        window.set_window_title(&linux_window_title(title));
    }
}

/// A title Wayland can carry: its bindings panic on a NUL byte, and a message longer than the
/// connection's buffer ends the connection. Titles come from server metadata, so both are possible.
fn linux_window_title(title: &str) -> String {
    const MAX_BYTES: usize = 1024;
    let mut out: String = title.chars().filter(|&c| c != '\0').collect();
    if out.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

#[cfg(not(target_os = "windows"))]
fn configure_native_window_chrome(_window: &mut Window, _dark_mode: bool) {}

#[cfg(not(target_os = "windows"))]
pub(crate) fn update_native_window_theme(_window: &Window, _dark_mode: bool) {}

#[cfg(test)]
mod tests {
    use super::linux_window_title;

    #[test]
    fn linux_window_titles_drop_nul_bytes() {
        assert_eq!(
            linux_window_title("Bad\0Title — Picture-in-Picture"),
            "BadTitle — Picture-in-Picture"
        );
        assert_eq!(
            linux_window_title("Jadua Media Client"),
            "Jadua Media Client"
        );
    }

    #[test]
    fn long_linux_window_titles_are_cut_on_a_character_boundary() {
        let title = "é".repeat(600); // 1200 bytes, two per character
        let out = linux_window_title(&title);
        assert_eq!(out.len(), 1024);
        assert!(out.chars().all(|c| c == 'é'));
        let title = format!("a{}", "é".repeat(600)); // the 1024-byte limit falls inside an 'é'
        assert_eq!(linux_window_title(&title).len(), 1023);
    }
}
