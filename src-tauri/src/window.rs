//! The main application window.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Creates the main window. The title bar is drawn by the interface (the window is
/// undecorated) and the background colour matches the splash so there is no white flash.
pub fn create_main_window(app: &AppHandle, start_minimized: bool) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("GS Downloader")
        .inner_size(1280.0, 800.0)
        .min_inner_size(1024.0, 640.0)
        .resizable(true)
        .decorations(false)
        .center()
        .background_color(tauri::window::Color(12, 18, 38, 255))
        .visible(!start_minimized)
        .build()
}

/// Shows the window and brings it to the front (tray, second instance).
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}
