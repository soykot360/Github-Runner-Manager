#!/usr/bin/env bash
set -euo pipefail

dist=$(cd -- "$1" && pwd)
version=$2
arch=$([[ $(uname -m) == arm64 ]] && echo arm64 || echo amd64)
sandbox=$(mktemp -d)
app_process=
mounted=
cleanup() {
    if [[ -n "$app_process" ]]; then
        kill "$app_process" 2>/dev/null || true
        wait "$app_process" 2>/dev/null || true
    fi
    if [[ -n "$mounted" ]]; then
        hdiutil detach "$sandbox/mount"
    fi
    rm -rf -- "$sandbox"
}
trap cleanup EXIT
mkdir "$sandbox/mount"
image="$dist/ghrunner-desktop_${version}_macos_${arch}.dmg"
hdiutil verify "$image"
hdiutil attach -readonly -nobrowse -mountpoint "$sandbox/mount" "$image"
mounted=1
test -L "$sandbox/mount/Applications"
test "$(readlink "$sandbox/mount/Applications")" = /Applications
test -s "$sandbox/mount/.DS_Store"
grep -Fx 'Drag GitHub Runner Manager to Applications.' "$sandbox/mount/Drag App to Applications.txt"
"${GHRUNNER_DMG_PYTHON:-python3}" - "$sandbox/mount/.DS_Store" <<'PYTHON'
import sys
from ds_store import DSStore
with DSStore.open(sys.argv[1], "r") as store:
    app = store["GitHub Runner Manager.app"]["Iloc"]
    target = store["Applications"]["Iloc"]
    instructions = store["Drag App to Applications.txt"]["Iloc"]
    assert app[0] < instructions[0] < target[0] and app[1] == target[1] < instructions[1] < 230
    assert store["."]["bwsp"]["WindowBounds"] == "{{180, 150}, {570, 390}}"
PYTHON
mkdir "$sandbox/Applications"
app="$sandbox/Applications/GitHub Runner Manager.app"
ditto "$sandbox/mount/GitHub Runner Manager.app" "$app"
hdiutil detach "$sandbox/mount"
mounted=
codesign --verify --deep --strict --verbose=2 "$app"
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIconFile' "$app/Contents/Info.plist")" = icon.icns
cmp "$app/Contents/Resources/icon.icns" "$(dirname "$0")/../../desktop/branding/icon.icns"
test "$(lipo -archs "$app/Contents/MacOS/ghrunner-desktop")" = "$([[ "$arch" == arm64 ]] && echo arm64 || echo x86_64)"
test "$(/usr/libexec/PlistBuddy -c 'Print :RunnerManagerVersion' "$app/Contents/Info.plist")" = "$version"
test "$("$app/Contents/MacOS/ghrunner-desktop" --version)" = "$version"

tar -xzf "$dist/ghrunner-cli_${version}_macos_${arch}.tar.gz" -C "$sandbox"
cli="$sandbox/ghrunner-cli/ghrunner"
codesign --verify --strict --verbose=2 "$cli"
test -s "$sandbox/ghrunner-cli/licenses/third-party-notices.tar.gz"
test -s "$app/Contents/Resources/third-party-notices.tar.gz"
test "$("$cli" version)" = "$version"
"$cli" doctor
for binary in "$cli" "$app/Contents/MacOS/ghrunner-desktop"; do
    test "$(vtool -show-build "$binary" | awk '/minos/ {print $2}')" = 26.0
    if otool -L "$binary" | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)'; then
        echo 'Unexpected runtime library load path' >&2
        exit 1
    fi
done

if [[ ${GHRUNNER_TEST_PACKAGE_LAUNCH:-0} == 1 ]]; then
    mkdir -m 700 "$sandbox/home"
    HOME="$sandbox/home" "$app/Contents/MacOS/ghrunner-desktop" > "$sandbox/desktop.log" 2>&1 &
    app_process=$!
    sleep 5
    if ! kill -0 "$app_process"; then
        cat "$sandbox/desktop.log" >&2
        exit 1
    fi
    kill "$app_process"
    wait "$app_process" 2>/dev/null || true
    app_process=
fi

# Simulate removing only the installed bundle. The user's profile directory is separate.
mkdir -p "$sandbox/Applications/unrelated"
mv "$app" "$sandbox/removed-app"
test ! -e "$app"
test -d "$sandbox/Applications/unrelated"
