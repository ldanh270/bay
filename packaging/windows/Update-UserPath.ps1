param(
    [Parameter(Mandatory)][string]$InstallDirectory,
    [ValidateSet('Environment', 'Software\rdocker\InstallerNativeQA\Environment')]
    [string]$RegistryKey = 'Environment',
    [switch]$Prepend,
    [switch]$Remove
)

$ErrorActionPreference = 'Stop'
$marker = Join-Path $InstallDirectory 'rdocker.path-registered'
if ($Remove -and !(Test-Path -LiteralPath $marker -PathType Leaf)) { return }

$key = $null
try {
    $directory = $InstallDirectory.TrimEnd('\')
    if ($directory.Contains(';')) { throw 'The install directory contains a semicolon and cannot be added to PATH.' }
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($RegistryKey)
    $path = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
    $entries = $path.Split(';')
    if ($Remove) {
        if ($entries -icontains $directory) {
            $remaining = $entries | Where-Object { $_ -ine $directory }
            $key.SetValue('Path', ($remaining -join ';'), $kind)
        }
        Remove-Item -LiteralPath $marker
    } elseif ($entries -inotcontains $directory) {
        $updated = if (!$path) { $directory } elseif ($Prepend) { "$directory;$path" } else { "$path;$directory" }
        [IO.File]::WriteAllText($marker, '')
        try {
            $key.SetValue('Path', $updated, $kind)
        } catch {
            Remove-Item -LiteralPath $marker -ErrorAction SilentlyContinue
            throw
        }
    }
} catch {
    if (!$Remove) {
        Add-Content -LiteralPath (Join-Path $InstallDirectory 'setup.log') `
            -Value "PATH registration failed: $($_.Exception.Message)" -ErrorAction SilentlyContinue
    }
    throw
} finally {
    if ($null -ne $key) { $key.Dispose() }
}
