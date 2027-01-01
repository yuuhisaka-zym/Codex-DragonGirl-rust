!include FileFunc.nsh
Var dgUpdate
Var dgLock

; Only /S with the two per-click events may ask the pet to exit.
; VERSION is compiled into this installer, not supplied on the command line.
Function DgAwaitParent
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/DGUPDATE=" $1
  IfErrors normal
  IfSilent 0 refused
  ${GetOptions} $0 "/DGTOKEN=" $2
  IfErrors refused
  StrLen $3 $2
  StrCmp $3 32 0 refused
  StrCpy $3 "Local\DragonGirlRust.Update.$1.$2.${VERSION}"
  System::Call 'kernel32::OpenEventW(i 2, i 0, w "$3.ready") p .r4'
  StrCmp $4 0 refused
  System::Call 'kernel32::OpenEventW(i 0x100000, i 0, w "$3.go") p .r5'
  StrCmp $5 0 refused
  System::Call 'kernel32::OpenProcess(i 0x100000, i 0, i r1) p .r6'
  StrCmp $6 0 refused
!ifdef TEST_ID
  StrCpy $7 "${TEST_ROOT}\update.lock"
!else
  StrCpy $7 "$LOCALAPPDATA\io.github.yuuhisaka-zym.dragongirl-rust\update.lock"
!endif
  ; Block watcher launches while the parent releases its desktop lock.
  ; Windows also closes all handles if the installer exits early.
  System::Call 'kernel32::CreateFileW(w r7, i 0x40000000, i 0, p 0, i 4, i 0x80, p 0) p .r8'
  StrCmp $8 -1 refused
  StrCpy $dgLock $8
  System::Call 'kernel32::SetEvent(p r4) i .r9'
  StrCmp $9 0 refused
  System::Call 'kernel32::WaitForSingleObject(p r5, i 30000) i .r9'
  StrCmp $9 0 0 refused
  System::Call 'kernel32::WaitForSingleObject(p r6, i 60000) i .r9'
  StrCmp $9 0 0 refused
  System::Call 'kernel32::CloseHandle(p r4)'
  System::Call 'kernel32::CloseHandle(p r5)'
  System::Call 'kernel32::CloseHandle(p r6)'
  StrCpy $dgUpdate 1
  normal:
  ClearErrors
  Return
  refused:
  Call CleanStage
  SetErrorLevel 10
  Abort
FunctionEnd

Function DgRestartPet
  StrCmp $dgUpdate 1 0 doneRestart
  StrCpy $dgUpdate ""
  StrCpy $8 $dgLock
  System::Call 'kernel32::CloseHandle(p r8)'
!ifdef TEST_ID
  ; Verify the installed executable actually launches and renders. Integration
  ; mode uses only the disposable test profile supplied by Test-OneClick.ps1.
  ClearErrors
  ExecWait '"$INSTDIR\${EXE}" --integration-test' $9
  IfErrors doneRestart
  StrCmp $9 0 0 doneRestart
  FileOpen $8 "${TEST_ROOT}\restarted.txt" w
  FileWrite $8 "restarted"
  FileClose $8
!else
  ClearErrors
  Exec '"$INSTDIR\${EXE}" --dashboard'
  IfErrors 0 doneRestart
  System::Call 'user32::MessageBoxW(p 0, w "更新已经安装，请从开始菜单重新打开大肥龙 Rust。", w "大肥龙 Rust", i 48)'
!endif
  doneRestart:
FunctionEnd

Function DgFailed
  StrCmp $dgUpdate 1 0 doneFailed
!ifndef TEST_ID
  System::Call 'user32::MessageBoxW(p 0, w "安装未完成。关闭此提示后会重新打开原来的挂件，请检查文件占用和磁盘空间后重试。", w "大肥龙 Rust · 更新未完成", i 48)'
!endif
  Call DgRestartPet
  doneFailed:
FunctionEnd
