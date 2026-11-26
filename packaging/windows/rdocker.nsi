Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh

!ifdef QA_BUILD
  !define PRODUCT "rdocker Desktop QA"
  !define DISTRO "rdocker-installer-qa"
  !define ENGINE_DIR "$INSTDIR\engine"
  !define ENGINE_FLAGS "-ExistingWslOnly"
!else
  !define PRODUCT "rdocker Desktop"
  !define DISTRO "rdocker-engine"
  !define ENGINE_DIR "$LOCALAPPDATA\rdocker\engine"
  !define ENGINE_FLAGS ""
!endif

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\rdocker"
Name "${PRODUCT}"
OutFile "${SETUP_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT}"
ShowInstDetails show

!define MUI_WELCOMEPAGE_TEXT "Setup creates a private WSL 2 distribution for Docker Engine, Compose and Buildx. The first installation needs an internet connection. Windows may request administrator access to enable WSL."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\rdocker-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open rdocker Desktop"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP "This installer requires 64-bit Windows on an x64 processor." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd

Section "rdocker Desktop"
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "Install-Engine.ps1"
  File "configure-engine.sh"
  File "managed-client.sh"
  File "rdocker-engine.service"
  File "rdocker-engine.conf"
  File "start-engine.sh"
  File /oname=rdocker-linux "${LINUX_CLIENT}"

  StrCpy $0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$0" +2
    StrCpy $0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  DetailPrint "Preparing the WSL engine. Downloads can take several minutes."
  nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\Install-Engine.ps1" -InstallDirectory "$INSTDIR" -EngineDirectory "${ENGINE_DIR}" -Distribution "${DISTRO}" ${ENGINE_FLAGS}'
  Pop $1
  ${If} $1 == "3010"
    MessageBox MB_ICONINFORMATION "Restart Windows to finish enabling WSL, then run this installer again." /SD IDOK
    SetErrorLevel 3010
    Abort
  ${ElseIf} $1 != "0"
    MessageBox MB_ICONSTOP "The engine setup failed ($1). See $INSTDIR\setup.log, then run setup again to retry." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}

  SetOutPath "$INSTDIR"
  File /oname=rdocker-desktop.exe "${WINDOWS_APP}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  !ifndef QA_BUILD
    CreateShortcut "$SMPROGRAMS\rdocker Desktop.lnk" "$INSTDIR\rdocker-desktop.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\rdocker-desktop.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  !endif
SectionEnd

Section "Uninstall"
  !ifndef QA_BUILD
    Delete "$SMPROGRAMS\rdocker Desktop.lnk"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
  !endif
  Delete "$INSTDIR\rdocker-desktop.exe"
  Delete "$INSTDIR\rdocker-desktop.connection.json"
  Delete "$INSTDIR\setup.log"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
