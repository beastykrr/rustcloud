//! Drop the WebView only, leaving the audio coordinator and tray alive.
use super::AppState;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

/// Put WebView2 into its low-memory target level while hidden in the tray (and back to normal on
/// show). Safe no-op on older WebView2 runtimes and on non-Windows targets.
#[cfg(target_os = "windows")]
fn set_webview_hidden(window: &tauri::WebviewWindow, hidden: bool) {
    let _ = window.with_webview(move |webview| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        };
        use webview2_com::TrySuspendCompletedHandler;
        use windows_core::Interface;
        let controller = webview.controller();
        unsafe {
            let _ = controller.SetIsVisible(!hidden);
            if let Ok(core) = controller.CoreWebView2() {
                if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                    let level = if hidden {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                    } else {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                    };
                    let _ = core19.SetMemoryUsageTargetLevel(level);
                }
                if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                    if hidden {
                        // The controller is hidden above, so WebView2 may freeze its process tree.
                        let handler =
                            TrySuspendCompletedHandler::create(Box::new(|_hr, _ok| Ok(())));
                        let _ = core3.TrySuspend(&handler);
                    } else {
                        // Resume is a no-op when the WebView was never suspended.
                        let _ = core3.Resume();
                    }
                }
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn set_webview_hidden(_window: &tauri::WebviewWindow, _hidden: bool) {}

#[derive(Default)]
pub(super) struct Lifecycle {
    parked: AtomicBool,
    restoring: AtomicBool,
    geometry: Mutex<Option<Geometry>>,
}

#[derive(Clone, Copy)]
struct Geometry {
    size: tauri::PhysicalSize<u32>,
    position: tauri::PhysicalPosition<i32>,
    maximized: bool,
}

const BROWSER_ARGS: &str = "--js-flags=--max-old-space-size=96 --renderer-process-limit=1 --disable-features=Translate,BackForwardCache,MediaRouter,OptimizationHints,OptimizationGuideModelDownloading,MediaEngagementBypassAutoplayPolicies,CalculateNativeWinOcclusion --disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --metrics-recording-only --disk-cache-size=20971520 --media-cache-size=1048576";

pub(super) fn browser_args(accelerated: bool) -> String {
    if accelerated {
        BROWSER_ARGS.to_owned()
    } else {
        format!("{BROWSER_ARGS} --disable-gpu")
    }
}

fn remember_window(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    let state = app.state::<AppState>();
    if let (Ok(size), Ok(position)) = (window.inner_size(), window.outer_position()) {
        let maximized = window.is_maximized().unwrap_or(false);
        if size.width > 0 && size.height > 0 {
            *state.tray.geometry.lock() = Some(Geometry {
                size,
                position,
                maximized,
            });
        }
    }
    checkpoint_settings(&state);
    state.tray.parked.store(true, Ordering::Release);
    let _ = app.emit("window-visibility", false);
    state.wake.notify();
}

fn suspend(window: &tauri::WebviewWindow) {
    let _ = window.hide();
    set_webview_hidden(window, true);
}

pub(super) fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if window.label() != "main" {
        return;
    }
    let tauri::WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    let app = window.app_handle();
    let state = app.state::<AppState>();
    let (minimize, unload) = {
        let settings = state.settings.lock();
        (settings.minimize_to_tray, settings.unload_webview_in_tray)
    };
    if !minimize {
        return;
    }
    if let Some(main) = app.get_webview_window("main") {
        remember_window(app, &main);
        if !unload {
            api.prevent_close();
            suspend(&main);
        }
        // For eco mode the native CloseRequested proceeds normally, destroying the main
        // WebView/controller. RunEvent handles the implicit last-window quit independently.
    }
}

fn checkpoint_settings(state: &AppState) {
    if let Err(error) = state.persist_settings() {
        eprintln!("rustcloud: failed to save settings: {error}");
    }
}

pub(super) fn run_event(app: &tauri::AppHandle, event: tauri::RunEvent) {
    if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
        let state = app.state::<AppState>();
        if code.is_none() && state.tray.parked.load(Ordering::Acquire) {
            api.prevent_exit();
        } else {
            // Includes a normal window close and explicit tray Quit.
            checkpoint_settings(&state);
        }
    }
}

fn restore(app: &tauri::AppHandle) -> tauri::Result<()> {
    let cfg = &app.config().app.windows[0];
    let state = app.state::<AppState>();
    let geometry = *state.tray.geometry.lock();
    let window = tauri::WebviewWindowBuilder::from_config(app, cfg)?
        .on_navigation(crate::allow_app_navigation)
        .visible(false)
        .build()?;
    if let Some(g) = geometry {
        if !g.maximized {
            let _ = window.set_size(g.size);
            let _ = window.set_position(g.position);
        } else {
            let _ = window.maximize();
        }
    }
    window.show()?;
    let _ = window.set_focus();
    state.tray.parked.store(false, Ordering::Release);
    state.wake.notify();
    Ok(())
}

fn toggle_main_window(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    if state.tray.restoring.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().unwrap_or(false) {
            let unload = state.settings.lock().unload_webview_in_tray;
            remember_window(app, &window);
            if unload {
                if let Err(error) = window.destroy() {
                    eprintln!("rustcloud: failed to unload WebView: {error}");
                    suspend(&window);
                }
            } else {
                suspend(&window);
            }
        } else {
            set_webview_hidden(&window, false);
            let _ = window.show();
            let _ = window.set_focus();
            state.tray.parked.store(false, Ordering::Release);
            let _ = app.emit("window-visibility", true);
            state.wake.notify();
        }
        state.tray.restoring.store(false, Ordering::Release);
    } else {
        // WebView2 window construction from a synchronous menu/event callback can deadlock.
        let app = app.clone();
        std::thread::spawn(move || {
            if let Err(error) = restore(&app) {
                eprintln!("rustcloud: failed to restore WebView: {error}");
            }
            app.state::<AppState>()
                .tray
                .restoring
                .store(false, Ordering::Release);
        });
    }
}

pub(super) fn build_tray(app: &mut tauri::App) -> tauri::Result<()> {
    let show_hide = MenuItem::with_id(app, "show_hide", "Показать / Скрыть", true, None::<&str>)?;
    let play_pause = MenuItem::with_id(app, "play_pause", "Play / Pause", true, None::<&str>)?;
    let next_track = MenuItem::with_id(app, "next_track", "Следующий трек", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_hide, &play_pause, &next_track, &quit])?;

    let mut builder = TrayIconBuilder::with_id("rustcloud-tray")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("RustCloud")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show_hide" => toggle_main_window(app),
            "play_pause" => {
                let state = app.state::<AppState>();
                state.player.lock().handle().toggle_pause();
            }
            "next_track" => {
                let state = app.state::<AppState>();
                state.player.lock().handle().next();
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::browser_args;
    #[test]
    fn gpu_switch_does_not_weaken_webview_isolation() {
        for (enabled, args) in [(true, browser_args(true)), (false, browser_args(false))] {
            assert_eq!(
                args.split_whitespace().any(|arg| arg == "--disable-gpu"),
                !enabled
            );
            assert!(args.contains("max-old-space-size=96"));
            assert!(!args.contains("--single-process") && !args.contains("SmartScreen"));
        }
    }
}
