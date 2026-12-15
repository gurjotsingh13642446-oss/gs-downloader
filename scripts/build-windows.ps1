# Builds GS Downloader for Windows on Windows (native toolchain) and compiles the
# NSIS installer. Requires: Node.js 22+, Rust (MSVC or GNU toolchain), NSIS.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#
# NOTE: this script has not been executed by the author (the reference build was made
# on Linux with scripts/build-windows.sh); treat it as a starting point.
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$BuildDir = Join-Path $Root 'build\win'
$OutDir = Join-Path $Root 'dist'
$Version = (Get-Content (Join-Path $Root 'package.json') | ConvertFrom-Json).version

Write-Host '==> Fetching Windows tools'
node (Join-Path $Root 'scripts\fetch-tools.mjs') --out (Join-Path $Root 'src-tauri\tools')

Write-Host '==> Building the frontend'
Push-Location $Root
npm ci
npm run build
Pop-Location

Write-Host '==> Building the backend'
Push-Location (Join-Path $Root 'src-tauri')
cargo build --release -p gs-downloader --features tauri/custom-protocol
Pop-Location

Write-Host '==> Staging'
if (Test-Path $BuildDir) { Remove-Item $BuildDir -Recurse -Force }
New-Item -ItemType Directory -Path (Join-Path $BuildDir 'tools') -Force | Out-Null
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$exe = Get-ChildItem -Path (Join-Path $Root 'src-tauri\target\release') -Filter 'gs-downloader.exe' -Recurse | Select-Object -First 1
Copy-Item $exe.FullName $BuildDir
$loader = Join-Path $exe.DirectoryName 'WebView2Loader.dll'
if (Test-Path $loader) { Copy-Item $loader $BuildDir }
Copy-Item (Join-Path $Root 'src-tauri\tools\*.exe') (Join-Path $BuildDir 'tools')

Write-Host '==> Compiling the installer'
$installer = Join-Path $OutDir "GS-Downloader-Setup-$Version-x64.exe"
makensis /V2 /DAPP_VERSION=$Version /DBUILD_DIR=$BuildDir /DOUT_FILE=$installer (Join-Path $Root 'installer\gs-downloader.nsi')
Write-Host "==> Done: $installer"
