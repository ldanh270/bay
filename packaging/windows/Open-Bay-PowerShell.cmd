@echo off
setlocal
set "BAY_LAUNCHER_DIR=%~dp0"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoExit -Command "$installDir = $env:BAY_LAUNCHER_DIR; if ($installDir.Contains(';')) { Set-Alias bay (Join-Path $installDir 'bay.exe') } else { $env:Path = $installDir + ';' + $env:Path }"
