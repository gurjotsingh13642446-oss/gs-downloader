# Building GS Downloader

## What ends up in the installer

```
GS Downloader\                 (Program Files)
├── gs-downloader.exe          the application
├── WebView2Loader.dll         only for GNU-toolchain builds (see below)
├── Uninstall.exe
└── tools\
    ├── yt-dlp.exe
    ├── ffmpeg.exe
    └── ffprobe.exe
```

The application finds the tools in `tools` next to its executable. On a development
machine it falls back to `PATH`, and `GS_YTDLP_PATH` / `GS_FFMPEG_PATH` override the
location.

## 1. Fetch the Windows tools

```
npm run fetch-tools
```

Downloads yt-dlp and the FFmpeg build listed in `src-tauri/tools/tools.lock.json` into
`src-tauri/tools/` and verifies every file's SHA-256 against the lock file. Nothing is
written unless the checksum matches. The files are large (about 360 MB) and are not
stored in the repository.

## 2. Build on Windows (native)

Requirements: Node.js 22+, Rust with a Windows toolchain, NSIS (makensis), and the
usual Tauri prerequisites (WebView2, Microsoft C++ Build Tools for the MSVC toolchain).

```powershell
npm ci
npm run fetch-tools
npm run build                                   # type-check + Vite build into dist\
cd src-tauri
cargo build --release -p gs-downloader --features tauri/custom-protocol
cd ..
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
```

`scripts\build-windows.ps1` stages `build\win` and compiles
`dist\GS-Downloader-Setup-<version>-x64.exe`. It has **not** been executed by the
author; the reference build was made with the Linux script below.

## 3. Build from Linux (cross-compile)

Requirements: Rust with the `x86_64-pc-windows-gnu` target, a mingw-w64 toolchain
(`x86_64-w64-mingw32-gcc`), NSIS, Node.js 22+.

```
./scripts/build-windows.sh
```

The script fetches the tools, builds the frontend, cross-compiles the backend, stages
`build/win` and runs makensis. This is how the shipped installer was built.

Notes for the GNU toolchain:

- The executable links against `WebView2Loader.dll`; the build script copies it next
  to the executable and the installer bundles it. MSVC builds link it statically and
  do not need the file.
- The executable is linked with `+crt-static`, so no mingw runtime DLLs are needed.

## 4. Application updates (optional)

Automatic updates need a signing key pair and a server that hosts the update manifest
and the signed package.

```
npm run tauri signer generate -- -w ~/.tauri/gs-downloader.key
```

- Put the **public** key in `src-tauri/tauri.conf.json` under
  `plugins.updater.pubkey`, and set `plugins.updater.active` to `true`.
- Set `plugins.updater.endpoints` to the URL of your `latest.json`.
- Keep the private key out of the repository; provide it to the build as
  `TAURI_SIGNING_PRIVATE_KEY` (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`).

Until this is configured, Settings → Advanced → Check for updates reports that
updates are not configured for the build.

## 5. Code signing (recommended for distribution)

The installer produced by the scripts is not signed. Sign
`GS-Downloader-Setup-<version>-x64.exe` with `signtool sign /fd SHA256 /tr
http://timestamp.digicert.com /td SHA256 /f cert.pfx ...` before distributing it, so
Windows SmartScreen does not warn users.

## FFmpeg build and licence

The lock file pins the BtbN `win64-gpl` build of FFmpeg 8.1, which is configured with
`--enable-gpl` and includes libx264. Distributing it carries GPL obligations. If that
does not suit your distribution, replace the two files in `src-tauri/tools/` with an
LGPL build and update `tools.lock.json`; the converter then needs an encoder that the
build provides (the planner asks for `libx264` for MP4/MOV/AVI/MKV).

## Development

```
npm ci
npm run tauri:dev            # runs the desktop app with hot reload
npm run typecheck            # TypeScript
npm test                     # interface unit tests (Vitest)
cd src-tauri
cargo test -p gs-core        # engine tests
```

The media-engine tests need a yt-dlp executable:

```
GS_TEST_YTDLP=/path/to/yt-dlp cargo test -p gs-core --test media_engine
```

## Release checklist

1. Update the version in `package.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json`.
2. Run the full test suite.
3. Build the installer and sign it.
4. Upload the installer and a source archive to the distribution location.
