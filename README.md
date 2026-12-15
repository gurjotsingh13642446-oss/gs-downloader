# GS DOWNLOADER

**Your Media. Your Control.**

A native Windows desktop download manager for media and files you have the right to
access. Everything is processed on your computer: nothing about your downloads is
uploaded anywhere, and there is no analytics.

## What it does

- **Media downloader** — inspects a link with the bundled yt-dlp, shows the real
  resolutions, formats and estimated sizes, and downloads what you choose (video,
  audio-only, subtitles, thumbnails and metadata).
- **Direct file downloads** — resumable, multi-connection HTTP downloads with a speed
  limit, retries and server-side file name detection.
- **Download queue** — persistent, with a configurable number of simultaneous
  downloads, reordering, pause, resume, cancel and retry.
- **Download history** — searchable and filterable, with open file, open folder, copy
  path and download again.
- **Destinations you control** — a native folder picker, a remembered folder, a
  permanent default, full paths shown before downloading, no silent overwrites, and no
  hidden folders.
- **Video converter** — FFmpeg-based batch conversion that copies streams when the
  target format allows it and only re-encodes when necessary.
- **Subtitles** — find and download subtitle tracks, convert between SRT, WebVTT, ASS
  and SSA, rename, and save next to the matching video.
- **Windows integration** — installer, Start menu and desktop shortcuts, system tray
  icon with live download count, native notifications, start with Windows.
- **Clipboard link detection** — off by default. When enabled, copying a supported
  link offers to review it; nothing is downloaded without a click.
- **yt-dlp updates** — check for a newer yt-dlp release and install it after its
  SHA-256 has been verified against the official checksum (Windows build).
- **Themes** — Midnight Premium dark theme, a light theme, system theme and six accent
  colours.

## What it does not do

- It does not bypass DRM, paywalls, private-content restrictions, regional blocks or
  sign-in requirements. It only downloads publicly accessible media you may access.
- Playlist links download the first video only.
- Automatic application updates are wired up but need a signing key and an update
  server from the publisher (see `docs/BUILD.md`).
- The in-app yt-dlp updater works in the Windows build only.

## Repository layout

```
src/                      React + TypeScript interface (Vite, Tailwind CSS, Framer Motion, Lucide)
src-tauri/                Tauri 2 desktop shell
  crates/core/            Rust engine: downloaders, queue, history, converter, subtitles, settings
  tools/                  Windows sidecar tools (yt-dlp, FFmpeg, ffprobe) + checksum lock
installer/                NSIS installer script and the WebView2 bootstrapper
scripts/                  Tool fetcher and Windows build scripts
docs/                     Architecture, build, install, security and testing documents
branding/                 Logo source
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Building](docs/BUILD.md)
- [Installing](docs/INSTALL.md)
- [Security and privacy](docs/SECURITY.md)
- [Testing report](docs/TESTING.md)

## Third-party components

| Component | Use | Licence |
|---|---|---|
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | media extraction and downloading | Unlicense |
| [FFmpeg](https://ffmpeg.org/) (BtbN win64 GPL build) | merging, conversion, probing | GPL (the build is configured with `--enable-gpl`) |
| [Tauri](https://tauri.app/) | desktop shell | MIT / Apache-2.0 |
| React, Vite, Tailwind CSS, Framer Motion, Lucide | interface | MIT |

The bundled FFmpeg build is a GPL build. If you distribute GS Downloader, review the
licence obligations for the FFmpeg build you ship (see `docs/BUILD.md`).
