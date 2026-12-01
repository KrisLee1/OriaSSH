# Exercise generated NSIS install/upgrade/uninstall sections with a disposable
# product identity and private registry keys in place of the real user PATH.
param(
    [Parameter(Mandatory)][string]$Template,
    [string]$MakeNSIS = "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe"
)
$ErrorActionPreference = 'Stop'
$templatePath = (Resolve-Path -LiteralPath $Template).Path
$original = Get-Content -Raw -LiteralPath $templatePath
if ($original -notmatch '(?m)^!define INSTALLMODE "currentUser"\r?$' -or
    $original -notmatch '(?m)^!define BUNDLEID "com\.oria-tunnel"\r?$' -or
    $original -notmatch '(?m)File /a "/oname=oriassh\.exe"') {
    throw 'Supply a generated OriaSSH NSIS installer with the CLI executable.'
}
if ($original -notmatch '(?m)^!define ARCH "(x64|arm64)"\r?$') {
    throw 'Expected an x64 or arm64 OriaSSH installer.'
}
$packageArch = $Matches[1]
$expectedMachine = @{ x64 = 0x8664; arm64 = 0xaa64 }[$packageArch]

$name = 'OriaCliQA' + [guid]::NewGuid().ToString('N')
$scheme = $name.ToLowerInvariant()
$root = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) $name)).FullName
$install = Join-Path $root 'Installed CLI'
$build = Join-Path $root 'nsis'
$keyName = "Software\$name"
$environment = "HKCU:\$keyName\Environment"
$ownership = "HKCU:\$keyName\CLI"
$originalPath = '%SystemRoot%;C:\Unrelated QA path'
$scriptPath = Join-Path $root 'cli-path.ps1'

function Run-Setup([string]$file, [string]$arguments, [int]$expectedExit = 0) {
    $process = Start-Process -FilePath $file -ArgumentList $arguments -WindowStyle Hidden -PassThru
    try {
        if (!$process.WaitForExit(90000)) {
            $process.Kill()
            $process.WaitForExit()
            throw "Timed out running $file"
        }
        if ($process.ExitCode -ne $expectedExit) {
            throw "$file exited with $($process.ExitCode), expected $expectedExit"
        }
    } finally { $process.Dispose() }
}

function Build-Package([string]$version, [bool]$registerCli) {
    $spec = $original
    $defines = @{
        PRODUCTNAME = $name; MANUFACTURER = $name; BUNDLEID = "qa.$name";
        OUTFILE = (Join-Path $root "$version-setup.exe")
        VERSION = $version; VERSIONWITHBUILD = "$version.0"; INSTALLWEBVIEW2MODE = 'skip'; UNINSTALLERSIGNCOMMAND = ''
    }
    foreach ($key in $defines.Keys) {
        $pattern = "(?m)^!define $key `"[^\r\n`"]*`""
        if ([regex]::Matches($spec, $pattern).Count -ne 1) { throw "Missing NSIS definition $key" }
        $spec = [regex]::Replace($spec, $pattern, { param($m) "!define $key `"$($defines[$key])`"" })
    }
    $hook = Get-Content -Raw -LiteralPath "$PSScriptRoot\..\..\src-tauri\vnc-installer.nsh"
    $resource = '(?m)(File /a "/oname=cli[\\/]+cli-path\.ps1" )"[^"]+"'
    if ([regex]::Matches($spec, $resource).Count -ne 1) { throw 'Missing installed CLI PATH script.' }
    if ($registerCli) {
        $guard = '(!macro OriaCliPath ARG\r?\n\s+!if "[^"]+" == ")com\.oria-tunnel'
        if ([regex]::Matches($hook, $guard).Count -ne 1) { throw 'Missing CLI PATH hook.' }
        $hook = [regex]::Replace($hook, $guard, {
            param($m) $m.Groups[1].Value + "qa.$name"
        })
        $spec = [regex]::Replace($spec, $resource, { param($m) $m.Groups[1].Value + '"' + $scriptPath + '"' })
    } else {
        $spec = [regex]::Replace($spec, $resource, '')
        $spec = [regex]::Replace($spec, '(?m)^[ \t]*File /a "/oname=oriassh\.exe" "[^"]+"', '')
    }
    Set-Content -LiteralPath "$build\cli-hook.nsh" -Encoding utf8 -Value $hook
    if ($spec -notmatch '(?m)^!include "[^"\r\n]+vnc-installer\.nsh"') { throw 'Missing installer hook include.' }
    $spec = [regex]::Replace($spec, '(?m)^!include "[^"\r\n]+vnc-installer\.nsh"', '!include "cli-hook.nsh"')
    $spec = [regex]::Replace($spec, '(?m)^!define LICENSE "[^"]*"', '!define LICENSE "license_file"')
    $spec = [regex]::Replace($spec, '(?m)^(!include )"[a-zA-Z]:[\\/][^"\r\n]+[\\/]([^"\\/]+\.nsh)"', '$1"$2"')
    Set-Content -LiteralPath "$build\installer.nsi" -Encoding utf8 -Value ("!define ORIA_VNC_SCHEME `"$scheme`"`n" + $spec)
    & $MakeNSIS /V1 /INPUTCHARSET UTF8 "$build\installer.nsi"
    if ($LASTEXITCODE) { throw "makensis failed: $LASTEXITCODE" }
}

function Expect-Path([string]$expected) {
    $envKey = Get-Item -LiteralPath $environment
    if ($envKey.GetValue('Path', '', 'DoNotExpandEnvironmentNames') -cne $expected -or
        $envKey.GetValueKind('Path') -ne 'ExpandString') {
        throw 'The installer wrote an unexpected user PATH or registry type.'
    }
}

# The ARM64 OS can run x64 payloads under emulation. Check the files actually installed.
function Assert-PayloadArchitecture([string]$file) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($file))
    try {
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne $expectedMachine) {
            throw "Installed PE architecture mismatch in $file (expected $packageArch)."
        }
    } finally { $reader.Dispose() }
}

$uninstaller = Join-Path $install 'uninstall.exe'
$desktop = Join-Path $install 'oria-ssh.exe'
$cli = Join-Path $install 'oriassh.exe'
try {
    Copy-Item -LiteralPath (Split-Path $templatePath) -Destination $build -Recurse
    New-Item -Path $environment -Force | Out-Null
    New-ItemProperty -LiteralPath $environment -Name Path -Value $originalPath -PropertyType ExpandString | Out-Null
    $script = Get-Content -Raw -LiteralPath "$PSScriptRoot\..\..\src-tauri\cli-path.ps1"
    $script = $script.Replace("CreateSubKey('Environment')", "CreateSubKey('$keyName\Environment')").
        Replace("CreateSubKey('Software\OriaSSH\CLI')", "CreateSubKey('$keyName\CLI')")
    if ($script -notmatch [regex]::Escape("CreateSubKey('$keyName\Environment')") -or
        $script -notmatch [regex]::Escape("CreateSubKey('$keyName\CLI')")) {
        throw 'Could not isolate the CLI PATH script.'
    }
    Set-Content -LiteralPath $scriptPath -Encoding utf8 -Value $script
    Build-Package '1.0.0' $false
    Build-Package '1.0.1' $true
    $setup = Join-Path $root '1.0.1-setup.exe'
    $installArgs = "/NS /D=$install"

    Run-Setup $setup "/S $installArgs"
    Assert-PayloadArchitecture $desktop
    Assert-PayloadArchitecture $cli
    Expect-Path "$originalPath;$install"
    if ((Get-Item -LiteralPath $ownership).GetValue('PathEntry') -cne $install) { throw 'CLI path ownership is missing' }
    $sessionPath = $env:Path
    try {
        $env:Path = "$install;$sessionPath"
        if ((Get-Command oriassh.exe -CommandType Application -TotalCount 1).Source -ne $cli) { throw 'CLI was not discovered on PATH' }
        & oriassh.exe --version
        if ($LASTEXITCODE) { throw 'The installed CLI did not run' }
    } finally { $env:Path = $sessionPath }
    Run-Setup $uninstaller "/S _?=$install"
    Expect-Path $originalPath
    if (Test-Path -LiteralPath $cli) { throw 'The uninstaller left the CLI executable in place' }

    Run-Setup (Join-Path $root '1.0.0-setup.exe') "/S $installArgs"
    Expect-Path $originalPath
    if (Test-Path -LiteralPath $cli) { throw 'The legacy test installer unexpectedly contains the CLI' }
    Run-Setup $setup "/P /UPDATE $installArgs"
    Expect-Path "$originalPath;$install"
    Run-Setup $setup "/S /UPDATE $installArgs"
    Expect-Path "$originalPath;$install"
    Run-Setup $uninstaller "/S _?=$install"
    Expect-Path $originalPath

    $envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("$keyName\Environment", $true)
    try {
        $envKey.SetValue('Path', "$originalPath;$install", 'ExpandString')
        Run-Setup $setup "/S $installArgs"
        Run-Setup $uninstaller "/S _?=$install"
        Expect-Path "$originalPath;$install"

        $envKey.SetValue('Path', 42, 'DWord')
        Run-Setup $setup "/S $installArgs" 3
        if ($envKey.GetValue('Path') -ne 42) { throw 'Registration failure changed user PATH' }
    } finally {
        $envKey.SetValue('Path', $originalPath, 'ExpandString')
        $envKey.Dispose()
    }
    Run-Setup $uninstaller "/S _?=$install"
    Expect-Path $originalPath
} finally {
    if ((Test-Path -LiteralPath $desktop) -and (Test-Path -LiteralPath $uninstaller)) {
        Run-Setup $uninstaller "/S _?=$install"
    }
    foreach ($key in @("HKCU:\$keyName", "HKCU:\Software\Classes\$scheme")) {
        if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse -Force }
    }
    if ((Resolve-Path -LiteralPath $root).Path -eq (Join-Path ([IO.Path]::GetTempPath()) $name)) {
        # The uninstaller image can remain locked briefly after the process exits.
        for ($attempt = 0; ; $attempt++) {
            try {
                Remove-Item -LiteralPath $root -Recurse -Force
                break
            } catch [UnauthorizedAccessException], [IO.IOException] {
                if ($attempt -ge 20) { throw }
                Start-Sleep -Milliseconds 250
            }
        }
    }
}
Write-Host "Verified $packageArch desktop and CLI payloads, CLI install, passive upgrade, PATH discovery, registration failure and uninstall ownership."
