# Testing report

Version 1.0.0 · 15 December 2026

## Summary

| Area | Result |
|---|---|
| Engine automated tests (Linux) | 170 tests, all passing |
| Interface automation (Linux) | 23 checks, all passing |
| Windows executable | builds; **not run** (no Windows machine was available) |
| Windows installer | builds; **not run** |
| Interface | type-checks and builds; 23 automated browser checks pass on Linux (see below) |

The project targets Windows. All testing was done on Linux (Debian 12, x86_64) with
Rust 1.100.1, Node.js 22.23, yt-dlp 2026.12.12, FFmpeg 5.1.9 and Tauri 2.13.1. The
Windows executable and installer were cross-compiled and inspected, but never
executed.

## Automated tests

Run with `cargo test -p gs-core` in `src-tauri/`.

| Suite | Tests | What it covers |
|---|---|---|
| Unit | 139 | URL validation and classification; file name sanitisation (traversal, reserved names, bidi overrides, `Content-Disposition`); path containment; settings validation and persistence; SQLite migrations; logging redaction; metadata parsing (never invents values, DRM formats never offered); quality derivation; format selection and container fallbacks; subtitle parsing and conversion (SRT, VTT, ASS, SSA); conversion planning; filename reservation; tool resolution; progress reporting; speed limiter; clipboard link detection (offered once, never
  automatically); updater checksum parsing |
| Direct download engine | 13 | Against a local HTTP server: single-stream and segmented downloads, byte-exact output, retry after a dropped connection, pause and resume from saved state, cancel cleanup, server file names, no overwrite, 404 and 503 handling, fallback when ranges stop working, speed limit |
| Queue | 5 | Concurrency limit reached and respected, unique names under concurrency, pause/resume/cancel, failure and retry, reorder, removal, persistence across a restart, history and notifications |
| Converter | 5 | Real FFmpeg: probe, stream copy to MKV, audio extraction to MP3, scaling, rejection of non-media files, cancel cleanup, batch jobs |
| yt-dlp updater | 3 | Reads the latest release tag from the redirect; verifies a download against the official checksum; refuses a download that does not match or has no checksum file |
| Media engine | 5 | Real yt-dlp and FFmpeg against a local server: metadata, download, MP3 extraction, pause and resume, unsupported link, source without subtitles |

The media-engine tests are skipped unless `GS_TEST_YTDLP` points at a yt-dlp
executable. The converter tests are skipped when FFmpeg is not on `PATH`.

## Interface automation

The Linux build of the application was driven through WebKitWebDriver (the same
protocol tauri-driver uses). The script starts the real application, clicks through
the interface and reads the page. All 23 checks pass:

- Home shows the hero and the first-run state.
- A direct file link is typed into the URL field; the destination folder does not
  exist, so the confirmation dialog appears; after "Create folder and download" the
  item is queued, completes, and the file on disk has the exact expected size.
- The Downloader page inspects a link with yt-dlp, shows the formats, queues the
  download, and the file appears on disk with the expected size.
- History lists both downloads.
- Converter and Subtitles pages open, including their tabs.
- Settings open; switching to the light theme and back is applied to the document;
  the dependency check reports yt-dlp, FFmpeg and ffprobe.
- About shows the version; the global search returns a result.

Two defects were found this way and fixed: a failed metadata-embedding step marked a
finished download as failed (the file is now kept and a warning is shown), and
in-app notifications covered the action buttons at the bottom right of a page.

The file pickers (native dialogs) were not driven, so adding files to the converter
and subtitle lists through the interface was not exercised; those code paths are
covered by the engine tests.

## Manual checks

- **Linux desktop build** starts under a virtual display and renders the interface.
- **Windows executable** (`gs-downloader.exe`, 18 MB): Windows GUI subsystem (no
  console window), icon resource present, imports only system DLLs plus
  `WebView2Loader.dll`, which the installer ships next to the executable.
- **Installer** (125 MB): the NSIS script compiles without warnings. It contains the
  application, the WebView2 loader, yt-dlp, FFmpeg, ffprobe, the WebView2
  bootstrapper, Start menu and desktop shortcuts, an uninstall entry and an
  uninstaller.
- **Tool integrity**: `yt-dlp.exe` matches the official `SHA2-256SUMS` of the
  yt-dlp release. FFmpeg and ffprobe are pinned by SHA-256 in
  `src-tauri/tools/tools.lock.json`.

## Not tested

- **Running the Windows application.** Everything specific to Windows at run time is
  unverified: WebView2 rendering, the tray icon and menu, native notifications,
  "start with Windows", single-instance behaviour, window controls, file and folder
  opening, the native folder picker.
- **Running the installer**: installation, shortcuts, WebView2 detection and
  bootstrapper, uninstall, upgrade, reinstall with existing data.
- **Visual review of the interface**: the screenshots could not be viewed by the
  author; layout and styling were checked through the page text and computed
  properties only.
- **Downloads from real media sites.** Only locally generated test media was used.
  Site-specific extractors, age or region restrictions, rate limiting and DRM
  behaviour were not exercised.
- **Application updates** (no signing key or update server was configured).
- **Performance on the target hardware** (Core i5-6200U, 8 GB RAM).
- **`scripts/build-windows.ps1`** (native Windows build script).

## Test media

All test media was generated on the test machine with FFmpeg (test patterns and sine
tones) and served from a local HTTP server. No third-party media was downloaded.

## Reproducing

```
npm ci
npm run typecheck
cd src-tauri
cargo test -p gs-core
GS_TEST_YTDLP=/path/to/yt-dlp cargo test -p gs-core --test media_engine
```

## Known gaps

- The clipboard watcher was not exercised end to end (its detection logic is unit
  tested; the Windows clipboard was not available).
- The yt-dlp updater's install step runs only on Windows and was not executed; the
  download-and-verify step is covered by tests against a local server.
- Automatic updates need a publisher key and server.
- English is the only language.
- Playlist links download the first video only.
