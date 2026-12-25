Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
SetCompressorDictSize 32
!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinVer.nsh

!define APP "大肥龙 Rust"
!define EXE "DragonGirl-Rust.exe"
!define RUN_NAME "Codex DragonGirl Rust Startup"
!define WEBVIEW "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!ifdef TEST_ID
  ; The test build cannot reach the production install, shortcuts or login key.
  !define HOME "${TEST_ROOT}\app"
  !define DESKTOP_LINK "${TEST_ROOT}\Desktop.lnk"
  !define START_LINK "${TEST_ROOT}\StartMenu.lnk"
  !define ARP "Software\DragonGirlRustInstallerTests\${TEST_ID}\Uninstall"
  !define RUN "Software\DragonGirlRustInstallerTests\${TEST_ID}\Run"
!else
  !define HOME "$LOCALAPPDATA\Programs\DragonGirl-Rust"
  !define DESKTOP_LINK "$DESKTOP\${APP}.lnk"
  !define START_LINK "$SMPROGRAMS\${APP}.lnk"
  !define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\DragonGirl-Rust"
  !define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!endif

Name "${APP} V${VERSION}"
OutFile "${OUTPUT}"
InstallDir "${HOME}"
BrandingText "${APP}  V${VERSION}"
VIProductVersion "${VERSION}.0"
!ifdef TEST_ID
VIAddVersionKey /LANG=2052 "InternalName" "DragonGirlInstallerTest-${TEST_ID}"
!endif
VIAddVersionKey /LANG=2052 "ProductName" "${APP}"
VIAddVersionKey /LANG=2052 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "FileDescription" "${APP} 安装程序"
VIAddVersionKey /LANG=2052 "LegalCopyright" "项目与素材来源见 ASSETS.md"
!define MUI_ICON "..\icons\icon.ico"
!define MUI_UNICON "..\icons\icon.ico"
!define MUI_WELCOMEPAGE_TITLE "安装大肥龙 Rust V${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "安装后可从桌面或开始菜单打开大肥龙。首次启动时，挂件会跟随 Codex 窗口。$\r$\n$\r$\n仅为当前 Windows 用户安装。若缺少 WebView2，将通过微软安装程序联网补装。$\r$\n$\r$\n升级前请从托盘退出大肥龙。已有设置和账本会保留。"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_PARAMETERS "--dashboard"
!define MUI_FINISHPAGE_RUN_TEXT "打开大肥龙和管理页"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Var pausedWatcher

!macro Init PREFIX
Function ${PREFIX}.onInit
  SetShellVarContext current
  SetRegView 64
  StrCpy $INSTDIR "${HOME}"
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "请使用 64 位 Windows 10 或更新的系统。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
FunctionEnd
!macroend
!insertmacro Init ""
!insertmacro Init "un"

; Inspect the 32-bit EdgeUpdate keys, including per-user installs.
Function DetectWebView
  SetRegView 32
  ReadRegStr $0 HKLM "${WEBVIEW}" "pv"
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW}" "pv"
  ${EndIf}
  SetRegView 64
  ${If} $0 == "0.0.0.0"
    StrCpy $0 ""
  ${EndIf}
FunctionEnd

Function EnsureWebView
  Call DetectWebView
  ${If} $0 != ""
    Return
  ${EndIf}
!ifndef TEST_ID
  DetailPrint "正在安装 Microsoft Edge WebView2 运行时…"
  InitPluginsDir
  File "/oname=$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" "${BOOTSTRAP}"
  ExecWait '"$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" /silent /install' $1
  Call DetectWebView
!endif
  ${If} $0 == ""
    MessageBox MB_ICONSTOP "未检测到 WebView2 运行时。请检查网络，或先安装微软 WebView2 运行时再重试。" /SD IDOK
    SetErrorLevel 3
    Abort
  ${EndIf}
FunctionEnd

; The helper exits when its own startup value disappears. Never kill a
; process by name or alter a command registered from a different path.
!macro InitUpgrade PREFIX
Function ${PREFIX}ResumeWatcher
  ${If} $pausedWatcher != ""
    ReadRegStr $0 HKCU "${RUN}" "${RUN_NAME}"
    ${If} $0 == ""
      WriteRegStr HKCU "${RUN}" "${RUN_NAME}" "$pausedWatcher"
!ifndef TEST_ID
      IfFileExists "$INSTDIR\${EXE}" 0 +2
        Exec '"$INSTDIR\${EXE}" --watch-codex'
!endif
    ${EndIf}
    StrCpy $pausedWatcher ""
  ${EndIf}
FunctionEnd

Function ${PREFIX}AwaitExit
  ReadRegStr $0 HKCU "${RUN}" "${RUN_NAME}"
  ${If} $0 == '"$INSTDIR\${EXE}" --watch-codex'
    StrCpy $pausedWatcher $0
    DeleteRegValue HKCU "${RUN}" "${RUN_NAME}"
    Sleep 2200
  ${EndIf}
  retry:
  IfFileExists "$INSTDIR\${EXE}" 0 done
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\${EXE}", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p .r0'
  ${If} $0 == -1
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "无法更新程序文件。请从托盘退出大肥龙 Rust，再点击重试。" /SD IDCANCEL IDRETRY retry
    Call ${PREFIX}ResumeWatcher
    SetErrorLevel 4
    Abort
  ${EndIf}
  System::Call 'kernel32::CloseHandle(p r0)'
  done:
FunctionEnd

!macroend
!insertmacro InitUpgrade ""
!insertmacro InitUpgrade "un."

Function .onInstFailed
  Call ResumeWatcher
FunctionEnd

Function un.onUninstFailed
  Call un.ResumeWatcher
FunctionEnd

Section "大肥龙 Rust"
  Call EnsureWebView
  Call AwaitExit
  SetOutPath "$INSTDIR"
  File "${PAYLOAD}\${EXE}"
  File "${PAYLOAD}\import-legacy.exe"
  File "${PAYLOAD}\Offline-Demo.cmd"
  File "${PAYLOAD}\README.md"
  File "${PAYLOAD}\ASSETS.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "${DESKTOP_LINK}" "$INSTDIR\${EXE}"
  CreateShortcut "${START_LINK}" "$INSTDIR\${EXE}" "--dashboard"
  WriteRegStr HKCU "${ARP}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${SIZE_KB}
  Call ResumeWatcher
SectionEnd

Section "Uninstall"
  ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
  ${If} $0 != "$INSTDIR"
    SetErrorLevel 5
    Abort
  ${EndIf}
  Call un.AwaitExit
  ClearErrors
  Delete "$INSTDIR\${EXE}"
  IfErrors 0 +4
    Call un.ResumeWatcher
    SetErrorLevel 6
    Abort
  ReadRegStr $0 HKCU "${RUN}" "${RUN_NAME}"
  ${If} $0 == '"$INSTDIR\${EXE}" --dg-startup=login'
    DeleteRegValue HKCU "${RUN}" "${RUN_NAME}"
  ${EndIf}
  Delete "${DESKTOP_LINK}"
  Delete "${START_LINK}"
  Delete "$INSTDIR\import-legacy.exe"
  Delete "$INSTDIR\Offline-Demo.cmd"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\ASSETS.md"
  Delete "$INSTDIR\Uninstall.exe"
  DeleteRegKey HKCU "${ARP}"
  RMDir "$INSTDIR"
SectionEnd
