# Installing GS Downloader

## Requirements

- Windows 10 or Windows 11, 64-bit.
- About 400 MB of free disk space (the application is about 20 MB; the bundled media
  tools are about 360 MB).
- The Microsoft WebView2 runtime. Windows 11 includes it and most Windows 10
  installations already have it. If it is missing, the installer runs Microsoft's
  WebView2 bootstrapper, which needs an internet connection.

## Install

1. Run `GS-Downloader-Setup-<version>-x64.exe`.
2. Choose the components (Start menu shortcut, desktop shortcut) and the folder.
   The default folder is `C:\Program Files\GS Downloader`.
3. When the installer finishes, leave "Start GS Downloader" ticked.

The installer asks for administrator rights because it installs for all users. If
Windows SmartScreen warns that the publisher is unknown, the installer has not been
code-signed; choose "More info" → "Run anyway" only if you trust where you got it
from.

## First run

- The suggested download folder is `C:\Users\<you>\Downloads\GS Downloader`. It is
  created only after you confirm.
- Nothing is downloaded until you press Download.
- Open Settings to choose a default folder, quality, theme and whether the application
  starts with Windows.

## Where your data lives

| Data | Location |
|---|---|
| Settings, queue, history (SQLite) | `%APPDATA%\com.gsdownloader.app\gs-downloader.db` |
| Logs | `%APPDATA%\com.gsdownloader.app\logs\` |
| Thumbnail cache | `%LOCALAPPDATA%\com.gsdownloader.app\thumbnails\` |
| Downloaded files | the folder you chose |

Uninstalling does not remove this data unless you ask for it. Downloaded files are
never removed by the installer or the uninstaller.

## Upgrade

Run the newer installer over the existing installation. Settings, queue and history
are preserved.

## Uninstall

Use "Uninstall GS Downloader" in the Start menu, or Settings → Apps → Installed apps.
The uninstaller asks whether to also remove your settings, queue and history; choose
"No" to keep them for a later reinstall.

## Portable use

The installation folder is self-contained: copying `GS Downloader\` (including
`tools\`) to another location or drive works. WebView2 must be installed on the
machine. The Start menu and desktop shortcuts, the uninstall entry and "Start with
Windows" are only created by the installer.

## Troubleshooting

- **"WebView2 runtime is not installed"** — install it from
  <https://developer.microsoft.com/microsoft-edge/webview2/> and start the application
  again.
- **"yt-dlp is not available" / "FFmpeg is not available"** — the `tools` folder is
  missing or incomplete. Reinstall, or set a custom location in Settings → Media.
- **Downloads fail with "not available in your region"** — GS Downloader does not
  bypass regional restrictions.
- **A site is not supported** — the bundled yt-dlp build supports many sites but not
  all. A direct file link always works through the direct download engine.
