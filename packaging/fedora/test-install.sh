#!/usr/bin/env bash
# Install only on a disposable Fedora test host or container.
set -euo pipefail

output=$(realpath "$1")
version=$2
as_root() { if [[ $(id -u) = 0 ]]; then "$@"; else sudo "$@"; fi; }
case "$(rpm --eval '%{_arch}')" in x86_64) architecture=amd64 ;; aarch64) architecture=arm64 ;; esac
release=$(rpm --eval '%{fedora}')
cli="$output/ghrunner-cli_${version}_fedora${release}_${architecture}.rpm"
desktop="$output/ghrunner-desktop_${version}_fedora${release}_${architecture}.rpm"

for package in "$cli" "$desktop"; do
    test "$(rpm -qp --qf '%{VERSION}' "$package")" = "${version/-/\~}"
    grep -qx libicu <<<"$(rpm -qp --recommends "$package")"
done
# A headless server must not get a keyring and its desktop stack with the CLI.
if grep -q gnome-keyring <<<"$(rpm -qp --recommends "$cli")"; then
    echo "The CLI RPM must not recommend gnome-keyring" >&2
    exit 1
fi
grep -qx gnome-keyring <<<"$(rpm -qp --suggests "$cli")"
grep -qx gnome-keyring <<<"$(rpm -qp --recommends "$desktop")"
if rpm -q ghrunner-cli ghrunner-desktop >/dev/null 2>&1; then
    echo "Run package tests on a host without ghrunner packages" >&2
    exit 1
fi

state=$(mktemp -d)
cleanup() {
    as_root dnf -y -q remove ghrunner-desktop ghrunner-cli >/dev/null 2>&1 || true
    rm -rf -- "$state"
}
trap cleanup EXIT
as_root dnf -y -q install "$cli" "$desktop"
cmp "$(dirname "$0")/../../desktop/branding/icon-256.png" /usr/share/icons/hicolor/256x256/apps/io.github.soykot360.GitHubRunnerManager.png
desktop-file-validate /usr/share/applications/io.github.soykot360.GitHubRunnerManager.desktop
test "$(/usr/bin/ghrunner-desktop --version)" = "$version"
for name in ghrunner-cli ghrunner-desktop; do
    tar -xOf "/usr/share/licenses/$name/third-party-notices.tar.gz" ./THIRD_PARTY_NOTICES.md > "$state/$name-notices.md"
    test -s "$state/$name-notices.md"
done

# The Secret Service daemon refuses to run as root, so a root test (a CI
# container) uses a throwaway user for the session.
as_user() { if [[ $(id -u) = 0 ]]; then runuser -u ghrunner-test -- "$@"; else "$@"; fi; }
if [[ $(id -u) = 0 ]] && ! id ghrunner-test >/dev/null 2>&1; then useradd -m ghrunner-test; fi
config="$state/config" data="$state/data"
mkdir -m 700 "$config" "$data"
[[ $(id -u) != 0 ]] || chown ghrunner-test: "$state" "$config" "$data"
session() {
    as_user env XDG_CONFIG_HOME="$config" XDG_DATA_HOME="$data" dbus-run-session -- bash -e -s -- "$version" "$1" <<'SCRIPT'
    printf '%s' ci-test-password | gnome-keyring-daemon --unlock --components=secrets >/dev/null
    gdbus wait --session --timeout 20 org.freedesktop.secrets # else the first question starts a second one
    test "$(/usr/bin/ghrunner version)" = "$1"
    /usr/bin/ghrunner database check | grep -E '"integrity"[[:space:]]*:[[:space:]]*"ok"'
    [[ "$2" = full ]] || exit 0
    /usr/bin/ghrunner doctor
    GDK_BACKEND=x11 xvfb-run -a bash -e -c '
        /usr/bin/ghrunner-desktop &
        pid=$!
        close_app() {
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        }
        trap close_app EXIT
        timeout 30s xdotool search --sync --onlyvisible --name "^GitHub Runner Manager$"
        kill -0 "$pid"
    '
SCRIPT
}
session full
# Reinstalling keeps the encrypted database and its key usable.
as_root dnf -y -q reinstall "$cli" "$desktop"
session check
as_root dnf -y -q remove ghrunner-desktop ghrunner-cli
test ! -e /usr/bin/ghrunner
test ! -e /usr/bin/ghrunner-desktop
test ! -e /usr/share/applications/io.github.soykot360.GitHubRunnerManager.desktop
test -d "$config/GitHubRunnerManager"
