#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod answers;
mod audio_loopback;
mod deepseek;
mod deepseek_vision;
mod key_store;
mod page_scroll;
mod screen_ocr;
mod state;
mod stt_parakeet;
mod tesseract_ocr;
mod theme;
mod ui;
mod win32_overlay;

use gpui::{
    point, px, size, App, AppContext, Application, Bounds, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use state::{check_watch, dispatch_hotkey, start_session, AppMode, AppState, WorkerOutput, WATCH_TICK_MS};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use ui::bubble_view::BubbleView;
use ui::panel_view::PanelView;
use ui::setup_view::SetupView;
use win32_overlay::{
    configure_click_through_overlay, ensure_desktop_shortcut, hide_window, hwnd_from_gpui_window,
    set_capture_stealth, set_per_monitor_dpi_aware, HotkeyCommand, HotkeyService,
};

fn main() {
    set_per_monitor_dpi_aware();
    ensure_desktop_shortcut("Interview & Assessment Overlay");
    let autostart = std::env::args().any(|a| a == "--autostart");

    let (hotkey_tx, hotkey_rx) = async_channel::unbounded::<HotkeyCommand>();
    let (worker_tx, worker_rx) = async_channel::unbounded::<WorkerOutput>();

    let hotkey_service = Rc::new(RefCell::new(Some(HotkeyService::start(hotkey_tx))));
    let registered_count = hotkey_service
        .borrow()
        .as_ref()
        .map(|s| s.registered_count)
        .unwrap_or(0);

    Application::new().run(move |cx: &mut App| {
        let state = cx.new(|_| AppState::new(registered_count, worker_tx.clone()));

        let service_for_quit = hotkey_service.clone();
        let state_for_quit = state.clone();
        cx.on_app_quit(move |cx| {
            state_for_quit.update(cx, |s, _| {
                s.shutdown_all();
            });
            if let Some(mut svc) = service_for_quit.borrow_mut().take() {
                svc.shutdown();
            }
            async {}
        })
        .detach();

        // 1. Setup & Mode Launcher Window (Obsidian Black / Frosted White Acrylic Glass)
        let setup_options = WindowOptions {
            kind: WindowKind::Normal,
            window_background: WindowBackgroundAppearance::Blurred,
            titlebar: Some(TitlebarOptions {
                title: Some("Interview & Assessment Overlay".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            is_movable: true,
            is_resizable: false,
            is_minimizable: true,
            focus: true,
            show: true,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(490.0), px(740.0)),
                cx,
            ))),
            ..Default::default()
        };

        let setup_state = state.clone();
        let setup_handle = cx
            .open_window(setup_options, |window, cx| {
                if let Some(hwnd) = hwnd_from_gpui_window(window) {
                    set_capture_stealth(hwnd, true);
                    setup_state.update(cx, |s, _| {
                        s.setup_hwnd = hwnd;
                    });
                }
                window.set_window_title("Interview & Assessment Overlay");
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                });
                cx.new(|cx| SetupView::new(setup_state.clone(), window, cx))
            })
            .expect("failed to open Interview & Assessment Overlay setup window");

        state.update(cx, |s, _| {
            s.setup_window = Some(setup_handle.into());
        });

        // 2. Shared Floating Overlay Panel Window (Voice Overlay style for BOTH Interview & Assessment)
        let panel_options = WindowOptions {
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            focus: false,
            show: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(40.0), px(40.0)),
                size(px(620.0), px(360.0)),
            ))),
            ..Default::default()
        };

        let panel_state = state.clone();
        if let Ok(panel_handle) = cx.open_window(panel_options, |window, cx| {
            window.set_window_title("Overlay Panel");
            window.resize(size(px(620.0), px(360.0)));
            if let Some(hwnd) = hwnd_from_gpui_window(window) {
                configure_click_through_overlay(hwnd);
                set_capture_stealth(hwnd, true);
                hide_window(hwnd);
                panel_state.update(cx, |s, _| {
                    s.panel_hwnd = hwnd;
                });
            }
            cx.new(|cx| PanelView::new(panel_state.clone(), cx))
        }) {
            state.update(cx, |s, _| {
                s.panel_window = Some(panel_handle.into());
            });
        }

        // 3. Minimalist Status Dot Window
        let bubble_options = WindowOptions {
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            focus: false,
            show: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(40.0), px(40.0)),
                size(px(24.0), px(24.0)),
            ))),
            ..Default::default()
        };

        let bubble_state = state.clone();
        if let Ok(bubble_handle) = cx.open_window(bubble_options, |window, cx| {
            window.set_window_title("Overlay Dot");
            window.resize(size(px(24.0), px(24.0)));
            if let Some(hwnd) = hwnd_from_gpui_window(window) {
                configure_click_through_overlay(hwnd);
                set_capture_stealth(hwnd, true);
                hide_window(hwnd);
                bubble_state.update(cx, |s, _| {
                    s.bubble_hwnd = hwnd;
                });
            }
            cx.new(|cx| BubbleView::new(bubble_state.clone(), cx))
        }) {
            state.update(cx, |s, _| {
                s.bubble_window = Some(bubble_handle.into());
            });
        }

        // 4. Listen for global Win32 hotkey events
        let hotkey_state = state.clone();
        cx.spawn(async move |cx| {
            while let Ok(cmd) = hotkey_rx.recv().await {
                let st = hotkey_state.clone();
                let _ = cx.update(|cx| {
                    dispatch_hotkey(&st, cmd, cx);
                });
            }
        })
        .detach();

        // 5. Listen for background audio/Parakeet/DeepSeek & Assessment OCR/Vision worker events
        let worker_state = state.clone();
        cx.spawn(async move |cx| {
            while let Ok(output) = worker_rx.recv().await {
                let st = worker_state.clone();
                let _ = cx.update(|cx| {
                    st.update(cx, |s, cx| {
                        s.handle_worker_output(output, cx);
                        cx.notify();
                    });
                });
            }
        })
        .detach();

        // 6. Assessment watch loop (400ms screen sampling; active only in Assessment mode with Watch on)
        let watch_state = state.clone();
        cx.spawn(async move |cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(WATCH_TICK_MS))
                .await;
            let st = watch_state.clone();
            if cx.update(|cx| check_watch(&st, cx)).is_err() {
                break;
            }
        })
        .detach();

        // 7. Auto-start voice session only if launched via --autostart in Interview mode with a saved key
        let should_autostart = {
            let s = state.read(cx);
            autostart && s.app_mode == AppMode::Interview && !s.api_key.trim().is_empty()
        };
        if should_autostart {
            start_session(&state, cx);
        }
    });
}
