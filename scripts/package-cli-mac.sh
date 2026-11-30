#!/bin/bash
# Install the desktop app and one stable command in a single macOS transaction.
set -euo pipefail
app=$1
output=$2
test -x "$app/Contents/MacOS/oriassh"
version=$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$app/Contents/Info.plist")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/scripts"
ln -s /Applications/OriaSSH.app/Contents/MacOS/oriassh "$work/bin/oriassh"
cat > "$work/scripts/preinstall" <<'CHECK'
#!/bin/sh
destination="$3/usr/local/bin/oriassh"
if [ -e "$destination" ] || [ -L "$destination" ]; then
  [ "$(readlink "$destination")" = "/Applications/OriaSSH.app/Contents/MacOS/oriassh" ] || exit 1
fi
CHECK
chmod 755 "$work/scripts/preinstall"
# Disable bundle relocation: the CLI link must address this installed copy.
mkdir "$work/apps"
ditto "$app" "$work/apps/OriaSSH.app"
pkgbuild --analyze --root "$work/apps" "$work/apps.plist"
for ((i=0; ; i++)); do
  /usr/libexec/PlistBuddy -c "Print :$i:RootRelativeBundlePath" "$work/apps.plist" >/dev/null 2>&1 || break
  if /usr/libexec/PlistBuddy -c "Print :$i:BundleIsRelocatable" "$work/apps.plist" >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Set :$i:BundleIsRelocatable false" "$work/apps.plist"
  else
    /usr/libexec/PlistBuddy -c "Add :$i:BundleIsRelocatable bool false" "$work/apps.plist"
  fi
done
pkgbuild --root "$work/apps" --component-plist "$work/apps.plist" --install-location /Applications --identifier com.oria-tunnel.desktop --version "$version" "$work/app.pkg"
pkgbuild --root "$work/bin" --scripts "$work/scripts" --install-location /usr/local/bin --identifier com.oria-tunnel.cli --version "$version" "$work/cli.pkg"
sign=()
if [[ -n "${ORIASSH_INSTALLER_IDENTITY:-}" ]]; then sign+=(--sign "$ORIASSH_INSTALLER_IDENTITY" --timestamp); fi
productbuild ${sign[@]+"${sign[@]}"} --package "$work/app.pkg" --package "$work/cli.pkg" "$work/OriaSSH.pkg"
mv -f "$work/OriaSSH.pkg" "$output"
