#!/usr/bin/env bash
# Builds GS Downloader for Windows from Linux (or any host with a mingw-w64 toolchain):
#   1. fetches and verifies the Windows media tools,
#   2. builds the frontend,
#   3. cross-compiles the Rust backend (x86_64-pc-windows-gnu, release),
#   4. stages the application layout,
#   5. compiles the NSIS installer.
#
# Requirements: Node.js 22+, Rust with the x86_64-pc-windows-gnu target, a mingw-w64
# toolchain (x86_64-w64-mingw32-gcc) and NSIS (makensis).
#
# Environment:
#   CARGO_TARGET_DIR   where Cargo writes build output (default: src-tauri/target)
#   BUILD_DIR          staging directory for the installer input (default: build/win)
#   OUT_DIR            where the installer is written (default: dist)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET=x86_64-pc-windows-gnu
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/src-tauri/target}"
BUILD_DIR="${BUILD_DIR:-$ROOT/build/win}"
OUT_DIR="${OUT_DIR:-$ROOT/dist}"
VERSION="$(node -p "require('$ROOT/package.json').version")"

echo "==> Fetching Windows tools"
node "$ROOT/scripts/fetch-tools.mjs" --out "$ROOT/src-tauri/tools"

echo "==> Building the frontend"
(cd "$ROOT" && npm ci && npm run build)

echo "==> Cross-compiling the backend"
(cd "$ROOT/src-tauri" && cargo build --release --target "$TARGET" -p gs-downloader --features tauri/custom-protocol)

echo "==> Staging $BUILD_DIR"
rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR/tools" "$OUT_DIR"
cp "$TARGET_DIR/$TARGET/release/gs-downloader.exe" "$BUILD_DIR/"
# The GNU build links against the WebView2 loader DLL; it is not embedded.
if [ -f "$TARGET_DIR/$TARGET/release/WebView2Loader.dll" ]; then
  cp "$TARGET_DIR/$TARGET/release/WebView2Loader.dll" "$BUILD_DIR/"
fi
cp "$ROOT/src-tauri/tools/"*.exe "$BUILD_DIR/tools/"
# The executable is linked statically against the mingw runtime; if a toolchain leaves
# DLL imports behind, copy them next to the executable so the installer bundles them.
for dll in libgcc_s_seh-1.dll libstdc++-6.dll libwinpthread-1.dll; do
  if command -v x86_64-w64-mingw32-gcc-posix >/dev/null 2>&1; then
    dir="$(x86_64-w64-mingw32-gcc-posix -print-file-name="$dll")"
    if [ -f "$dir" ]; then cp "$dir" "$BUILD_DIR/"; fi
  fi
done

echo "==> Compiling the installer"
makensis -V2 \
  -DAPP_VERSION="$VERSION" \
  -DBUILD_DIR="$BUILD_DIR" \
  -DOUT_FILE="$OUT_DIR/GS-Downloader-Setup-$VERSION-x64.exe" \
  "$ROOT/installer/gs-downloader.nsi"

echo "==> Done: $OUT_DIR/GS-Downloader-Setup-$VERSION-x64.exe"
