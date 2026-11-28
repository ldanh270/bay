Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinMessages.nsh
!include nsDialogs.nsh

!ifdef QA_BUILD
  !define PRODUCT "rdocker Desktop Native QA"
  !define DISTRO "rdocker-native-installer-qa"
  !define ENGINE_DIR "$INSTDIR\engine"
  !define ENGINE_FLAGS "-ExistingWslOnly"
  !define PATH_FLAGS '-RegistryKey "Software\rdocker\InstallerNativeQA\Environment"'
!else
  !define PRODUCT "rdocker Desktop Native"
  !define DISTRO "rdocker-native"
  !define ENGINE_DIR "$LOCALAPPDATA\rdocker\native-engine"
  !define ENGINE_FLAGS ""
  !define PATH_FLAGS ""
!endif

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\rdocker-native"
Name "${PRODUCT}"
OutFile "${SETUP_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT}"
ShowInstDetails show
Var PathStatus

!define MUI_WELCOMEPAGE_TEXT "Setup creates a private WSL 2 distribution for rdocker, rdockerd and Youki. The first installation needs an internet connection. Windows may request administrator access to enable WSL."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\rdocker-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open rdocker Desktop"
!define MUI_FINISHPAGE_TEXT "rdocker Desktop is installed.$\r$\n$\r$\n$PathStatus"
!define MUI_FINISHPAGE_TEXT_LARGE
!insertmacro MUI_PAGE_FINISH
UninstPage custom un.ConfirmRemoval
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP "This installer requires 64-bit Windows on an x64 processor." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd

Function ShowEngineSetupError
  ${Switch} $1
    ${Case} 20
      StrCpy $2 "Setup could not write to the install folder. Choose a folder your Windows account can write to, then rerun Setup."
      ${Break}
    ${Case} 21
      StrCpy $2 "WSL 2 is unavailable. Check WSL with 'wsl --status' in PowerShell, or rerun Setup and allow Windows to enable WSL."
      ${Break}
    ${Case} 22
      StrCpy $2 "Ubuntu Base could not download. Check your internet or proxy settings, then rerun Setup."
      ${Break}
    ${Case} 23
      StrCpy $2 "The Ubuntu Base download failed its checksum check. Rerun Setup to download a fresh copy."
      ${Break}
    ${Case} 24
      StrCpy $2 "Setup could not create the private WSL distribution. Check that WSL 2 is available and the engine folder has free space, then rerun Setup."
      ${Break}
    ${Case} 25
      StrCpy $2 "Setup could not use the existing '${DISTRO}' WSL distribution. Check the registered location in the log. Back up the existing distribution before moving it or changing its registration."
      ${Break}
    ${Case} 26
      StrCpy $2 "rdockerd or Youki could not be configured. Check the log for the failing package or WSL command, then rerun Setup."
      ${Break}
    ${Case} 27
      StrCpy $2 "The private rdocker engine did not start. Check the service error in the log, then rerun Setup."
      ${Break}
    ${Case} 28
      StrCpy $2 "Setup could not save the Desktop and CLI connection settings. Check that you can write to the install folder, then rerun Setup."
      ${Break}
    ${Case} 29
      StrCpy $2 "The selected install folder is already assigned to another rdocker distribution. Choose a separate folder for ${PRODUCT}."
      ${Break}
    ${Default}
      StrCpy $2 "Setup could not prepare the private WSL engine. Check the setup details, then rerun Setup."
  ${EndSwitch}

  IfFileExists "$INSTDIR\setup.log" show_log
  MessageBox MB_ICONSTOP "$2$\r$\n$\r$\nSetup result: $1" /SD IDOK
  Return

  show_log:
  MessageBox MB_ICONSTOP|MB_YESNO|MB_DEFBUTTON2 "$2$\r$\n$\r$\nSetup result: $1$\r$\n$\r$\nOpen the setup log now?$\r$\n$INSTDIR\setup.log" /SD IDNO IDNO done
  ExecShell "open" "$SYSDIR\notepad.exe" '"$INSTDIR\setup.log"'
  done:
FunctionEnd

Function un.ConfirmRemoval
  !insertmacro MUI_HEADER_TEXT "Uninstall rdocker Desktop" "Review what remains on this PC."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${NSD_CreateLabel} 0 0 100% 25u "Uninstall removes rdocker Desktop, the Windows CLI, and their Start menu shortcuts."
  Pop $0
  ${NSD_CreateLabel} 0 26u 100% 28u "The WSL distribution '${DISTRO}' and its images, containers, and volumes stay on this PC for reuse. Its virtual disk is stored in:"
  Pop $0
  ${NSD_CreateText} 0 58u 100% 14u "${ENGINE_DIR}"
  Pop $0
  SendMessage $0 ${EM_SETREADONLY} 1 0
  ${NSD_CreateLink} 0 81u 100% 14u "Back up or remove the WSL distribution"
  Pop $0
  ${NSD_OnClick} $0 un.OpenWslDataGuide
  ${NSD_CreateLabel} 0 102u 100% 25u "Removing the WSL distribution also permanently removes its stored images, containers, and volumes."
  Pop $0

  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:Uninstall"
  nsDialogs::Show
FunctionEnd

Function un.OpenWslDataGuide
  Pop $0
  ExecShell "open" "https://learn.microsoft.com/windows/wsl/basic-commands#export-a-distribution"
FunctionEnd

Section "rdocker Desktop"
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "Install-Engine.ps1"
  File "configure-engine.sh"
  File "managed-client.sh"
  File "rdocker-native.service"
  File "rdocker-native-runtime.conf"
  File "rdocker-native-user.conf"
  File "rdocker-native-dbus.conf"
  File "start-engine.sh"
  File /oname=rdocker-linux "${LINUX_CLIENT}"
  File /oname=rdockerd-linux "${LINUX_DAEMON}"
  File /oname=youki "${YOUKI}"
  File /oname=youki-LICENSE "${YOUKI_LICENSE}"

  StrCpy $0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$0" +2
    StrCpy $0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  DetailPrint "Preparing the private WSL engine. Downloads can take several minutes."
  nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\Install-Engine.ps1" -InstallDirectory "$INSTDIR" -EngineDirectory "${ENGINE_DIR}" -Distribution "${DISTRO}" ${ENGINE_FLAGS}'
  Pop $1
  ${If} $1 == "3010"
    MessageBox MB_ICONINFORMATION "Restart Windows to finish enabling WSL, then run this installer again." /SD IDOK
    SetErrorLevel 3010
    Abort
  ${ElseIf} $1 != "0"
    Call ShowEngineSetupError
    SetErrorLevel 1
    Abort
  ${EndIf}

  DetailPrint "Install rdocker Desktop and the Windows CLI"
  SetOutPath "$INSTDIR"
  File /oname=rdocker-desktop.exe "${WINDOWS_APP}"
  File /oname=rdocker.exe "${WINDOWS_CLIENT}"
  File /oname=youki-LICENSE "${YOUKI_LICENSE}"
  File "Open-rdocker-PowerShell.cmd"
  File "Update-UserPath.ps1"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  !ifndef QA_BUILD
    DetailPrint "Register Start menu shortcuts and Installed apps"
    CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\rdocker-desktop.exe"
    CreateShortcut "$SMPROGRAMS\rdocker PowerShell Native.lnk" "$INSTDIR\Open-rdocker-PowerShell.cmd"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\rdocker-desktop.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  !endif

  DetailPrint "Add the Windows CLI to your user PATH"
  nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-UserPath.ps1" -InstallDirectory "$INSTDIR" -Prepend ${PATH_FLAGS}'
  Pop $1
  ${If} $1 == "0"
    !ifndef QA_BUILD
      SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=1000
    !endif
    StrCpy $PathStatus "Open rdocker PowerShell Native from the Start menu, or open a new terminal application to run rdocker in your usual shell."
  ${Else}
    DetailPrint "Windows PATH could not be updated ($1). The desktop and the rdocker PowerShell launcher are available."
    StrCpy $PathStatus "Windows PATH could not be updated. Open rdocker PowerShell Native from the Start menu or run Open-rdocker-PowerShell.cmd in the install folder. See setup.log and rerun Setup to retry."
  ${EndIf}
SectionEnd

Section "Uninstall"
  StrCpy $0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$0" +2
    StrCpy $0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-UserPath.ps1" -InstallDirectory "$INSTDIR" ${PATH_FLAGS} -Remove'
  Pop $1
  ${If} $1 != "0"
    MessageBox MB_ICONSTOP "Could not remove rdocker from your Windows PATH. Remove '$INSTDIR' from your user Path in Windows Environment Variables, then try again." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  !ifndef QA_BUILD
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=1000
    Delete "$SMPROGRAMS\${PRODUCT}.lnk"
    Delete "$SMPROGRAMS\rdocker PowerShell Native.lnk"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
  !endif
  Delete "$INSTDIR\rdocker-desktop.exe"
  Delete "$INSTDIR\Open-rdocker-PowerShell.cmd"
  Delete "$INSTDIR\Update-UserPath.ps1"
  Delete "$INSTDIR\rdocker.exe"
  Delete "$INSTDIR\youki-LICENSE"
  Delete "$INSTDIR\rdocker.wsl-distro"
  Delete "$INSTDIR\rdocker-desktop.connection.json"
  Delete "$INSTDIR\setup.log"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
