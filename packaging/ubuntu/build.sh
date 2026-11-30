#!/usr/bin/env bash
set -euo pipefail
umask 022

repository=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
dist=$(realpath "$1")
[[ -x "$dist/ghrunner" && -x "$dist/ghrunner-desktop" ]]
version=$("$dist/ghrunner" version)
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-dev\.[0-9]+$ ]]; then
    echo "Expected a development preview version from the CLI" >&2
    exit 1
fi
architecture=$(dpkg --print-architecture)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
mkdir debian
printf 'Source: github-runner-manager\nSection: utils\nPriority: optional\nMaintainer: GitHub Runner Manager contributors\n' > debian/control

make_package() {
    local name=$1 executable=$2 description=$3 stage dependencies
    stage="$work/$name"
    install -Dm755 "$dist/$executable" "$stage/usr/bin/$executable"
    install -Dm644 "$repository/LICENSE" "$stage/usr/share/doc/$name/copyright"
    if [[ "$name" = ghrunner-desktop ]]; then
        install -Dm644 "$repository/packaging/ubuntu/io.github.soykot360.GitHubRunnerManager.desktop" \
            "$stage/usr/share/applications/io.github.soykot360.GitHubRunnerManager.desktop"
    fi
    dependencies=$(dpkg-shlibdeps -O "$stage/usr/bin/$executable")
    [[ "$dependencies" == shlibs:Depends=?* ]]
    mkdir -p "$stage/DEBIAN"
    cat > "$stage/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Section: utils
Priority: optional
Architecture: $architecture
Maintainer: GitHub Runner Manager contributors <github+package@users.noreply.github.com>
Depends: ${dependencies#shlibs:Depends=}, ca-certificates
Recommends: gnome-keyring
Homepage: https://github.com/soykot360/Github-Runner-Manager
Description: $description
 Development preview for account discovery and verified runner staging.
CONTROL
    dpkg-deb --root-owner-group --build "$stage" "$work/${name}_${version}_${architecture}.deb"
}

make_package ghrunner-cli ghrunner 'GitHub Runner Manager command-line interface'
make_package ghrunner-desktop ghrunner-desktop 'GitHub Runner Manager desktop application'
mv -- "$work/"*.deb "$dist/"
