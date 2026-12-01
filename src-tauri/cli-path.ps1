param([switch]$Remove)
$ErrorActionPreference = 'Stop'
$directory = Split-Path -Parent $PSScriptRoot
if (!$Remove -and ($directory.Contains(';') -or !(Test-Path -LiteralPath (Join-Path $directory 'oriassh.exe') -PathType Leaf))) {
    throw 'The installation directory cannot provide oriassh.exe on PATH.'
}
$envKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$ownerKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\OriaSSH\CLI')
try {
    $hadPath = $envKey.GetValueNames() -contains 'Path'
    $raw = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $kind = if ($hadPath) { $envKey.GetValueKind('Path') } else { [Microsoft.Win32.RegistryValueKind]::ExpandString }
    if ($kind -notin 'String', 'ExpandString') { throw 'Unexpected registry type for the user PATH.' }
    $paths = [Collections.Generic.List[string]]::new()
    if ($raw.Length) { $paths.AddRange($raw.Split(';')) }
    $owner = $ownerKey.GetValue('PathEntry')
    if ($Remove -and $owner -ne $directory) { return }
    if (!$Remove -and $owner -eq $directory -and $paths -contains $directory) { return }

    # Remove one entry previously appended by the installer.
    if ($owner) {
        for ($i = $paths.Count - 1; $i -ge 0; $i--) {
            if ($paths[$i] -eq $owner) { $paths.RemoveAt($i); break }
        }
    }
    $newOwner = $null
    if (!$Remove -and $paths -notcontains $directory) {
        $paths.Add($directory)
        $newOwner = $directory
    }
    $changed = ($paths -join ';') -cne $raw
    if ($changed) { $envKey.SetValue('Path', ($paths -join ';'), $kind) }
    try {
        if ($newOwner) { $ownerKey.SetValue('PathEntry', $newOwner) }
        else { $ownerKey.DeleteValue('PathEntry', $false) }
    } catch {
        if ($changed) {
            if ($hadPath) { $envKey.SetValue('Path', $raw, $kind) }
            else { $envKey.DeleteValue('Path', $false) }
        }
        throw
    }
} finally {
    $ownerKey.Dispose()
    $envKey.Dispose()
}
