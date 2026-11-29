param(
    [Parameter(Mandatory)][string]$InstallDirectory,
    [string]$ShimDirectory = (Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps'),
    [switch]$Remove
)

$ErrorActionPreference = 'Stop'
$marker = Join-Path $InstallDirectory 'bay.shim-registered'
$source = Join-Path $InstallDirectory 'bay.exe'
$shim = Join-Path $ShimDirectory 'bay.exe'

function Get-FileSha256([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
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

function Write-SetupLog([string]$Message) {
    Add-Content -LiteralPath (Join-Path $InstallDirectory 'setup.log') -Value $Message -ErrorAction SilentlyContinue
}

if ($Remove) {
    if (!(Test-Path -LiteralPath $marker -PathType Leaf)) { return }
    $recorded = [IO.File]::ReadAllText($marker).Trim()
    if (!$recorded) { $recorded = $shim }
    if (Test-Path -LiteralPath $recorded -PathType Leaf) {
        Remove-Item -LiteralPath $recorded -Force
    }
    Remove-Item -LiteralPath $marker -Force
    return
}

if (!(Test-Path -LiteralPath $ShimDirectory -PathType Container)) {
    Write-SetupLog "CLI shim skipped: '$ShimDirectory' does not exist."
    exit 1
}

if (!(Test-Path -LiteralPath $source -PathType Leaf)) {
    throw "Installed bay.exe was not found at '$source'."
}

$hadMarker = Test-Path -LiteralPath $marker -PathType Leaf
if ((Test-Path -LiteralPath $shim -PathType Leaf) -and !$hadMarker) {
    if ((Get-FileSha256 $shim) -ne (Get-FileSha256 $source)) {
        Write-SetupLog "CLI shim skipped: '$shim' already exists and is not managed by Bay."
        exit 1
    }
}

try {
    if (!$hadMarker) {
        [IO.File]::WriteAllText($marker, $shim)
    }
    Copy-Item -LiteralPath $source -Destination $shim -Force
    [IO.File]::WriteAllText($marker, $shim)
} catch {
    if (!$hadMarker) {
        Remove-Item -LiteralPath $marker -ErrorAction SilentlyContinue
    }
    Write-SetupLog "CLI shim registration failed: $($_.Exception.Message)"
    throw
}
