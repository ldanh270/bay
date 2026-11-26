# Runs the QA installer without opening a window or touching the live engine.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$installRoot = Join-Path $repo 'target/setup-qa'
$setup = Join-Path $repo 'target/setup/rdocker-setup-qa-x64.exe'
$desktop = Join-Path $installRoot 'rdocker-desktop.exe'
$profile = Join-Path $installRoot 'rdocker-desktop.connection.json'
$fixture = Join-Path $repo 'tests/compat/compose'
$distribution = 'rdocker-installer-qa'
$project = "rdocker-installer-smoke-$PID"

function Install-QA {
    $process = Start-Process -FilePath $setup -ArgumentList "/S /D=$installRoot" `
        -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "QA setup failed. See $installRoot/setup.log." }
}

function Invoke-Client([string[]]$Arguments) {
    $output = & wsl.exe --distribution $distribution --user rdocker --cd $fixture --exec env `
        "RDOCKER_HOST=unix://$socket" /usr/local/bin/rdocker @Arguments
    if ($LASTEXITCODE -ne 0) { throw "QA engine command failed: $Arguments" }
    $output
}

Install-QA
$connection = Get-Content -LiteralPath $profile -Raw | ConvertFrom-Json
if ($connection.distro -ne $distribution) { throw 'QA setup configured an unexpected distribution.' }
$socket = $connection.socket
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
Write-Host 'QA setup, rootless Compose, reinstall and desktop cold start passed.'
