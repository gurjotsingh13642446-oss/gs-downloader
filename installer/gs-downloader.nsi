; GS Downloader installer for Windows (NSIS 3, Unicode, 64-bit).
;
; Compile with:
;   makensis -DAPP_VERSION=1.0.0 -DBUILD_DIR=..\build\win -DOUT_FILE=..\dist\GS-Downloader-Setup-1.0.0-x64.exe installer\gs-downloader.nsi
;
; BUILD_DIR must contain gs-downloader.exe, WebView2Loader.dll, any other DLLs the
; executable needs, and tools\{yt-dlp,ffmpeg,ffprobe}.exe.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "1.0.0"
!endif
!ifndef BUILD_DIR
  !define BUILD_DIR "..\build\win"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\dist\GS-Downloader-Setup-${APP_VERSION}-x64.exe"
!endif

!define APP_NAME "GS Downloader"
!define APP_EXE "gs-downloader.exe"
!define APP_KEY "GS Downloader"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\GS Downloader"
!define WV2_KEY "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!define DATA_DIR "com.gsdownloader.app"
!define WV2_URL "https://developer.microsoft.com/microsoft-edge/webview2/"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$PROGRAMFILES64\GS Downloader"
InstallDirRegKey HKLM "Software\${APP_KEY}" "InstallDir"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUninstDetails show

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey /LANG=1033 "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=1033 "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey /LANG=1033 "CompanyName" "GS Downloader"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (c) 2026 GS Downloader"
VIAddVersionKey /LANG=1033 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${APP_VERSION}"

!define MUI_ICON "..\src-tauri\icons\icon.ico"
!define MUI_UNICON "..\src-tauri\icons\icon.ico"
!define MUI_ABORTWARNING
; The checkbox needs MUI_FINISHPAGE_RUN; the value is unused because a function is given.
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APP_NAME}"
!define MUI_UNCONFIRMPAGE_TEXT_TOP "This removes ${APP_NAME} from this computer. Downloaded files are not deleted."

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

LangString DESC_SEC_APP ${LANG_ENGLISH} "The application and its media tools (yt-dlp, FFmpeg)."
LangString DESC_SEC_START ${LANG_ENGLISH} "Adds ${APP_NAME} to the Start menu."
LangString DESC_SEC_DESKTOP ${LANG_ENGLISH} "Adds a shortcut to the desktop."

; Starts the application as the signed-in user (the installer itself runs elevated).
Function LaunchApp
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APP_EXE}"'
FunctionEnd

Section "${APP_NAME}" SEC_APP
  SectionIn RO
  SetOutPath "$INSTDIR"

  ; Stop a running instance so its files can be replaced.
  nsExec::ExecToLog 'taskkill /F /IM ${APP_EXE} /T'
  Sleep 800

  File "${BUILD_DIR}\${APP_EXE}"
  ; The WebView2 loader the application links against (GNU toolchain builds).
  File /nonfatal "${BUILD_DIR}\WebView2Loader.dll"
  File /nonfatal "${BUILD_DIR}\*.dll"
  SetOutPath "$INSTDIR\tools"
  File "${BUILD_DIR}\tools\yt-dlp.exe"
  File "${BUILD_DIR}\tools\ffmpeg.exe"
  File "${BUILD_DIR}\tools\ffprobe.exe"
  SetOutPath "$INSTDIR"

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKLM "Software\${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "GS Downloader"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKLM "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINST_KEY}" "EstimatedSize" "$0"

  ; The interface is rendered by the Microsoft WebView2 runtime. Install it when missing.
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${WV2_KEY}" "pv"
  ${If} $0 == ""
    ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WV2_KEY}" "pv"
  ${EndIf}
  ${If} $0 == ""
    ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\${WV2_KEY}" "pv"
  ${EndIf}
  ${If} $0 == ""
    !if /FileExists "vendor\MicrosoftEdgeWebView2Setup.exe"
      DetailPrint "Installing the Microsoft WebView2 runtime..."
      SetOutPath "$TEMP"
      File "vendor\MicrosoftEdgeWebView2Setup.exe"
      SetOutPath "$INSTDIR"
      ExecWait '"$TEMP\MicrosoftEdgeWebView2Setup.exe" /silent /install' $1
      Delete "$TEMP\MicrosoftEdgeWebView2Setup.exe"
      ${If} $1 <> 0
        MessageBox MB_OK|MB_ICONEXCLAMATION "The WebView2 runtime could not be installed automatically (error $1).$\n$\n${APP_NAME} needs it to run. You can install it later from:$\n${WV2_URL}"
      ${EndIf}
    !else
      MessageBox MB_OK|MB_ICONEXCLAMATION "The WebView2 runtime was not found, and its installer is not bundled with this package.$\n$\n${APP_NAME} needs it to run. Install it from:$\n${WV2_URL}"
    !endif
  ${EndIf}
SectionEnd

Section "Start menu shortcut" SEC_START
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall.exe"
SectionEnd

Section "Desktop shortcut" SEC_DESKTOP
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_APP} $(DESC_SEC_APP)
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_START} $(DESC_SEC_START)
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} $(DESC_SEC_DESKTOP)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  nsExec::ExecToLog 'taskkill /F /IM ${APP_EXE} /T'
  Sleep 800

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\*.dll"
  Delete "$INSTDIR\tools\yt-dlp.exe"
  Delete "$INSTDIR\tools\ffmpeg.exe"
  Delete "$INSTDIR\tools\ffprobe.exe"
  RMDir "$INSTDIR\tools"
  RMDir "$INSTDIR"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  DeleteRegKey HKLM "${UNINST_KEY}"
  DeleteRegKey HKLM "Software\${APP_KEY}"

  MessageBox MB_YESNO|MB_ICONQUESTION "Also remove your settings, download queue and history?$\n$\nDownloaded files are not affected." /SD IDNO IDNO keep_data
    RMDir /r "$APPDATA\${DATA_DIR}"
    RMDir /r "$LOCALAPPDATA\${DATA_DIR}"
  keep_data:
SectionEnd
