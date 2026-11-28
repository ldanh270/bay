# Runs the QA installer without opening a window or touching the live engine.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$installRoot = Join-Path $repo 'target/setup-qa-native'
$setup = Join-Path $repo 'target/setup/rdocker-native-setup-qa-x64.exe'
$desktop = Join-Path $installRoot 'rdocker-desktop.exe'
$windowsClient = Join-Path $installRoot 'rdocker.exe'
$pathMarker = Join-Path $installRoot 'rdocker.path-registered'
$profile = Join-Path $installRoot 'rdocker-desktop.connection.json'
$fixtureSource = Join-Path $repo 'tests/compat/compose'
$fixture = Join-Path $repo "target/setup-fixtures/$PID/Project With Spaces"
$distribution = 'rdocker-native-installer-qa'
$project = "rdocker-installer-smoke-$PID"
$pathKey = 'Software\rdocker\InstallerNativeQA\Environment'
$originalPath = '%SystemRoot%\System32'

function Get-QAPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($pathKey)
    try {
        $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    } finally {
        $key.Dispose()
    }
}

function Install-QA([string]$ExpectedPath = "$installRoot;$originalPath") {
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

function Confirm-NativeWslEngine([string]$Socket) {
    $wsl = @('--distribution', $distribution, '--user', 'rdocker', '--cd', '/', '--exec')
    $userId = & wsl.exe @wsl id -u
    if ($LASTEXITCODE -ne 0 -or $userId -notmatch '^[1-9]\d*$' -or $Socket -ne '/run/rdocker-native/rdocker.sock') {
        throw 'QA Setup did not select its unprivileged rdockerd socket.'
    }
    $version = & wsl.exe @wsl /usr/local/libexec/youki --version
    if ($LASTEXITCODE -ne 0 -or !($version -match 'youki version: 0\.8\.0')) {
        throw 'QA Setup did not install the packaged Youki runtime.'
    }
    & wsl.exe @wsl /bin/sh -ec 'for cmd in docker dockerd containerd buildkitd; do if command -v $cmd; then exit 1; fi; done'
    if ($LASTEXITCODE -ne 0) { throw 'A Docker runtime or client executable was found in the QA distribution.' }
    $packages = & wsl.exe @wsl dpkg-query --show
    if ($LASTEXITCODE -ne 0 -or $packages -match '^(docker(?:[.-]\S*)?|containerd(?:[.-]\S*)?|buildkit(?:[.-]\S*)?|moby-\S+)\s') {
        throw 'Docker runtime or client packages were found in the QA distribution.'
    }
    $processes = & wsl.exe @wsl ps -eo 'uid,comm'
    if ($LASTEXITCODE -ne 0 -or !($processes -match "^\s*$userId\s+rdockerd$") -or
        $processes -match '^\s*\d+\s+(dockerd|containerd|buildkitd)$') {
        throw 'QA Setup did not start rdockerd as the managed user with an isolated process tree.'
    }
}

function Get-QAPort {
    $listener = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Loopback, 0)
    try {
        $listener.Start()
        $listener.LocalEndpoint.Port
    } finally {
        $listener.Stop()
    }
}

function Confirm-LocalPort([int]$Port) {
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    do {
        try {
            $response = Invoke-WebRequest -UseBasicParsing -Uri "http://127.0.0.1:$Port/mounted.txt" -TimeoutSec 2
            if ($response.Content.Trim() -eq 'mounted by rdocker') { return }
        } catch {
            Start-Sleep -Milliseconds 300
        }
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'The published localhost port did not serve the relative bind mount.'
}

if (!(Test-Path -LiteralPath $setup -PathType Leaf)) { throw "Build the QA installer first: '$setup'." }
New-Item -ItemType Directory -Force -Path $fixture | Out-Null
Copy-Item -LiteralPath (Join-Path $fixtureSource 'build.yaml'), (Join-Path $fixtureSource 'Dockerfile') -Destination $fixture
[IO.File]::WriteAllText((Join-Path $fixture '.env'), "RDOCKER_FIXTURE_GREETING=rdocker-fixture`n")
$port = Get-QAPort
$web = @"
services:
  http:
    image: busybox@sha256:a7dbc319b1438115a207e11930dc4bb3e643dcb3ec0bdd694bb36cd8fad289ec
    command: [httpd, -f, -p, '8080', -h, /www]
    ports:
      - '127.0.0.1:${port}:8080'
    volumes:
      - ./public:/www:ro
"@
[IO.File]::WriteAllText((Join-Path $fixture 'web.yaml'), $web)
New-Item -ItemType Directory -Force -Path (Join-Path $fixture 'public') | Out-Null
[IO.File]::WriteAllText((Join-Path $fixture 'public/mounted.txt'), "mounted by rdocker`n")

$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($pathKey)
try { $key.SetValue('Path', $originalPath, [Microsoft.Win32.RegistryValueKind]::ExpandString) }
finally { $key.Dispose() }

# A directory in place of the ownership marker prevents PATH registration.
# Setup should still leave the app, launcher and uninstaller usable.
if (!(Test-Path -LiteralPath $pathMarker -PathType Leaf)) {
    if (Test-Path -LiteralPath $pathMarker -PathType Container) {
        if (Get-ChildItem -LiteralPath $pathMarker -Force | Select-Object -First 1) {
            throw 'The QA PATH-marker directory contains unexpected files.'
        }
    }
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
if ($connection.distro -ne $distribution -or $connection.client -ne '/usr/local/bin/rdocker') {
    throw 'QA setup configured an unexpected distribution or client.'
}
& wsl.exe --terminate $distribution
if ($LASTEXITCODE -ne 0) { throw 'Could not stop the QA distribution before testing the installed engine.' }

$start = New-Object Diagnostics.ProcessStartInfo
$start.FileName = (Get-Command wsl.exe).Source
$start.Arguments = "--distribution $distribution --user rdocker --cd / --exec /bin/cat"
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$session = [Diagnostics.Process]::Start($start)

$compose = @('compose', '--project-name', $project, '--file', 'build.yaml', '--file', 'web.yaml')
try {
    Invoke-Client ($compose + @('config', '--quiet'))
    $engineId = Invoke-Client @('info', '--format', '{{.ID}}')
    if (!$engineId) { throw 'The managed Rust engine returned no ID.' }
    Confirm-NativeWslEngine -Socket $connection.socket
    Invoke-Client ($compose + @('up', '-d', '--build', '--wait', '--wait-timeout', '30'))
    $ids = @(Invoke-Client ($compose + @('ps', '-q')))
    if ($ids.Count -ne 2) { throw 'Compose did not start both services.' }
    $logs = (Invoke-Client ($compose + @('logs', '--no-color'))) -join "`n"
    if ($logs -notmatch 'rdocker-built' -or $logs -notmatch 'rdocker-fixture') {
        throw 'The Compose image did not produce the expected output.'
    }
    $proof = Invoke-Client ($compose + @('exec', '-T', 'artifact', 'cat', '/proof'))
    if ($proof -ne 'rdocker-built') { throw 'Compose exec did not return the contents built into the image.' }
    Confirm-LocalPort -Port $port

    Install-QA
    if (((Invoke-Client ($compose + @('ps', '-q'))) -join "`n") -ne ($ids -join "`n")) {
        throw 'Reinstall changed the running Compose project.'
    }
} finally {
    try {
        Invoke-Client ($compose + @('down'))
    } finally {
        $session.StandardInput.Close()
        $session.Dispose()
    }
}

& wsl.exe --terminate $distribution
if ($LASTEXITCODE -ne 0) { throw 'Could not stop the QA distribution for a cold-start check.' }
$savedDesktopConnection = $env:RDOCKER_DESKTOP_CONNECTION
try {
    $env:RDOCKER_DESKTOP_CONNECTION = $null
    $process = Start-Process -FilePath $desktop -ArgumentList '--check' -WindowStyle Hidden `
        -RedirectStandardError (Join-Path $installRoot 'desktop-check.log') -Wait -PassThru
} finally {
    $env:RDOCKER_DESKTOP_CONNECTION = $savedDesktopConnection
}
if ($process.ExitCode -ne 0) { throw 'Desktop did not connect with the installed profile after a cold start.' }
if ((Invoke-Client @('info', '--format', '{{.ID}}')) -ne $engineId) {
    throw 'The managed engine did not preserve its identity through a WSL restart.'
}

$uninstaller = Join-Path $installRoot 'uninstall.exe'
$process = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
if ($process.ExitCode -ne 0 -or (Test-Path -LiteralPath $windowsClient) -or (Get-QAPath) -ne $originalPath) {
    throw 'Uninstall did not remove the Windows CLI and restore the previous PATH.'
}
if (!(Test-Path -LiteralPath (Join-Path $installRoot 'engine/ext4.vhdx'))) {
    throw 'Uninstall did not preserve the QA engine data.'
}
Write-Host 'QA setup, rootless rdockerd and Youki, Compose build/exec, bind mount, localhost port, reinstall, Desktop cold start and uninstall passed.'
