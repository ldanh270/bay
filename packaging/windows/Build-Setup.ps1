# Builds the desktop and CLI binaries and assembles the Windows installer.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildDistribution,
    [string]$BuildUser,
    [string]$LinuxCargo = 'cargo',
    [string]$YoukiArchive,
    [switch]$Offline,
    [switch]$Qa
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$wsl = @('--distribution', $BuildDistribution)
if ($BuildUser) { $wsl += @('--user', $BuildUser) }
$wsl += @('--cd', $repo, '--exec')
$cargoFlags = @('--release', '--locked')
if ($Offline) { $cargoFlags += '--offline' }
$output = Join-Path $repo 'target/setup'
$tools = Join-Path $repo 'target/setup-tools'
$linuxOutput = 'target/setup-linux/x86_64-unknown-linux-gnu/release'

function Get-NsisCompiler {
    $version = '3.11'
    $archive = Join-Path $tools "nsis-$version.zip"
    $expected = 'c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1'
    New-Item -ItemType Directory -Force -Path $tools | Out-Null
    if (!(Test-Path -LiteralPath $archive)) {
        if ($Offline) { throw 'Cache the NSIS archive before building offline.' }
        $url = "https://downloads.sourceforge.net/project/nsis/NSIS%203/$version/nsis-$version.zip"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive -TimeoutSec 120
    }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
        throw "The NSIS checksum did not match. Replace '$archive' with the official archive."
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $tools -Force
    Join-Path $tools "nsis-$version/makensis.exe"
}

function Get-YoukiPayload {
    $version = '0.8.0'
    $name = "youki-$version-x86_64-musl.tar.gz"
    # Upstream SHA-256: https://github.com/youki-dev/youki/releases/expanded_assets/v0.8.0
    $expected = 'e3ec521c90b4885b8e9a32494d98cf95e742957a6f010bccac78090ed69186ca'
    $archive = if ($YoukiArchive) { $YoukiArchive } else { Join-Path $tools $name }
    $payload = Join-Path $tools "youki-$version"
    New-Item -ItemType Directory -Force -Path $payload | Out-Null
    if (!(Test-Path -LiteralPath $archive -PathType Leaf)) {
        if ($Offline -or $YoukiArchive) { throw "The Youki archive is missing: '$archive'." }
        $url = "https://github.com/youki-dev/youki/releases/download/v$version/$name"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive -TimeoutSec 120
    }
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
        throw "The Youki checksum did not match. Replace '$archive' with the upstream archive."
    }
    & tar.exe -xzf $archive -C $payload youki LICENSE
    if ($LASTEXITCODE -ne 0) { throw 'Could not extract the Youki runtime and license.' }
    return $payload
}

if ($YoukiArchive) { $YoukiArchive = (Resolve-Path -LiteralPath $YoukiArchive).Path }
Push-Location $repo
try {
    $hostTarget = rustc -vV | Select-String '^host: x86_64-pc-windows-(msvc|gnu)$'
    if (!$hostTarget) { throw 'Building setup requires an x64 Windows Rust toolchain.' }
    & cargo build --manifest-path desktop/Cargo.toml --target-dir desktop/target @cargoFlags
    if ($LASTEXITCODE -ne 0) { throw 'Windows desktop build failed.' }

    & cargo build -p rdocker --target-dir target/setup-windows @cargoFlags
    if ($LASTEXITCODE -ne 0) { throw 'Windows CLI build failed.' }

    & wsl.exe @wsl /bin/sh ./packaging/windows/build-linux.sh $LinuxCargo $linuxOutput @cargoFlags
    if ($LASTEXITCODE -ne 0) { throw 'Linux client and daemon build failed.' }

    New-Item -ItemType Directory -Force -Path $output | Out-Null
    $name = if ($Qa) { 'rdocker-native-setup-qa-x64.exe' } else { 'rdocker-native-setup-x64.exe' }
    $setup = Join-Path $output $name
    $compiler = Get-NsisCompiler
    $youki = Get-YoukiPayload
    $linux = Join-Path $repo $linuxOutput
    $nsisArgs = @(
        '/V2', "/DSETUP_FILE=$setup",
        "/DWINDOWS_APP=$(Join-Path $repo 'desktop/target/release/rdocker-desktop.exe')",
        "/DWINDOWS_CLIENT=$(Join-Path $repo 'target/setup-windows/release/rdocker.exe')",
        "/DLINUX_CLIENT=$(Join-Path $linux 'rdocker')",
        "/DLINUX_DAEMON=$(Join-Path $linux 'rdockerd')",
        "/DYOUKI=$(Join-Path $youki 'youki')",
        "/DYOUKI_LICENSE=$(Join-Path $youki 'LICENSE')"
    )
    if ($Qa) { $nsisArgs += '/DQA_BUILD' }
    & $compiler @nsisArgs (Join-Path $PSScriptRoot 'rdocker.nsi')
    if ($LASTEXITCODE -ne 0) { throw 'Windows setup packaging failed.' }
    Write-Host "Built $setup"
} finally {
    Pop-Location
}
