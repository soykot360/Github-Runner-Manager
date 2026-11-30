#!/usr/bin/env bash
set -euo pipefail

dist=$(cd -- "$1" && pwd)
version=$2
arch=$(go env GOARCH)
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
app="$sandbox/GitHub Runner Manager.app"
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
test -s "$sandbox/ghrunner-cli/licenses/SQLCipher-LICENSE.md"
test -s "$app/Contents/Resources/SQLCipher-LICENSE.md"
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
fi
