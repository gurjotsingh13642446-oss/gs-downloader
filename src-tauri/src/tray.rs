//! System tray icon and menu.

use crate::bridge::TauriBridge;
use crate::commands::AppState;
use gs_core::download_queue::QueueStats;
use gs_core::AppCore;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

fn build_menu(app: &AppHandle, stats: &QueueStats) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItemBuilder::with_id("open", "Open GS Downloader").build(app)?;
    let pause = MenuItemBuilder::with_id("pause_all", "Pause all downloads")
        .enabled(stats.active + stats.queued > 0)
        .build(app)?;
    let resume = MenuItemBuilder::with_id("resume_all", "Resume all downloads")
        .enabled(stats.paused > 0)
        .build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
    MenuBuilder::new(app)
        .item(&open)
        .separator()
        .item(&pause)
        .item(&resume)
        .separator()
        .item(&quit)
        .build()
}

fn tooltip(stats: &QueueStats) -> String {
    if stats.active > 0 {
        format!(
            "GS Downloader — {} active download{}",
            stats.active,
            if stats.active == 1 { "" } else { "s" }
        )
    } else if stats.queued > 0 {
        format!("GS Downloader — {} queued", stats.queued)
    } else {
        "GS Downloader".to_string()
    }
}

pub fn setup(app: &AppHandle, core: Arc<AppCore>, bridge: Arc<TauriBridge>) -> tauri::Result<()> {
    let Some(icon) = app.default_window_icon().cloned() else {
        // Without an icon there is nothing to show in the notification area.
        return Ok(());
    };
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("GS Downloader")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => crate::window::show_main(app),
            "pause_all" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.core.queue.pause_all();
                }
            }
            "resume_all" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.core.queue.resume_all();
                }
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
                crate::window::show_main(tray.app_handle());
            }
        })
        .build(app)?;

    // Refresh the tooltip and menu only when the counts actually change.
    let last = Arc::new(Mutex::new(String::new()));
    let update = {
        let app = app.clone();
        let last = last.clone();
        move || {
            let stats = core.queue.stats();
            let key = format!("{}:{}:{}", stats.active, stats.paused, stats.queued);
            let mut guard = last.lock().unwrap_or_else(|p| p.into_inner());
            if *guard == key {
                return;
            }
            *guard = key;
            drop(guard);
            if let Some(tray) = app.tray_by_id("main") {
                let _ = tray.set_tooltip(Some(tooltip(&stats)));
                if let Ok(menu) = build_menu(&app, &stats) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
        }
    };
    update();
    bridge.on_queue_change(update);
    Ok(())
}
