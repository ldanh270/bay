Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinMessages.nsh
!include nsDialogs.nsh

!ifdef QA_BUILD
  !define PRODUCT "Bay Desktop QA"
  !define DISTRO "bay-installer-qa"
  !define ENGINE_DIR "$INSTDIR\engine"
  !define ENGINE_FLAGS "-ExistingWslOnly"
  !define PATH_FLAGS '-RegistryKey "Software\bay\InstallerQA\Environment"'
!else
  !define PRODUCT "Bay Desktop"
  !define DISTRO "bay"
  !define ENGINE_DIR "$LOCALAPPDATA\bay\engine"
  !define ENGINE_FLAGS ""
  !define PATH_FLAGS ""
!endif

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\bay"
Name "${PRODUCT}"
OutFile "${SETUP_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT}"
ShowInstDetails show
Var PathStatus

!define MUI_WELCOMEPAGE_TEXT "Setup creates a private WSL 2 distribution for bay, bayd and Youki. The first installation needs an internet connection. Windows may request administrator access to enable WSL."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\bay-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Bay Desktop"
!define MUI_FINISHPAGE_TEXT "Bay Desktop is installed.$\r$\n$\r$\n$PathStatus"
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
      StrCpy $2 "bayd or Youki could not be configured. Check the log for the failing package or WSL command, then rerun Setup."
      ${Break}
    ${Case} 27
      StrCpy $2 "The private bay engine did not start. Check the service error in the log, then rerun Setup."
      ${Break}
    ${Case} 28
      StrCpy $2 "Setup could not save the Desktop and CLI connection settings. Check that you can write to the install folder, then rerun Setup."
      ${Break}
    ${Case} 29
      StrCpy $2 "The selected install folder is already assigned to another bay distribution. Choose a separate folder for ${PRODUCT}."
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
  !insertmacro MUI_HEADER_TEXT "Uninstall Bay Desktop" "Review what remains on this PC."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${NSD_CreateLabel} 0 0 100% 25u "Uninstall removes Bay Desktop, the Windows CLI, and their Start menu shortcuts."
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

Section "Bay Desktop"
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "Install-Engine.ps1"
  File "configure-engine.sh"
  File "managed-client.sh"
  File "bay.service"
  File "bay-runtime.conf"
  File "bay-user.conf"
  File "bay-dbus.conf"
  File "start-engine.sh"
  File /oname=bay-linux "${LINUX_CLIENT}"
  File /oname=bayd-linux "${LINUX_DAEMON}"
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

  DetailPrint "Install Bay Desktop and the Windows CLI"
  SetOutPath "$INSTDIR"
  File /oname=bay-desktop.exe "${WINDOWS_APP}"
  File /oname=bay.exe "${WINDOWS_CLIENT}"
  File /oname=youki-LICENSE "${YOUKI_LICENSE}"
  File "Open-Bay-PowerShell.cmd"
  File "Update-UserPath.ps1"
  File "Update-CliShim.ps1"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  !ifndef QA_BUILD
    DetailPrint "Register Start menu shortcuts and Installed apps"
    CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\bay-desktop.exe"
    CreateShortcut "$SMPROGRAMS\Bay PowerShell.lnk" "$INSTDIR\Open-Bay-PowerShell.cmd"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\bay-desktop.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  !endif

  DetailPrint "Add the Windows CLI to your user PATH"
  nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-UserPath.ps1" -InstallDirectory "$INSTDIR" -Prepend ${PATH_FLAGS}'
  Pop $1
  !ifndef QA_BUILD
    DetailPrint "Register immediate bay CLI shim"
    nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-CliShim.ps1" -InstallDirectory "$INSTDIR"'
    Pop $2
  !endif
  ${If} $1 == "0"
    !ifndef QA_BUILD
      SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=1000
      ${If} $2 == "0"
        StrCpy $PathStatus "Bay CLI (bay) is ready to use in existing and new terminals, or open Bay PowerShell from the Start menu."
      ${Else}
        StrCpy $PathStatus "Open Bay PowerShell from the Start menu, or open a new terminal application to run bay in your usual shell."
      ${EndIf}
    !else
      StrCpy $PathStatus "Open Bay PowerShell from the Start menu, or open a new terminal application to run bay in your usual shell."
    !endif
  ${Else}
    DetailPrint "Windows PATH could not be updated ($1). The desktop and the Bay PowerShell launcher are available."
    StrCpy $PathStatus "Windows PATH could not be updated. Open Bay PowerShell from the Start menu or run Open-Bay-PowerShell.cmd in the install folder. See setup.log and rerun Setup to retry."
  ${EndIf}
SectionEnd

Section "Uninstall"
  StrCpy $0 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$0" +2
    StrCpy $0 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-UserPath.ps1" -InstallDirectory "$INSTDIR" ${PATH_FLAGS} -Remove'
  Pop $1
  ${If} $1 != "0"
    MessageBox MB_ICONSTOP "Could not remove bay from your Windows PATH. Remove '$INSTDIR' from your user Path in Windows Environment Variables, then try again." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  !ifndef QA_BUILD
    ${If} ${FileExists} "$INSTDIR\Update-CliShim.ps1"
      nsExec::ExecToLog '"$0" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\Update-CliShim.ps1" -InstallDirectory "$INSTDIR" -Remove'
      Pop $1
      ${If} $1 != "0"
        MessageBox MB_ICONSTOP "Could not remove the bay CLI shim. Close any running bay command and delete '$LOCALAPPDATA\Microsoft\WindowsApps\bay.exe' if it remains." /SD IDOK
      ${EndIf}
    ${EndIf}
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=1000
    Delete "$SMPROGRAMS\${PRODUCT}.lnk"
    Delete "$SMPROGRAMS\Bay PowerShell.lnk"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
  !endif
  Delete "$INSTDIR\bay-desktop.exe"
  Delete "$INSTDIR\Open-Bay-PowerShell.cmd"
  Delete "$INSTDIR\Update-UserPath.ps1"
  Delete "$INSTDIR\Update-CliShim.ps1"
  Delete "$INSTDIR\bay.shim-registered"
  Delete "$INSTDIR\bay.exe"
  Delete "$INSTDIR\youki-LICENSE"
  Delete "$INSTDIR\bay.wsl-distro"
  Delete "$INSTDIR\bay-desktop.connection.json"
  Delete "$INSTDIR\setup.log"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
