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

Function .onInit
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\GitHub Runner Manager"
FunctionEnd

Section "Desktop and CLI"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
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
