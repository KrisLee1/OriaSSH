"""Exercise released installers and candidate upgrades on a fresh hosted runner."""
import hashlib
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

DIGESTS_V2_1 = {
    "x64-setup.exe": "b70f04144ef8fa4e4d4fb3931f06052a14935d556180ae367e42d4cb18a9551c",
    "arm64-setup.exe": "4ca42794821653c05b1629e039ff033226a153021e631401aa79dcf3428ef4a6",
    "aarch64.dmg": "2087baa18ee3998db95e7d009345ba8a0865a38a6a78ac5c8c1788dd03a92c58",
    "x64.dmg": "a123d35cad4f69b6447e17c3d356c94573e63594c728eef2295fa120466a2a2a",
}
DIGESTS_V2 = {
    "x64-setup.exe": "6f898b3031619b0e06b735186cbe9649e4ba7accf16bffad0795491f7fb260ae",
    "arm64-setup.exe": "62c04f6a7b028369bc50ddd9c9898e1feaaa222c37f2041e5681026320a981f6",
    "aarch64.dmg": "06fbbaaee8655fbd3f02ee91d18e25a2cf4437614515130a6b78abd015f752ba",
    "x64.dmg": "3d05db98929fa6ec44de165ee8aeb5d82cb76584b318dcadc5ec204739745b91",
}
DIGESTS_V1 = {
    "x64-setup.exe": "04e7a8b365e6028bf66878040d0e722f25f41cbf57fd2fa49add665817a27e4d",
    "arm64-setup.exe": "e8d9ac65b297d7e600366ddda766b16d0b953d943e5b6f1b5a4eb57a9a443991",
    "aarch64.dmg": "62772d9070eb91dffe8b906a9e649c66895d4e98f12a77f8b1dfee5c4fefde3b",
    "x64.dmg": "313a467dc32503534b07c21c75954ef06c56251195a7a06a1c787103ef61a457",
}
DIGESTS_V0_5 = {
    "x64-setup.exe": "dc30d980bf334daf34fa09921417d9f905dc4caa35099ff14f97ad1160ea3d95",
    "arm64-setup.exe": "0a39b1c807885a0ea54de683706ff5d29bf631d056c5d472b8892e5574ec223e",
    "aarch64.dmg": "013027268078f4f2495d6fbb88643f15dc037352c08307d54370360d19438874",
    "x64.dmg": "472bbc1dcacb5596c0bf50765acd32e9d98e7792fc0ad6fe3db64d57881c7264",
}
UPGRADE_BASELINES = {
    "1.0.0": ("OriaTunnel", "0.5.0", DIGESTS_V0_5),
    "2.0.0": ("OriaSSH", "1.0.0", DIGESTS_V1),
    "2.1.0": ("OriaSSH", "2.0.0", DIGESTS_V2),
    "2.2.0": ("OriaSSH", "2.1.0", DIGESTS_V2_1),
}


def run(*args, env=None):
    subprocess.run(args, check=True, timeout=180, env=env)


def previous(temp, suffix, version):
    name, baseline, digests = UPGRADE_BASELINES[version]
    file = temp / f"{name}_{baseline}_{suffix}"
    url = f"https://github.com/KrisLee1/OriaSSH/releases/download/v{baseline}/{file.name}"
    run("curl.exe" if os.name == "nt" else "curl", "--fail", "--location", "--retry", "3",
        "--output", str(file), url)
    if hashlib.sha256(file.read_bytes()).hexdigest() != digests[suffix]:
        raise ValueError("Previous installer digest mismatch")
    return file


def launch(exe, profile):
    # A running main instance holds this lock even with its window in the tray.
    lock = profile / "instance.lock"
    lock.unlink(missing_ok=True)
    proc = subprocess.Popen([str(exe), "--background"])
    try:
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError(f"{exe.name} exited during launch: {proc.returncode}")
            if lock.exists():
                break
            time.sleep(.2)
        else:
            raise TimeoutError("The app did not acquire its profile lock")
        time.sleep(3)
        if proc.poll() is not None:
            raise RuntimeError("Application failed to finish startup")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=15)
    print("Started", exe.name, "using the original workspace", flush=True)


def verify_cli(cli, version):
    env = {**os.environ, "ORIASSH_AGENT_NAME": ""}
    output = subprocess.check_output([str(cli), "--version"], text=True, timeout=30, env=env)
    assert output.strip() == f"oriassh {version}", output
    help_text = subprocess.check_output([str(cli), "help"], text=True, timeout=30, env=env)
    assert "terminal" in help_text and "theme" in help_text
    print(f"Verified CLI {version} and offline help", flush=True)


def windows(temp, assets, arch, profile, version):
    import winreg
    suffix = arch + "-setup.exe"
    renaming = version == "1.0.0"
    run(str(previous(temp, suffix, version)), "/S")
    key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\OriaTunnel"
    def value(path, name):
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path) as reg:
            return winreg.QueryValueEx(reg, name)[0]
    folder = Path(value(key, "InstallLocation").strip('"'))
    assert value(key, "DisplayVersion") == UPGRADE_BASELINES[version][1]
    old = folder / ("oria-tunnel.exe" if renaming else "oria-ssh.exe")
    launch(old, profile)
    startup = r"Software\Microsoft\Windows\CurrentVersion\Run"
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, startup) as reg:
        name = "OriaTunnel" if renaming else "OriaSSH"
        winreg.SetValueEx(reg, name, 0, winreg.REG_SZ, f'"{old}" --background')
    installer = assets / f"OriaSSH_{version}_{suffix}"
    with subprocess.Popen([str(installer), "/P", "/UPDATE"]) as update:
        try:
            status = update.wait(timeout=180)
        except subprocess.TimeoutExpired:
            # Record only the fixture installer's visible controls on the hosted runner.
            try:
                run("powershell", "-NoProfile", "-Command", """
Add-Type -AssemblyName UIAutomationClient
$ui = [System.Windows.Automation.AutomationElement]
$condition = New-Object System.Windows.Automation.PropertyCondition($ui::ProcessIdProperty, [int]$env:ORIA_QA_INSTALLER_PID)
$windows = $ui::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)
foreach ($window in $windows) {
    $window.Current.Name
    $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
        ForEach-Object { $_.Current.Name } | Select-Object -First 30
}
""", env={**os.environ, "ORIA_QA_INSTALLER_PID": str(update.pid)})
            finally:
                update.kill()
            raise
        if status != 0:
            raise subprocess.CalledProcessError(status, str(installer))
    new = folder / "oria-ssh.exe"
    assert value(key, "DisplayName") == "OriaSSH" and value(key, "DisplayVersion") == version
    assert Path(value(key, "InstallLocation").strip('"')) == folder
    if renaming:
        assert not old.exists()
    assert value(startup, "OriaSSH") == f'"{new}" --background'
    assert value(r"Software\Classes\OriaTunnel.VNC\shell\open\command", "") == f'"{new}" "%1"'
    run("pwsh", "-NoProfile", "-Command", """
$ErrorActionPreference = 'Stop'
$w = New-Object -ComObject WScript.Shell
foreach ($dir in 'DesktopDirectory','Programs') {
    $folder = [Environment]::GetFolderPath($dir)
    $link = Join-Path $folder 'OriaSSH.lnk'
    if (!(Test-Path $link) -or (Test-Path (Join-Path $folder 'OriaTunnel.lnk'))) { throw "Shortcut migration failed in $folder" }
    if ($w.CreateShortcut($link).TargetPath -ine $env:ORIA_QA_EXPECTED_EXE) { throw "Incorrect shortcut target" }
}
""", env={**os.environ, "ORIA_QA_EXPECTED_EXE": str(new)})
    launch(new, profile)
    if not renaming:
        cli = folder / "oriassh.exe"
        user_path = winreg.ExpandEnvironmentStrings(value("Environment", "Path"))
        found = shutil.which("oriassh.exe", path=user_path)
        assert found and Path(found).samefile(cli), "The installed CLI is missing from the user PATH"
        verify_cli(cli, version)


def macos(temp, assets, arch, profile, version):
    name, baseline, _ = UPGRADE_BASELINES[version]
    mount, installed = temp / "volume", temp / f"{name}.app"
    dmg_arch = "x64" if arch == "x86_64" else arch
    run("hdiutil", "attach", str(previous(temp, dmg_arch + ".dmg", version)), "-mountpoint", str(mount), "-nobrowse", "-readonly")
    try:
        run("ditto", str(mount / installed.name), str(installed))
    finally:
        run("hdiutil", "detach", str(mount))
    exe = installed / "Contents/MacOS/oria-tunnel"
    info_path = installed / "Contents/Info.plist"
    assert plistlib.loads(info_path.read_bytes())["CFBundleShortVersionString"] == baseline
    launch(exe, profile)
    # Tauri replaces the bundle contents at the previously installed path.
    installed.rename(temp / "previous.app")
    installed.mkdir()
    updater = assets / f"OriaSSH_{version}_{arch}.app.tar.gz"
    run("tar", "-xzf", str(updater), "-C", str(installed), "--strip-components", "1")
    run("codesign", "--verify", "--deep", "--strict", str(installed))
    info = plistlib.loads(info_path.read_bytes())
    assert info["CFBundleShortVersionString"] == version
    assert info["CFBundleIdentifier"] == "com.oria-tunnel" and info["CFBundleExecutable"] == exe.name
    assert any("vnc" in item["CFBundleURLSchemes"] for item in info["CFBundleURLTypes"])
    launch(exe, profile)
    if version != "1.0.0":
        verify_cli(exe.with_name("oriassh"), version)


def workspace_sample():
    host = dict(id="upgrade-host", name="Upgrade fixture", address="127.0.0.1", port=1,
                user="fixture", identityFiles=[], source="manual", sourceFile=None, diagnostics=[],
                connection=dict(connectTimeoutSecs=15, keepaliveIntervalSecs=15, keepaliveMax=3),
                authMethod="auto", tags=[], hidden=False, identityAgent=None, identitiesOnly=False,
                proxyJump=None, fieldSources={}, configuredForwards=[])
    rule = dict(id="upgrade-forward", name="Upgrade forward", color=None, hostId=host["id"],
                bindAddress="127.0.0.1", bindPort=0, targetHost="127.0.0.1", targetPort=8080,
                kind="L", connection=None, noRemoteCommand=True, remoteCommand="", background=False,
                reconnect=dict(enabled=False, maxAttempts=0, initialDelaySecs=2, maxDelaySecs=60),
                autoConnect=False, repeatCommandOnReconnect=False)
    service = dict(id="upgrade-service", name="Upgrade service", hostIds=[host["id"]],
                   ruleIds=[rule["id"]], revision="upgrade-fixture", noLocalEnvironment=False,
                   actions=[], port=8080, executionEnabled=False)
    return dict(hosts=[host], rules=[rule], services=[service], trustedKeys={}, hostSnapshots={},
                hiddenHosts=["upgrade-fixture"], closeToTray=False, hostMetadata={}, sourceFiles=[],
                autoSyncHosts=False)


def main():
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or os.environ.get("GITHUB_ACTIONS") != "true":
        raise SystemExit("This installation check requires a disposable GitHub-hosted runner")
    arch, version = sys.argv[1:]
    if version not in UPGRADE_BASELINES:
        raise SystemExit("Unsupported upgrade target")
    windows_runner = os.name == "nt"
    data = Path(os.environ["APPDATA"]) if windows_runner else Path.home() / "Library/Application Support"
    profile = data / "com.oria-tunnel"
    config = profile / "connections.json"
    profile.mkdir(exist_ok=True, parents=True)
    sample = workspace_sample()
    with config.open("x", encoding="utf-8") as stream:
        json.dump(sample, stream)
    with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as folder:
        upgrade = windows if windows_runner else macos
        upgrade(Path(folder), Path("outputs/release-assets").resolve(), arch, profile, version)
    result = json.loads(config.read_text(encoding="utf-8"))
    assert "upgrade-fixture" in result["hiddenHosts"] and result["closeToTray"] is False
    for collection in ("hosts", "rules", "services"):
        assert [item["id"] for item in result[collection]] == [sample[collection][0]["id"]]
    baseline = UPGRADE_BASELINES[version][1]
    print(f"Verified {baseline} to {version} upgrade, restart, VNC registration and workspace retention")


if __name__ == "__main__":
    main()
