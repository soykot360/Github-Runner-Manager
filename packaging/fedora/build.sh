#!/usr/bin/env bash
# Package binaries built natively on Fedora as RPMs. Run inside the Fedora
# release the packages are for: dependencies come from the binaries' own
# library links.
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
# RPM sorts ~ before release versions, as Debian does.
rpm_version=${version/-/\~}
case "$(rpm --eval '%{_arch}')" in
    x86_64) architecture=amd64 ;;
    aarch64) architecture=arm64 ;;
    *) echo "Unsupported architecture" >&2; exit 1 ;;
esac
release=$(rpm --eval '%{fedora}')
[[ "$release" =~ ^[0-9]+$ ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

make_package() {
    local name=$1 executable=$2 summary=$3 recommends=$4 suggests=${5:-} extra_install='' extra_files=''
    if [[ "$name" = ghrunner-desktop ]]; then
        extra_install="install -Dm644 '$repository/desktop/branding/icon-256.png' %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/io.github.soykot360.GitHubRunnerManager.png
install -Dm644 '$repository/packaging/ubuntu/io.github.soykot360.GitHubRunnerManager.desktop' %{buildroot}%{_datadir}/applications/io.github.soykot360.GitHubRunnerManager.desktop"
        extra_files="%{_datadir}/icons/hicolor/256x256/apps/io.github.soykot360.GitHubRunnerManager.png
%{_datadir}/applications/io.github.soykot360.GitHubRunnerManager.desktop"
    fi
    cat > "$work/$name.spec" <<SPEC
%global debug_package %{nil}
Name: $name
Version: $rpm_version
Release: 1%{?dist}
Summary: $summary
License: Apache-2.0
URL: https://github.com/soykot360/Github-Runner-Manager
Requires: ca-certificates
Recommends: $recommends
${suggests:+Suggests: $suggests}

%description
Development preview for account discovery, verified runner staging and
self-hosted runner management.

%install
install -Dm755 '$dist/$executable' %{buildroot}%{_bindir}/$executable
install -Dm644 '$repository/LICENSE' %{buildroot}%{_licensedir}/$name/LICENSE
install -Dm644 '$dist/third-party-notices.tar.gz' %{buildroot}%{_licensedir}/$name/third-party-notices.tar.gz
$extra_install

%files
%{_bindir}/$executable
%license %{_licensedir}/$name/LICENSE
%license %{_licensedir}/$name/third-party-notices.tar.gz
$extra_files
SPEC
    rpmbuild --quiet -bb --define "_topdir $work/rpm" "$work/$name.spec"
    install -m644 "$work"/rpm/RPMS/*/"$name"-*.rpm "$dist/${name}_${version}_fedora${release}_${architecture}.rpm"
}

# What the .NET-based Actions runner (it loads libssl.so.3, not Fedora 45's OpenSSL 4) and folder
# grants need; on apt systems the app installs these itself.
runner='libicu, krb5-libs, openssl3-libs, zlib-ng-compat, acl'
# The CLI is also the headless server package: only suggest a keyring, which would pull in a desktop stack.
make_package ghrunner-cli ghrunner 'GitHub Runner Manager command-line interface' "$runner" gnome-keyring
make_package ghrunner-desktop ghrunner-desktop 'GitHub Runner Manager desktop application' "gnome-keyring, polkit, $runner"
