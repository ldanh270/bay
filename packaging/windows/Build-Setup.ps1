# Builds the desktop and CLI binaries and assembles the Windows installer.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BuildDistribution,
    [string]$BuildUser,
    [string]$LinuxCargo = 'cargo',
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

Push-Location $repo
try {
    $hostTarget = rustc -vV | Select-String '^host: x86_64-pc-windows-(msvc|gnu)$'
    if (!$hostTarget) { throw 'Building setup requires an x64 Windows Rust toolchain.' }
    & cargo build --manifest-path desktop/Cargo.toml --target-dir desktop/target @cargoFlags
    if ($LASTEXITCODE -ne 0) { throw 'Windows desktop build failed.' }

    & cargo build -p rdocker --target-dir target/setup-windows @cargoFlags
    if ($LASTEXITCODE -ne 0) { throw 'Windows CLI build failed.' }

    & wsl.exe @wsl $LinuxCargo build -p rdocker --target x86_64-unknown-linux-gnu `
        --target-dir target/setup-linux @cargoFlags
    if ($LASTEXITCODE -ne 0) { throw 'Linux client build failed.' }

    New-Item -ItemType Directory -Force -Path $output | Out-Null
    $name = if ($Qa) { 'rdocker-setup-qa-x64.exe' } else { 'rdocker-setup-x64.exe' }
    $setup = Join-Path $output $name
    $compiler = Get-NsisCompiler
    $nsisArgs = @(
        '/V2', "/DSETUP_FILE=$setup",
        "/DWINDOWS_APP=$(Join-Path $repo 'desktop/target/release/rdocker-desktop.exe')",
        "/DWINDOWS_CLIENT=$(Join-Path $repo 'target/setup-windows/release/rdocker.exe')",
        "/DLINUX_CLIENT=$(Join-Path $repo 'target/setup-linux/x86_64-unknown-linux-gnu/release/rdocker')"
    )
    if ($Qa) { $nsisArgs += '/DQA_BUILD' }
    & $compiler @nsisArgs (Join-Path $PSScriptRoot 'rdocker.nsi')
    if ($LASTEXITCODE -ne 0) { throw 'Windows setup packaging failed.' }
    Write-Host "Built $setup"
} finally {
    Pop-Location
}
