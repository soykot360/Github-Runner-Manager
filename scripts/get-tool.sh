#!/usr/bin/env bash
# get-tool.sh NAME — prints the path of a pinned tool (tool-versions.env), downloading it on first use.
# get-tool.sh list  — the pinned tools and whether they are cached here      fetch — download all (to work offline)
# The download's SHA-256 is verified before anything is unpacked, and what was unpacked is checked again on every
# use: a cached tool that got damaged is fetched anew (whoever can write there could change the checksum as well). Cache: $RUNNER_TEMP in CI (gone with the job, so a job can't
# poison the next one), else ~/.cache/local-ci.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=/dev/null
. "$HERE/tool-versions.env"
name="${1:-}"
cache="${RUNNER_TEMP:-${XDG_CACHE_HOME:-$HOME/.cache}}/local-ci"
sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
good() { [ -x "$1" ] && [ -f "$1.sha256" ] && [ "$(cat "$1.sha256")" = "$(sum "$1")" ]; }   # good BIN — cached and unchanged
case "$name" in list|fetch)
  rc=0
  while read -r key v; do
    n="$(printf '%s' "$key" | tr 'A-Z_' 'a-z-')"
    if [ "$name" = fetch ]; then "$0" "$n" >/dev/null || { rc=1; continue; }; fi
    if good "$cache/$n-$v"; then echo "$n $v cached"; else echo "$n $v not cached"; fi
  done < <(sed -nE 's/^([A-Z_]+)_LINUX_X64=.*/\1/p' "$HERE/tool-versions.env" | while read -r k; do v="${k}_VERSION"; echo "$k ${!v}"; done)
  exit $rc ;;
esac

case "$(uname -s)" in Linux) os=linux ;; Darwin) os=darwin ;; *) echo "get-tool: unsupported system $(uname -s)" >&2; exit 1 ;; esac
case "$(uname -m)" in x86_64|amd64) arch=x64 ;; aarch64|arm64) arch=arm64 ;; *) echo "get-tool: unsupported CPU $(uname -m)" >&2; exit 1 ;; esac
goarch=amd64 rust=x86_64; [ "$arch" = x64 ] || { goarch=arm64 rust=aarch64; }
triple="$rust-unknown-linux-gnu"; [ "$os" = linux ] || triple="$rust-apple-darwin"
var() { printf '%s' "$1" | tr 'a-z-' 'A-Z_'; }
key="$(var "$name")"; v="${key}_VERSION"; version="${!v:-}"
[ -n "$version" ] || { echo "get-tool: no pinned tool called \"$name\"" >&2; exit 2; }
base=https://github.com
case "$name" in
  gitleaks)    url="$base/gitleaks/gitleaks/releases/download/v$version/gitleaks_${version}_${os}_$arch.tar.gz" ;;
  actionlint)  url="$base/rhysd/actionlint/releases/download/v$version/actionlint_${version}_${os}_$goarch.tar.gz" ;;
  shellcheck)  url="$base/koalaman/shellcheck/releases/download/v$version/shellcheck-v$version.$os.$rust.tar.xz" ;;
  zizmor)      url="$base/zizmorcore/zizmor/releases/download/v$version/zizmor-$triple.tar.gz" ;;
  osv-scanner) url="$base/google/osv-scanner/releases/download/v$version/osv-scanner_${os}_$goarch" ;;
  oasdiff)     [ "$os" = linux ] || goarch=all
               url="$base/oasdiff/oasdiff/releases/download/v$version/oasdiff_${version}_${os}_$goarch.tar.gz" ;;
  buf)         [ "$os" = linux ] || rust="$(uname -m)"
               url="$base/bufbuild/buf/releases/download/v$version/buf-$(uname -s)-$rust" ;;
  gh)          if [ "$os" = linux ]; then url="$base/cli/cli/releases/download/v$version/gh_${version}_linux_$goarch.tar.gz"
               else url="$base/cli/cli/releases/download/v$version/gh_${version}_macOS_$goarch.zip"; fi ;;
  cosign)      url="$base/sigstore/cosign/releases/download/v$version/cosign-$os-$goarch" ;;
esac
if [ "$name" = zizmor ] && [ -e /etc/alpine-release ]; then   # the release's Linux build needs glibc
  url="https://files.pythonhosted.org/packages/py3/z/zizmor/zizmor-$version-py3-none-musllinux_1_2_$rust.whl" os=musl
fi
s="${key}_$(var "$os")_$(var "$arch")"; sha="${!s:-}"
[ -n "$sha" ] || { echo "get-tool: no pinned checksum for $name on $os $arch" >&2; exit 1; }

bin="$cache/$name-$version"
if ! good "$bin"; then
  mkdir -p "$cache"
  tmp="$(mktemp -d "$cache/.get.XXXXXX")"; trap 'rm -rf "$tmp"' EXIT
  "$(git -C "$HERE" rev-parse --show-toplevel)/.github/scripts/ghdl.sh" "$tmp/file" "$url" >&2 || { echo "get-tool: $name $version is not cached here and could not be downloaded" >&2; exit 1; }
  [ "$(sum "$tmp/file")" = "$sha" ] || { echo "get-tool: checksum mismatch for $url" >&2; exit 1; }
  case "$url" in
    *.tar.gz) tar -xzf "$tmp/file" -C "$tmp"; f="$(find "$tmp" -type f -name "$name" | head -1)" ;;
    *.tar.xz) tar -xJf "$tmp/file" -C "$tmp"; f="$(find "$tmp" -type f -name "$name" | head -1)" ;;
    *.zip|*.whl) unzip -q "$tmp/file" -d "$tmp"; f="$(find "$tmp" -type f -name "$name" | head -1)" ;;
    *) f="$tmp/file" ;;
  esac
  [ -n "$f" ] || { echo "get-tool: $url holds no $name" >&2; exit 1; }
  chmod 755 "$f"; sum "$f" > "$tmp/sum"; mv -f "$tmp/sum" "$bin.sha256"; mv -f "$f" "$bin"
fi
printf '%s\n' "$bin"
