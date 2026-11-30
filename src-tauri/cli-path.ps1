param([switch]$Remove)
$ErrorActionPreference = 'Stop'
$directory = Split-Path -Parent $PSScriptRoot
$envKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$ownerKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\OriaSSH\CLI')
$raw = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
$paths = @()
if ($raw.Length) { $paths = $raw.Split(';') }
$owner = $ownerKey.GetValue('PathEntry')
if ($Remove) {
    if ($owner -ne $directory) { return }
    $paths = @($paths | Where-Object { $_ -ne $directory })
    $ownerKey.DeleteValue('PathEntry', $false)
} else {
    if ($paths -contains $directory) { return }
    if ($owner) { $paths = @($paths | Where-Object { $_ -ne $owner }) }
    $paths = @($paths) + $directory
    $ownerKey.SetValue('PathEntry', $directory)
}
$kind = if ($envKey.GetValueNames() -contains 'Path') { $envKey.GetValueKind('Path') } else { [Microsoft.Win32.RegistryValueKind]::ExpandString }
$envKey.SetValue('Path', ($paths -join ';'), $kind)
