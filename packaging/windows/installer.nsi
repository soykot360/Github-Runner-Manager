Unicode true
RequestExecutionLevel user
CRCCheck force
SetCompressor /SOLID lzma
Name "GitHub Runner Manager"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\GitHub Runner Manager"
VIProductVersion "${NUMERIC_VERSION}"
VIAddVersionKey "ProductName" "GitHub Runner Manager"
VIAddVersionKey "CompanyName" "GitHub Runner Manager contributors"
VIAddVersionKey "LegalCopyright" "GitHub Runner Manager contributors"
VIAddVersionKey "FileDescription" "GitHub Runner Manager development preview installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!include "MUI2.nsh"
!insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\GitHubRunnerManager"

; The app keeps running in the notification area after its window is closed, and Windows can't
; replace a running program. A silent run is the app updating itself, which moves the files first.
!macro WAIT_FOR_QUIT
  IfSilent quit_done
  quit_check:
  ; The class earlier versions had; this one keeps it, so that their installers find it too.
  FindWindow $0 "WailsWebviewWindow" "GitHub Runner Manager"
  IntCmp $0 0 quit_done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "GitHub Runner Manager is running. Right-click its icon in the notification area, choose Quit, then choose Retry." IDRETRY quit_check
  Abort
  quit_done:
!macroend

Function .onInit
  !insertmacro WAIT_FOR_QUIT
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\GitHub Runner Manager"
FunctionEnd

Function un.onInit
  !insertmacro WAIT_FOR_QUIT
FunctionEnd

Section "Desktop and CLI"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ; Libraries of 0.1.1 and earlier; the programs hold them themselves now.
  Delete "$INSTDIR\libsqlcipher-*.dll"
  Delete "$INSTDIR\libcrypto-*.dll"
  Delete "$INSTDIR\libwinpthread-1.dll"
  Delete "$INSTDIR\native-windows.cdx.json"
  RMDir /r "$INSTDIR\licenses"
  File /r "${PAYLOAD}\*.*"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\GitHub Runner Manager.lnk" "$INSTDIR\ghrunner-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "GitHub Runner Manager"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\ghrunner-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  !include "${DELETE_PAYLOAD}"
  Delete "$SMPROGRAMS\GitHub Runner Manager.lnk"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\.ghrunner-previous"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
