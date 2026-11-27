# Runs the QA installer without opening a window or touching the live engine.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$installRoot = Join-Path $repo 'target/setup-qa'
$setup = Join-Path $repo 'target/setup/rdocker-setup-qa-x64.exe'
$desktop = Join-Path $installRoot 'rdocker-desktop.exe'
$windowsClient = Join-Path $installRoot 'rdocker.exe'
$pathMarker = Join-Path $installRoot 'rdocker.path-registered'
$profile = Join-Path $installRoot 'rdocker-desktop.connection.json'
$fixture = Join-Path $repo 'tests/compat/compose'
$distribution = 'rdocker-installer-qa'
$project = "rdocker-installer-smoke-$PID"
$pathKey = 'Software\rdocker\InstallerQA\Environment'
$originalPath = '%SystemRoot%\System32'

function Get-QAPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($pathKey)
    try {
        $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    } finally {
        $key.Dispose()
    }
}

function Install-QA([string]$ExpectedPath = "$originalPath;$installRoot") {
    $process = Start-Process -FilePath $setup -ArgumentList "/S /D=$installRoot" `
        -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "QA setup failed. See $installRoot/setup.log." }
    if ((Get-QAPath) -ne $ExpectedPath) {
        throw 'Setup did not preserve the expected QA PATH entries.'
    }
}

function Invoke-Client([string[]]$Arguments) {
    $savedPath = $env:Path
    Push-Location $fixture
    try {
        $env:Path = "$( [Environment]::ExpandEnvironmentVariables((Get-QAPath)) );$savedPath"
        $resolved = Get-Command rdocker.exe -CommandType Application -All | Select-Object -First 1
        if ($resolved.Source -ne $windowsClient) {
            throw 'PATH did not resolve the CLI installed by QA Setup.'
        }
        & $windowsClient @Arguments
        if ($LASTEXITCODE -ne 0) { throw "QA engine command failed: $Arguments" }
    } finally {
        $env:Path = $savedPath
        Pop-Location
    }
}

$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($pathKey)
try { $key.SetValue('Path', $originalPath, [Microsoft.Win32.RegistryValueKind]::ExpandString) }
finally { $key.Dispose() }

# A directory in place of the ownership marker prevents PATH registration.
# Setup should still leave the app, launcher and uninstaller usable.
if (!(Test-Path -LiteralPath $pathMarker)) {
    New-Item -ItemType Directory -Path $pathMarker -Force | Out-Null
    try {
        Install-QA -ExpectedPath $originalPath
        foreach ($file in @($desktop, $windowsClient, (Join-Path $installRoot 'Open-rdocker-PowerShell.cmd'),
            (Join-Path $installRoot 'uninstall.exe'))) {
            if (!(Test-Path -LiteralPath $file -PathType Leaf)) {
                throw "PATH registration failure left the install incomplete. Missing $file."
            }
        }
        if (!(Select-String -LiteralPath (Join-Path $installRoot 'setup.log') -SimpleMatch 'PATH registration failed:')) {
            throw 'Setup did not record the PATH registration failure in setup.log.'
        }
    } finally {
        Remove-Item -LiteralPath $pathMarker
    }
}

Install-QA
$help = & $windowsClient --help
if ($LASTEXITCODE -ne 0 -or ($help -join "`n") -notmatch '--wsl-status') {
    throw 'The Windows client did not provide local help with a WSL diagnostic.'
}
$connection = Get-Content -LiteralPath $profile -Raw | ConvertFrom-Json
if ($connection.distro -ne $distribution) { throw 'QA setup configured an unexpected distribution.' }
& wsl.exe --terminate $distribution
if ($LASTEXITCODE -ne 0) { throw 'Could not stop the QA distribution before testing the installed engine.' }

$start = New-Object Diagnostics.ProcessStartInfo
$start.FileName = (Get-Command wsl.exe).Source
$start.Arguments = "--distribution $distribution --user rdocker --cd / --exec /bin/cat"
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$session = [Diagnostics.Process]::Start($start)

$compose = @('compose', '--project-name', $project, '--file', 'build.yaml')
try {
    Invoke-Client ($compose + @('config', '--quiet'))
    $security = Invoke-Client @('info', '--format', '{{json .SecurityOptions}}')
    if ($security -notmatch 'name=rootless') { throw 'The QA engine is not running rootless.' }
    Invoke-Client @('compose', 'version')
    Invoke-Client @('buildx', 'version')
    Invoke-Client ($compose + @('up', '-d', '--build', '--wait', '--wait-timeout', '30'))
    $id = Invoke-Client ($compose + @('ps', '-q'))
    if (!$id) { throw 'Compose did not start a container.' }
    $logs = (Invoke-Client ($compose + @('logs', '--no-color'))) -join "`n"
    if ($logs -notmatch 'rdocker-built') {
        throw 'The Compose image did not produce the expected output.'
    }

    Install-QA
    if ((Invoke-Client ($compose + @('ps', '-q'))) -ne $id) {
        throw 'Reinstall changed the running Compose project.'
    }
} finally {
    try {
        Invoke-Client ($compose + @('down', '--rmi', 'local'))
    } finally {
        $session.StandardInput.Close()
        $session.Dispose()
    }
}

& wsl.exe --terminate $distribution
if ($LASTEXITCODE -ne 0) { throw 'Could not stop the QA distribution for a cold-start check.' }
$process = Start-Process -FilePath $desktop -ArgumentList '--check' -WindowStyle Hidden `
    -RedirectStandardError (Join-Path $installRoot 'desktop-check.log') -Wait -PassThru
if ($process.ExitCode -ne 0) { throw 'Desktop did not connect with the installed profile after a cold start.' }

$uninstaller = Join-Path $installRoot 'uninstall.exe'
$process = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
if ($process.ExitCode -ne 0 -or (Test-Path -LiteralPath $windowsClient) -or (Get-QAPath) -ne $originalPath) {
    throw 'Uninstall did not remove the Windows CLI and restore the previous PATH.'
}
if (!(Test-Path -LiteralPath (Join-Path $installRoot 'engine/ext4.vhdx'))) {
    throw 'Uninstall did not preserve the QA engine data.'
}
Write-Host 'QA setup, local CLI help, Windows CLI on PATH, Compose, reinstall, desktop cold start and uninstall passed.'
