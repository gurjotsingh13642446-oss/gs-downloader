//! GS Downloader desktop shell.
//!
//! This crate wires the engine (`gs-core`) to Tauri: it owns the window, the tray,
//! native dialogs and the command surface the webview talks to. All downloading,
//! queueing, conversion and storage live in the engine and are tested there.

mod bridge;
mod commands;
mod tray;
mod window;

use bridge::TauriBridge;
use commands::AppState;
use gs_core::events::{emit, names};
use gs_core::platform::PlatformOps;
use gs_core::{AppCore, CoreConfig};
use std::path::Path;
use tauri::{Emitter, Manager, WindowEvent};

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            window::show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .setup(|app| {
            let handle = app.handle().clone();
            let bridge = TauriBridge::new(handle.clone());
            let data_dir = app.path().app_data_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_default();
            let core = AppCore::new(
                CoreConfig {
                    data_dir: data_dir.clone(),
                    cache_dir,
                    exe_dir,
                    user_tools_dir: Some(data_dir.join("tools")),
                },
                bridge.clone(),
                bridge.clone(),
            )?;
            // The queue scheduler is a Tokio task; Tauri's setup hook runs on the main
            // thread, so enter the async runtime before starting it.
            tauri::async_runtime::block_on(async { core.start() })?;
            app.manage(AppState { core: core.clone() });

            // Clipboard link detection. It is off by default, reads the clipboard only
            // while enabled, and never downloads anything by itself.
            {
                let core = core.clone();
                let bridge = bridge.clone();
                tauri::async_runtime::spawn(async move {
                    let watcher = gs_core::clipboard_service::ClipboardWatcher::new();
                    let mut ticker = tokio::time::interval(std::time::Duration::from_millis(1000));
                    loop {
                        ticker.tick().await;
                        if !core.settings.get().privacy.clipboard_monitoring {
                            continue;
                        }
                        let Some(text) = bridge.read_clipboard_text() else {
                            continue;
                        };
                        if let Some(link) = watcher.inspect(&text) {
                            emit(bridge.as_ref(), names::CLIPBOARD_URL, &link);
                        }
                    }
                });
            }
            tray::setup(&handle, core.clone(), bridge)?;
            let start_minimized = core.settings.get().general.start_minimized;
            window::create_main_window(&handle, start_minimized)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            let Some(state) = app.try_state::<AppState>() else {
                return;
            };
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    let settings = state.core.settings.get();
                    if settings.general.confirm_on_exit_with_active && state.core.queue.active_count() > 0 {
                        // Let the interface ask the user instead of killing downloads.
                        api.prevent_close();
                        let _ = app.emit("app:confirm-quit", ());
                    }
                }
                WindowEvent::Resized(_) => {
                    // "Minimize to tray": a window minimised from the taskbar disappears
                    // from the taskbar as well and stays reachable from the tray icon.
                    if state.core.settings.get().general.minimize_to_tray && window.is_minimized().unwrap_or(false) {
                        let _ = window.hide();
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::app_ready,
            commands::app_quit,
            commands::window_minimize,
            commands::window_toggle_maximize,
            commands::window_close,
            commands::window_hide,
            commands::open_external_url,
            commands::get_settings,
            commands::update_settings,
            commands::reset_settings,
            commands::set_start_with_windows,
            commands::analyze_url,
            commands::resolve_format,
            commands::preview_filename,
            commands::queue_list,
            commands::queue_stats,
            commands::queue_add,
            commands::queue_pause,
            commands::queue_resume,
            commands::queue_cancel,
            commands::queue_retry,
            commands::queue_remove,
            commands::queue_clear,
            commands::queue_move,
            commands::queue_pause_all,
            commands::queue_resume_all,
            commands::queue_cancel_all,
            commands::history_list,
            commands::history_recent,
            commands::history_stats,
            commands::history_formats,
            commands::history_remove,
            commands::history_clear,
            commands::history_delete_file,
            commands::history_open_file,
            commands::history_open_folder,
            commands::history_download_again,
            commands::destination_defaults,
            commands::destination_describe,
            commands::destination_ensure,
            commands::destination_set_default,
            commands::pick_folder,
            commands::pick_files,
            commands::open_path,
            commands::reveal_path,
            commands::read_clipboard_text,
            commands::converter_probe,
            commands::converter_plan,
            commands::converter_submit,
            commands::converter_list,
            commands::converter_cancel,
            commands::converter_clear,
            commands::approve_dropped,
            commands::subtitles_detect,
            commands::subtitles_download,
            commands::subtitles_inspect,
            commands::subtitles_convert,
            commands::subtitles_rename,
            commands::subtitles_attach,
            commands::subtitles_find_video,
            commands::check_ytdlp_update,
            commands::update_ytdlp,
            commands::check_dependencies,
            commands::get_logs,
            commands::clear_logs,
            commands::open_log_folder,
            commands::clear_temp_files,
            commands::export_diagnostics,
            commands::check_app_update,
            commands::install_app_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running GS Downloader");
}
