#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod assets;
mod backend;
mod http;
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
            "[{}] CrustyFin {} panic on thread '{}': {}\nBacktrace:\n{}\n",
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
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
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

    Application::new()
        .with_assets(EmbeddedAssets)
        .run(|cx: &mut App| {
            load_bundled_fonts(cx);
            cx.set_http_client(ReqwestHttpClient::new());
            ui::widgets::text_input::register_key_bindings(cx);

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

            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("CrustyFin".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_id: Some("com.crustyfin.desktop".into()),
                ..Default::default()
            };

            cx.open_window(options, |window, cx| {
                let sys_is_light = matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
                );
                let app = cx.new(|cx| ui::app_view::CrustyFinApp::new(sys_is_light, cx));
                let state = app.read(cx).state_entity();
                configure_native_window_chrome(window, !ui::theme::is_light_mode());
                window.on_window_should_close(cx, move |_win, cx| {
                    let player_view = state.read(cx).active_inbuilt_player.clone();
                    let stopped_inbuilt =
                        player_view.and_then(|pv| pv.update(cx, |v, cx| v.close_from_state(cx)));
                    state.update(cx, |s, _| {
                        s.flush_active_playback_on_app_close(stopped_inbuilt);
                    });
                    true
                });
                app
            })
            .expect("Failed to open CrustyFin main window");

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

#[cfg(not(target_os = "windows"))]
fn configure_native_window_chrome(_window: &mut Window, _dark_mode: bool) {}

#[cfg(not(target_os = "windows"))]
pub(crate) fn update_native_window_theme(_window: &Window, _dark_mode: bool) {}
