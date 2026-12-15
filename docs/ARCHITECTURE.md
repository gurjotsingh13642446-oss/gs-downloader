# Architecture

GS Downloader is split into three layers with one-way dependencies.

```
┌──────────────────────────────────────────────────────────────┐
│ Interface (src/)            React + TypeScript               │
│   pages, components, stores, typed IPC client                │
└───────────────▲──────────────────────────────┬───────────────┘
                │ Tauri commands / events      │
┌───────────────┴──────────────────────────────▼───────────────┐
│ Desktop shell (src-tauri/src/)  Tauri 2                      │
│   commands, window, tray, native dialogs, notifications      │
└───────────────▲──────────────────────────────┬───────────────┘
                │ AppCore (plain Rust API)     │
┌───────────────┴──────────────────────────────▼───────────────┐
│ Engine (src-tauri/crates/core/)  gs-core                     │
│   downloaders, queue, history, converter, subtitles,         │
│   destinations, settings, security, logging                  │
└──────────────────────────────────────────────────────────────┘
```

The engine has no dependency on Tauri or on any GUI toolkit. It talks to the shell
through two traits:

- `events::EventSink` — the engine publishes JSON events; the shell forwards them to
  the webview.
- `platform::PlatformOps` — opening files and folders, native notifications, clipboard
  reads and native dialogs are provided by the shell (Tauri plugins on Windows).

This is what makes the engine testable without a window and keeps Windows-specific
code in one place.

## Engine modules (`gs-core`)

| Module | Responsibility |
|---|---|
| `security/url.rs` | URL validation (http/https only, no credentials, no `file:`/`javascript:`), classification, log redaction |
| `security/filename.rs` | File name sanitisation (Windows reserved names, illegal and bidi-override characters, length), `Content-Disposition` parsing, unique names |
| `security/path.rs` | Safe joins, containment checks, free-space queries |
| `reservation.rs` | Atomic reservation of output names so two downloads never pick the same file |
| `tools.rs` | Locating yt-dlp / FFmpeg / ffprobe and starting them safely (no shell, no console window, killable process tree) |
| `source_adapters/` | `SourceAdapter` trait with two adapters: yt-dlp (any supported site) and direct files. No site-specific logic exists; platform names are cosmetic |
| `media_metadata.rs` | Metadata model; only real values, sizes flagged as estimates |
| `format_selector.rs` | Turns a quality choice into a yt-dlp selector; never selects DRM formats; falls back to MKV instead of silently re-encoding |
| `direct_download_engine.rs` | HTTP downloads: ranges, segments, resume state, retries, stall detection, shared speed limit |
| `downloader_engine.rs` | Drives yt-dlp, parses its JSON progress, combines multi-stream progress, maps errors to plain language |
| `download_queue.rs` | Persistent queue and scheduler |
| `download_history.rs` | History records, queries, statistics |
| `destination_manager.rs` | Folders, defaults, "create only after confirmation", approved-path checks |
| `video_converter.rs` | ffprobe/FFmpeg probing, conversion planning (copy vs. re-encode), batch runner |
| `subtitle_formats.rs`, `subtitle_manager.rs` | SRT/VTT/ASS/SSA parsing and writing; detection, download, rename, attach |
| `notification_service.rs` | Notification preferences and dispatch |
| `settings_manager.rs` | Validated, versioned settings stored in SQLite |
| `storage/` | SQLite connection and migrations |
| `logging_service.rs` | Rotating local log and in-memory ring buffer |
| `thumbnail_cache.rs` | Local thumbnail cache (no third-party image requests from the webview) |
| `clipboard_service.rs` | Detects supported links in clipboard text; remembers a hash, never the text |
| `tool_updater.rs` | Checks for a newer yt-dlp release, verifies its official checksum, installs it |
| `progress.rs`, `speed_limiter.rs`, `types.rs`, `error.rs`, `download.rs` | Shared building blocks |

## Desktop shell

- `commands.rs` — every command the webview can call. Each one validates its inputs
  through the engine and limits filesystem access to approved folders.
- `bridge.rs` — implements `EventSink` and `PlatformOps` with Tauri plugins.
- `window.rs`, `tray.rs` — the undecorated main window and the tray icon.
- `lib.rs` — plugin registration, state, window events.

The webview's capability file grants only `core:default`. Dialogs, file opening,
notifications, clipboard and updates are reached exclusively through typed Rust
commands, so the webview itself has no direct access to them.

## Interface

- `src/lib/ipc.ts` — typed wrappers for every command and event.
- `src/stores/` — small observable stores (settings, queue, notifications, navigation).
- `src/components/` — design-system primitives, layout and shared components.
- `src/features/` — one folder per page; pages are loaded lazily.
- `src/styles/theme.css` — semantic colour tokens for dark and light themes and accent
  presets.

## Data flow of a download

1. The interface calls `analyze_url`. The shell validates the URL, picks an adapter
   and returns real metadata (and a locally cached thumbnail).
2. The user chooses quality, format and destination. `resolve_format` returns the plan.
3. `queue_add` stores the item in SQLite and wakes the scheduler.
4. The scheduler starts items up to the configured limit. The engine emits
   `queue:progress` (at most four times per second per item) and `queue:item` events.
5. On completion the queue records history, sends notifications and starts the next
   item.

## Events

| Event | Payload |
|---|---|
| `queue:item` | `{ action: added \| updated \| removed \| cleared \| reordered, item }` |
| `queue:progress` | measured progress for one item |
| `history:changed` | `{ action, id }` |
| `notification:new` | a notification with optional actions |
| `clipboard:url` | a supported link copied to the clipboard (only while monitoring is on) |
| `converter:job`, `converter:progress` | conversion state |
| `settings:changed` | the full settings document |
| `update:progress` | application update download progress |
| `app:confirm-quit` | asks the interface to confirm quitting during downloads |
