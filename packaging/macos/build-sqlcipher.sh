#!/usr/bin/env bash
set -euo pipefail
umask 022

install_dir=$1
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
version=4.20.0
archive_sha=38705f51b61ac0636a5fd064f9a77fafabc7227b2aa2513f1b14c8bb1102affc
source_url="https://github.com/sqlcipher/sqlcipher/archive/refs/tags/v$version.tar.gz"
curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 2 --max-time 180 "$source_url" -o "$work/source.tar.gz"
printf '%s  %s\n' "$archive_sha" "$work/source.tar.gz" | shasum -a 256 --check
tar -xzf "$work/source.tar.gz" -C "$work"
source_dir="$work/sqlcipher-$version"
mkdir "$work/build"
cd "$work/build"
export MACOSX_DEPLOYMENT_TARGET=26.0
"$source_dir/configure" --with-tempstore=yes --disable-tcl --disable-readline --disable-load-extension --disable-shared --enable-static \
    CFLAGS='-O2 -DSQLITE_HAS_CODEC -DSQLCIPHER_CRYPTO_CC -DSQLITE_EXTRA_INIT=sqlcipher_extra_init -DSQLITE_EXTRA_SHUTDOWN=sqlcipher_extra_shutdown' \
    LDFLAGS='-framework Security -framework CoreFoundation'
make -j "$(sysctl -n hw.logicalcpu)" sqlite3 libsqlite3.a
test "$(./sqlite3 :memory: "PRAGMA key='provider-test'; PRAGMA cipher_provider;" | tail -n 1)" = commoncrypto
test "$(./sqlite3 :memory: 'PRAGMA cipher_version;')" = "$version community"

mkdir -p "$install_dir/bin" "$install_dir/include" "$install_dir/lib/pkgconfig" "$install_dir/share/sqlcipher"
install -m755 sqlite3 "$install_dir/bin/sqlcipher"
install -m644 sqlite3.h "$install_dir/include/"
install -m644 libsqlite3.a "$install_dir/lib/libsqlcipher.a"
install -m644 "$source_dir/LICENSE.md" "$install_dir/share/sqlcipher/SQLCipher-LICENSE.md"
install -m644 "$source_dir/SQLITE_LICENSE.md" "$install_dir/share/sqlcipher/SQLite-LICENSE.md"
cat > "$install_dir/lib/pkgconfig/sqlcipher.pc" <<PKGCONFIG
prefix=$install_dir
Name: SQLCipher
Description: SQLCipher Community Edition with CommonCrypto
Version: $version
Libs: "$install_dir/lib/libsqlcipher.a" -framework Security -framework CoreFoundation -lz
Cflags: -I\${prefix}/include
PKGCONFIG
cat > "$install_dir/share/sqlcipher/native-sqlcipher.cdx.json" <<SBOM
{
  "bomFormat": "CycloneDX",
  "specVersion": "1.6",
  "version": 1,
  "components": [{
    "type": "library",
    "name": "SQLCipher",
    "version": "$version",
    "purl": "pkg:github/sqlcipher/sqlcipher@v$version",
    "licenses": [{"license": {"id": "BSD-3-Clause"}}],
    "externalReferences": [{
      "type": "distribution",
      "url": "$source_url",
      "hashes": [{"alg": "SHA-256", "content": "$archive_sha"}]
    }],
    "properties": [{"name": "org.github-runner-manager:crypto-provider", "value": "CommonCrypto"}]
  }]
}
SBOM
