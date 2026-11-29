# Sets up the private WSL engine and publishes the desktop's first-run profile.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InstallDirectory,
    [Parameter(Mandatory)][string]$EngineDirectory,
    [Parameter(Mandatory)][ValidatePattern('^bay(?:-[a-z0-9-]+)?$')][string]$Distribution,
    [switch]$ExistingWslOnly
)

$ErrorActionPreference = 'Stop'
$wsl = Join-Path $env:WINDIR 'System32\wsl.exe'
$registrationKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss'
$rootfsUrl = 'https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/ubuntu-base-24.04.5-base-amd64.tar.gz'
$rootfsSha256 = 'e77b6f10c2590cef872b33ee9f635a0e3fd1f57fb074c0e52b5c7f56147a0c86'
$profilePath = Join-Path $InstallDirectory 'bay-desktop.connection.json'
$distributionMarker = Join-Path $InstallDirectory 'bay.wsl-distro'
$logPath = Join-Path $InstallDirectory 'setup.log'

function Get-WslDistribution {
    Get-ChildItem -LiteralPath $registrationKey -ErrorAction SilentlyContinue |
        Get-ItemProperty |
        Where-Object { $_.DistributionName -eq $Distribution } |
        Select-Object -First 1
}

function Assert-EngineDirectory($registration) {
    $actual = $registration.BasePath -replace '^\\\\\?\\', ''
    if ([IO.Path]::GetFullPath($actual).TrimEnd('\') -ne [IO.Path]::GetFullPath($EngineDirectory).TrimEnd('\')) {
        throw "WSL distribution '$Distribution' already exists at '$actual'. Setup can only manage the distribution in '$EngineDirectory'."
    }
}

function Test-WslAvailable {
    if (!(Test-Path -LiteralPath $wsl)) { return $false }
    & $wsl --status | Out-Host
    return $LASTEXITCODE -eq 0
}

function Invoke-Wsl([string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    & $wsl @Arguments 2>&1 | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "WSL command '$($Arguments[0])' exited with $LASTEXITCODE."
    }
}

function Get-ArchiveSha256([string]$Archive) {
    $stream = [IO.File]::OpenRead($Archive)
    try {
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '')
        } finally {
            $sha.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

function Set-SetupStage([int]$FailureCode, [string]$Name) {
    $script:stageFailureCode = $FailureCode
    $script:stageName = $Name
    Write-Host "Setup: $Name"
}

# The installer uses these exit codes to show stage-specific recovery steps.
$transcriptStarted = $false
try {
    Set-SetupStage 29 'Check the installation folder for another bay profile'
    if ((Test-Path -LiteralPath $distributionMarker -PathType Leaf) -and
        ([IO.File]::ReadAllText($distributionMarker).Trim() -ne $Distribution)) {
        throw 'The selected folder already belongs to another bay installation.'
    }

    Set-SetupStage 20 'Create the setup log'
    New-Item -ItemType Directory -Force -Path $InstallDirectory | Out-Null
    Start-Transcript -LiteralPath $logPath -Append | Out-Null
    $transcriptStarted = $true

    Set-SetupStage 21 'Check Windows Subsystem for Linux (WSL 2)'
    if (!(Test-WslAvailable)) {
        if ($ExistingWslOnly) { throw 'This test installer requires working WSL 2.' }

        Write-Host 'Enabling WSL without installing a default distribution.'
        $enable = Start-Process -FilePath $wsl -ArgumentList '--install', '--no-distribution' `
            -Verb RunAs -WindowStyle Hidden -Wait -PassThru
        if ($enable.ExitCode -eq 3010 -or ($enable.ExitCode -eq 0 -and !(Test-WslAvailable))) {
            exit 3010
        }
        if ($enable.ExitCode -ne 0) { throw "WSL setup exited with $($enable.ExitCode)." }
    }

    $registration = Get-WslDistribution
    if (!$registration) {
        $archive = Join-Path $PSScriptRoot 'ubuntu-base.tar.gz'
        try {
            Set-SetupStage 22 'Download Ubuntu Base for the private engine'
            Invoke-WebRequest -UseBasicParsing -Uri $rootfsUrl -OutFile $archive -TimeoutSec 180
            Set-SetupStage 23 'Verify the Ubuntu Base checksum'
            if ((Get-ArchiveSha256 $archive) -ne $rootfsSha256) {
                throw 'Ubuntu Base checksum did not match.'
            }
            Set-SetupStage 24 "Create the WSL distribution '$Distribution'"
            New-Item -ItemType Directory -Force -Path $EngineDirectory | Out-Null
            Invoke-Wsl @('--import', $Distribution, $EngineDirectory, $archive, '--version', '2')
        } finally {
            if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive -Force }
        }
        $registration = Get-WslDistribution
        if (!$registration) { throw "WSL did not register '$Distribution'." }
    }
    Set-SetupStage 25 "Check the location of the WSL distribution '$Distribution'"
    Assert-EngineDirectory $registration

    Set-SetupStage 26 'Configure bayd and Youki'
    Invoke-Wsl @('--distribution', $Distribution, '--user', 'root', '--cd', $PSScriptRoot, `
        '--exec', '/bin/sh', './configure-engine.sh')
    & $wsl --distribution $Distribution --user root --cd / --exec mountpoint -q /run/bay
    if ($LASTEXITCODE -ne 0) { Invoke-Wsl @('--terminate', $Distribution) }

    Set-SetupStage 27 'Start and check the private bay engine'
    Invoke-Wsl @('--distribution', $Distribution, '--user', 'root', '--cd', $PSScriptRoot, `
        '--exec', '/bin/sh', './start-engine.sh')
    Set-SetupStage 28 'Save the Desktop and CLI connection settings'
    $profile = @{
        distro = $Distribution
        user = 'bay'
        client = '/usr/local/bin/bay'
        socket = '/run/bay/bay.sock'
    }
    [IO.File]::WriteAllText($profilePath, ($profile | ConvertTo-Json))
    [IO.File]::WriteAllText($distributionMarker, $Distribution)
    if (!$ExistingWslOnly) {
        $engineParent = Split-Path -Parent $EngineDirectory
        New-Item -ItemType Directory -Force -Path $engineParent | Out-Null
        [IO.File]::WriteAllText((Join-Path $engineParent 'bay.wsl-distro'), $Distribution)
    }
} catch {
    Write-Host "Setup failed at '$stageName': $($_.Exception.Message)"
    exit $stageFailureCode
} finally {
    if ($transcriptStarted) { Stop-Transcript | Out-Null }
}
