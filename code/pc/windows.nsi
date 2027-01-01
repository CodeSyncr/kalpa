; The Windows installer: for the person who runs it, so it needs no administrator.
Unicode true
!include MUI2.nsh
!include x64.nsh
!include WinVer.nsh
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\KalpaCode"
Name "Kalpa Code"
OutFile "${TO}"
InstallDir "$LOCALAPPDATA\Programs\Kalpa Code"
InstallDirRegKey HKCU "Software\Kalpa Code" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Kalpa Code"
VIAddVersionKey "FileDescription" "Installs Kalpa Code"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Kalpa"
!define MUI_ICON "${FROM}/kalpa-code.ico"
!define MUI_UNICON "${FROM}/kalpa-code.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\kalpa-code.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Kalpa Code"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE English

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Kalpa Code needs 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "Kalpa Code needs Windows 10 or later." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

; Files that are in use can't be replaced.
!macro CLOSED un
Function ${un}Closed
  again:
  IfFileExists "$INSTDIR\kalpa-code.exe" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\kalpa-code.exe" a
  IfErrors 0 free
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Kalpa Code is open. Close it, then choose Retry." /SD IDCANCEL IDRETRY again
  Abort
  free:
  FileClose $0
  done:
FunctionEnd
!macroend
!insertmacro CLOSED ""
!insertmacro CLOSED "un."

Section "Kalpa Code" Main
  SectionIn RO
  Call Closed
  SetOutPath "$INSTDIR"
  ; What an older version had and this one doesn't.
  RMDir /r "$INSTDIR\assets"
  File "${FROM}/kalpa-code.exe"
  File /r "${FROM}/assets"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Kalpa Code.lnk" "$INSTDIR\kalpa-code.exe"
  WriteRegStr HKCU "Software\Kalpa Code" "Folder" "$INSTDIR"
  WriteRegStr HKCU "Software\Classes\kalpacode" "" "URL:Kalpa Code"
  WriteRegStr HKCU "Software\Classes\kalpacode" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\kalpacode\shell\open\command" "" '"$INSTDIR\kalpa-code.exe" "%1"'
  WriteRegStr HKCU "${KEY}" "DisplayName" "Kalpa Code"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\kalpa-code.exe"
  WriteRegStr HKCU "${KEY}" "Publisher" "Kalpa"
  WriteRegStr HKCU "${KEY}" "URLInfoAbout" "https://kalpa.nimbusgo.space/code"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" ${KB}
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd
Section "Shortcut on the desktop" Desk
  CreateShortcut "$DESKTOP\Kalpa Code.lnk" "$INSTDIR\kalpa-code.exe"
SectionEnd
Section "Open with Kalpa Code, in the menu of files and folders" Menu
  !macro WITH what arg
    WriteRegStr HKCU "Software\Classes\${what}\shell\KalpaCode" "" "Open with Kalpa Code"
    WriteRegStr HKCU "Software\Classes\${what}\shell\KalpaCode" "Icon" "$INSTDIR\kalpa-code.exe"
    WriteRegStr HKCU "Software\Classes\${what}\shell\KalpaCode\command" "" '"$INSTDIR\kalpa-code.exe" "${arg}"'
  !macroend
  !insertmacro WITH "*" "%1"
  !insertmacro WITH "Directory" "%1"
  !insertmacro WITH "Directory\Background" "%V"
SectionEnd

Section "Uninstall"
  Call un.Closed
  RMDir /r "$INSTDIR\assets"
  Delete "$INSTDIR\kalpa-code.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Kalpa Code.lnk"
  Delete "$DESKTOP\Kalpa Code.lnk"
  DeleteRegKey HKCU "Software\Classes\kalpacode"
  DeleteRegKey HKCU "Software\Classes\*\shell\KalpaCode"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\KalpaCode"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\KalpaCode"
  DeleteRegKey HKCU "Software\Kalpa Code"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
