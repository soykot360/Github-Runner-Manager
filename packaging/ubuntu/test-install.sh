#!/usr/bin/env bash
# Install only on a disposable Ubuntu test host.
set -euo pipefail

output=$(realpath "$1")
version=$2
architecture=$(dpkg --print-architecture)
case "$(sed -n "s/^VERSION_ID=//p" /etc/os-release | tr -d '"')" in
    26.04) series= ;;
    24.04) series=ubuntu2404_ ;;
    *) echo "Unsupported Ubuntu release" >&2; exit 1 ;;
esac
cli="$output/ghrunner-cli_${version}_${series}${architecture}.deb"
desktop="$output/ghrunner-desktop_${version}_${series}${architecture}.deb"

for package in "$cli" "$desktop"; do
    test "$(dpkg-deb -f "$package" Version)" = "${version/-/\~}"
    test "$(dpkg-deb -f "$package" Architecture)" = "$architecture"
done
# A headless server must not get a keyring and its desktop stack with the CLI.
test -z "$(dpkg-deb -f "$cli" Recommends)"
test "$(dpkg-deb -f "$cli" Suggests)" = gnome-keyring
grep -q gnome-keyring <<<"$(dpkg-deb -f "$desktop" Recommends)"
for name in ghrunner-cli ghrunner-desktop; do
    if [[ $(dpkg-query -W -f='${Status}' "$name" 2>/dev/null) == 'install ok installed' ]]; then
        echo "Package already installed: $name" >&2
        exit 1
    fi
done

state=$(mktemp -d)
cleanup() {
    sudo dpkg --purge ghrunner-desktop ghrunner-cli
    rm -rf -- "$state"
}
trap cleanup EXIT
for component in cli desktop; do
    name="ghrunner-${component}_${version}_${series}${architecture}"
    tar -xf "$output/$name.tar.gz" -C "$state"
    test -s "$state/$name/INSTALL.txt"
    test -s "$state/$name/third-party-notices.tar.gz"
done
test "$("$state/ghrunner-cli_${version}_${series}${architecture}/ghrunner" version)" = "$version"
test "$("$state/ghrunner-desktop_${version}_${series}${architecture}/ghrunner-desktop" --version)" = "$version"
if [[ "$series" = ubuntu2404_ ]]; then
    # The launch below proves the shipped AppArmor profile only while Ubuntu's restriction is on.
    test "$(sysctl -n kernel.apparmor_restrict_unprivileged_userns)" = 1
fi
sudo apt-get -y install --no-install-recommends "$cli" "$desktop"
if [[ "$series" = ubuntu2404_ ]]; then
    sudo grep -q '^ghrunner-desktop (unconfined)$' /sys/kernel/security/apparmor/profiles
fi
cmp "$(dirname "$0")/../../desktop/branding/icon-256.png" /usr/share/icons/hicolor/256x256/apps/io.github.soykot360.GitHubRunnerManager.png
desktop-file-validate /usr/share/applications/io.github.soykot360.GitHubRunnerManager.desktop
test "$(/usr/bin/ghrunner-desktop --version)" = "$version"
for name in ghrunner-cli ghrunner-desktop; do
    tar -xOf "/usr/share/doc/$name/third-party-notices.tar.gz" ./THIRD_PARTY_NOTICES.md > "$state/$name-notices.md"
    test -s "$state/$name-notices.md"
done

export RUNNER_CLI_PACKAGE="$cli" RUNNER_DESKTOP_PACKAGE="$desktop"

export XDG_CONFIG_HOME="$state/config"
export XDG_DATA_HOME="$state/data"
mkdir -m 700 "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
dbus-run-session -- bash -e -s -- "$version" <<'SCRIPT'
    printf '%s' ci-test-password | gnome-keyring-daemon --unlock --components=secrets
    gdbus wait --session --timeout 20 org.freedesktop.secrets # else the first question starts a second one
    test "$(/usr/bin/ghrunner version)" = "$1"
    /usr/bin/ghrunner doctor
    /usr/bin/ghrunner database check | grep -E '"integrity"[[:space:]]*:[[:space:]]*"ok"'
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
    sudo apt-get -y install --reinstall "$RUNNER_CLI_PACKAGE" "$RUNNER_DESKTOP_PACKAGE"
    /usr/bin/ghrunner database check | grep -E '"integrity"[[:space:]]*:[[:space:]]*"ok"'
SCRIPT
sudo dpkg --purge ghrunner-desktop ghrunner-cli
test ! -e /usr/bin/ghrunner
test ! -e /usr/bin/ghrunner-desktop
test ! -e /usr/share/applications/io.github.soykot360.GitHubRunnerManager.desktop
test -d "$XDG_CONFIG_HOME/GitHubRunnerManager"
test ! -e /etc/apparmor.d/ghrunner-desktop
