#!/usr/bin/env bash
set -euo pipefail

version=4.20.0-1
case "${MSYSTEM:-}" in
    UCRT64)
        repo=ucrt64
        name=mingw-w64-ucrt-x86_64-sqlcipher
        digest=65a59f75f01e912a29c4469c45f0bdd74053d029045a47bd7bafb01602b536fa
        ;;
    CLANGARM64)
        repo=clangarm64
        name=mingw-w64-clang-aarch64-sqlcipher
        digest=c6de278e2e38b94b4057b9e6a670b4dd2e58c69cfc4ace004506146d01b805b7
        ;;
    *)
        echo "SQLCipher requires the UCRT64 or CLANGARM64 toolchain" >&2
        exit 1
        ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
package="$work/$name-$version-any.pkg.tar.zst"
url="https://repo.msys2.org/mingw/$repo/${package##*/}"
curl --fail --silent --show-error --proto '=https' --retry 2 --max-time 60 --output "$package" "$url"
printf '%s  %s\n' "$digest" "$package" | sha256sum --check --strict
curl --fail --silent --show-error --proto '=https' --retry 2 --max-time 60 --output "$package.sig" "$url.sig"
config="$work/pacman.conf"
sed -E 's/^[[:space:]]*LocalFileSigLevel[[:space:]]*=.*/LocalFileSigLevel = Required TrustedOnly/' /etc/pacman.conf > "$config"
grep -Fxq 'LocalFileSigLevel = Required TrustedOnly' "$config"
pacman --config "$config" --noconfirm -U "$package"
test "$(pacman -Q "$name")" = "$name $version"
