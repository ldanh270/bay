@echo off
setlocal
set "RDOCKER_LAUNCHER_DIR=%~dp0"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoExit -Command "$installDir = $env:RDOCKER_LAUNCHER_DIR; if ($installDir.Contains(';')) { Set-Alias rdocker (Join-Path $installDir 'rdocker.exe') } else { $env:Path = $installDir + ';' + $env:Path }"
