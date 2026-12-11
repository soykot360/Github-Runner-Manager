#!/usr/bin/env bash
set -euo pipefail
umask 022

repository=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
dist=$(realpath "$1")
[[ -x "$dist/ghrunner" && -x "$dist/ghrunner-desktop" && -f "$dist/third-party-notices.tar.gz" ]]
version=$("$dist/ghrunner" version)
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(dev|alpha|beta|rc)\.[1-9][0-9]*)?$ ]]; then
    echo "Expected a valid version from the CLI" >&2
    exit 1
fi
test "$("$dist/ghrunner-desktop" --version)" = "$version"
package_version=${version/-/\~}
architecture=$(dpkg --print-architecture)
# Each supported Ubuntu LTS links its own libraries: 26.04 keeps the untagged names, 24.04 is tagged ubuntu2404.
ubuntu=$(sed -n "s/^VERSION_ID=//p" /etc/os-release | tr -d '"')
case "$ubuntu" in
    26.04) series= ;;
    24.04) series=ubuntu2404_ ;;
    *) echo "Unsupported Ubuntu release: $ubuntu (supported: 24.04, 26.04)" >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
mkdir debian
printf 'Source: github-runner-manager\nSection: utils\nPriority: optional\nMaintainer: GitHub Runner Manager contributors\n' > debian/control

make_package() {
    # The CLI is also the headless server package: a keyring there would pull in a desktop stack and PAM changes.
    local name=$1 executable=$2 description=$3 relations='Suggests: gnome-keyring' stage dependencies
    stage="$work/$name"
    install -Dm755 "$dist/$executable" "$stage/usr/bin/$executable"
    install -Dm644 "$repository/LICENSE" "$stage/usr/share/doc/$name/copyright"
    install -Dm644 "$dist/third-party-notices.tar.gz" "$stage/usr/share/doc/$name/third-party-notices.tar.gz"
    if [[ "$name" = ghrunner-desktop ]]; then
        relations='Recommends: gnome-keyring, pkexec'
        install -Dm644 "$repository/desktop/branding/icon-256.png"             "$stage/usr/share/icons/hicolor/256x256/apps/io.github.soykot360.GitHubRunnerManager.png"
        install -Dm644 "$repository/packaging/ubuntu/io.github.soykot360.GitHubRunnerManager.desktop" \
            "$stage/usr/share/applications/io.github.soykot360.GitHubRunnerManager.desktop"
    fi
    dependencies=$(dpkg-shlibdeps -O "$stage/usr/bin/$executable")
    [[ "$dependencies" == shlibs:Depends=?* ]]
    mkdir -p "$stage/DEBIAN"
    if [[ "$name" = ghrunner-desktop && "$ubuntu" = 24.04 ]]; then
        install -Dm644 "$repository/packaging/ubuntu/ghrunner-desktop.apparmor" "$stage/etc/apparmor.d/ghrunner-desktop"
        echo /etc/apparmor.d/ghrunner-desktop > "$stage/DEBIAN/conffiles"
        # Load and unload the profile the way dh_apparmor does; never fail where AppArmor is off (containers).
        cat > "$stage/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = configure ] && aa-enabled --quiet 2>/dev/null; then
    apparmor_parser -r -T -W /etc/apparmor.d/ghrunner-desktop || true
fi
SCRIPT
        cat > "$stage/DEBIAN/prerm" <<'SCRIPT'
#!/bin/sh
set -e
if [ "$1" = remove ] && aa-enabled --quiet 2>/dev/null; then
    apparmor_parser -R /etc/apparmor.d/ghrunner-desktop || true
fi
SCRIPT
        chmod 755 "$stage/DEBIAN/postinst" "$stage/DEBIAN/prerm"
    fi
    cat > "$stage/DEBIAN/control" <<CONTROL
Package: $name
Version: $package_version
Section: utils
Priority: optional
Architecture: $architecture
Maintainer: GitHub Runner Manager contributors <github+package@users.noreply.github.com>
Depends: ${dependencies#shlibs:Depends=}, ca-certificates
$relations
Homepage: https://github.com/soykot360/Github-Runner-Manager
Description: $description
 Development preview for account discovery and verified runner staging.
CONTROL
    local artifact="${name}_${version}_${series}${architecture}"
    dpkg-deb --root-owner-group --build "$stage" "$work/$artifact.deb"
    mkdir -p "$work/$artifact"
    install -m755 "$dist/$executable" "$work/$artifact/"
    install -m644 "$repository/LICENSE" "$dist/third-party-notices.tar.gz" "$work/$artifact/"
    printf 'Ubuntu %s %s native runtime dependencies:\n%s, ca-certificates\n\nAccount commands require Secret Service in the user session.\n' \
        "$ubuntu" "$architecture" "${dependencies#shlibs:Depends=}" > "$work/$artifact/INSTALL.txt"
    if [[ "$name" = ghrunner-desktop && "$ubuntu" = 24.04 ]]; then
        printf '\nOn Ubuntu 24.04 the desktop app needs the AppArmor profile the DEB installs\n(/etc/apparmor.d/ghrunner-desktop): without it WebKit cannot start its sandbox. Install the DEB.\n' \
            >> "$work/$artifact/INSTALL.txt"
    fi
    tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -czf "$work/$artifact.tar.gz" "$artifact"
}

make_package ghrunner-cli ghrunner 'GitHub Runner Manager command-line interface'
make_package ghrunner-desktop ghrunner-desktop 'GitHub Runner Manager desktop application'
mv -- "$work/"*.deb "$work/"*.tar.gz "$dist/"
