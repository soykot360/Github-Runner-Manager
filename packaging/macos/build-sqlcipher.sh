#!/usr/bin/env bash
set -euo pipefail
umask 022

install_dir=$1
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
version=4.22.0
archive_sha=da37fa00352b7f95fbea49edbe564bceb6279ba780fe011caf6c3bf4d9807089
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

mkdir -p "$install_dir/bin" "$install_dir/include" "$install_dir/lib" "$install_dir/share/sqlcipher"
install -m755 sqlite3 "$install_dir/bin/sqlcipher"
install -m644 sqlite3.h "$install_dir/include/"
install -m644 libsqlite3.a "$install_dir/lib/libsqlcipher.a"
install -m644 "$source_dir/LICENSE.md" "$install_dir/share/sqlcipher/SQLCipher-LICENSE.md"
install -m644 "$source_dir/SQLITE_LICENSE.md" "$install_dir/share/sqlcipher/SQLite-LICENSE.md"
# cgo asks pkg-config for this one library. macOS has none, and Homebrew's no longer
# comes prebuilt for Intel, so this answers instead.
cat > "$install_dir/bin/pkg-config" <<PKGCONFIG
#!/bin/sh
case "\$*" in
"--cflags sqlcipher" | "--cflags -- sqlcipher") echo '"-I$install_dir/include"' ;;
"--libs sqlcipher" | "--libs -- sqlcipher") echo '"$install_dir/lib/libsqlcipher.a" -framework Security -framework CoreFoundation -lz' ;;
*) echo "pkg-config: only sqlcipher is available here, not: \$*" >&2; exit 1 ;;
esac
PKGCONFIG
chmod 755 "$install_dir/bin/pkg-config"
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
