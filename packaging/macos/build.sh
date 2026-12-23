#!/usr/bin/env bash
set -euo pipefail
umask 022

repository=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
dist=$(cd -- "$1" && pwd)
version=$("$dist/ghrunner" version)
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(dev|alpha|beta|rc)\.[1-9][0-9]*)?$ ]]; then
    echo "Expected a valid version from the CLI" >&2
    exit 1
fi
test "$("$dist/ghrunner-desktop" --version)" = "$version"
architecture=$(go env GOARCH)
build_number=${GITHUB_RUN_NUMBER:-1}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

bundle_notices() {
    local directory=$1
    install -m644 "$dist/third-party-notices.tar.gz" \
        "$GHRUNNER_SQLCIPHER_NOTICES/SQLCipher-LICENSE.md" "$GHRUNNER_SQLCIPHER_NOTICES/SQLite-LICENSE.md" \
        "$GHRUNNER_SQLCIPHER_NOTICES/native-sqlcipher.cdx.json" "$directory/"
}

app="$work/image/GitHub Runner Manager.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m755 "$dist/ghrunner-desktop" "$app/Contents/MacOS/ghrunner-desktop"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "https://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>io.github.soykot360.GitHubRunnerManager</string>
    <key>CFBundleName</key><string>GitHub Runner Manager</string>
    <key>CFBundleExecutable</key><string>ghrunner-desktop</string>
    <key>CFBundleIconFile</key><string>icon.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${version%%-*}</string>
    <key>CFBundleVersion</key><string>$build_number</string>
    <key>RunnerManagerVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>26.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
bundle_notices "$app/Contents/Resources"
install -m644 "$repository/desktop/branding/icon.icns" "$app/Contents/Resources/icon.icns"
codesign --force --sign - --timestamp=none "$app"

cli="$work/ghrunner-cli"
mkdir -p "$cli/licenses"
install -m755 "$dist/ghrunner" "$cli/ghrunner"
bundle_notices "$cli/licenses"
codesign --force --sign - --timestamp=none --identifier io.github.soykot360.ghrunner "$cli/ghrunner"

suffix="${version}_macos_${architecture}"
tar -C "$work" -czf "$work/ghrunner-cli_$suffix.tar.gz" ghrunner-cli
ln -s /Applications "$work/image/Applications"
printf '%s\n' 'Drag GitHub Runner Manager to Applications.' \
    'Open the app from Applications, then eject this disk image.' > "$work/image/Drag App to Applications.txt"
"${GHRUNNER_DMG_PYTHON:-python3}" "$repository/packaging/macos/finder-layout.py" "$work/image"
# macOS sometimes still holds the temporary volume: "create failed - Resource busy".
for attempt in 1 2 3; do
    if hdiutil create -ov -fs HFS+ -format UDZO -volname 'GitHub Runner Manager' -srcfolder "$work/image" "$work/ghrunner-desktop_$suffix.dmg"; then break; fi
    if ((attempt == 3)); then exit 1; fi
    echo "Creating the disk image failed (attempt $attempt of 3); trying again" >&2
    sleep $((attempt * 5))
done
mv "$work/ghrunner-cli_$suffix.tar.gz" "$work/ghrunner-desktop_$suffix.dmg" "$dist/"
install -m644 "$GHRUNNER_SQLCIPHER_NOTICES/native-sqlcipher.cdx.json" "$dist/"
