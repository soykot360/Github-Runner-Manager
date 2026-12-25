#!/usr/bin/env bash
# What the CI jobs run. Linux jobs go through Docker-in-Docker (scripts/ci-dind.sh): that sandbox is Alpine, so `box`
# starts the distribution the packages are for inside it. Windows and macOS can't run there and call the same steps on
# their own runners.
#
#   ci.sh box HOST STEP   in the sandbox: run STEP in the container of ubuntu-26.04[-arm], ubuntu-24.04[-arm], fedora or playwright
#   ci.sh STEP            run one step here
#   ci.sh summary COMMAND run COMMAND and add what it prints to the job's summary
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

UBUNTU_2604_IMAGE=ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd
UBUNTU_2404_IMAGE=ubuntu:24.04@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09
FEDORA_IMAGE=fedora:45@sha256:a7d72ba2745b100a3351087472e5ee7b2450af7cf331e7673007e3817612839c
# The same image as `npm run test:visual`, so pixel baselines render identically.
PLAYWRIGHT_IMAGE=mcr.microsoft.com/playwright@sha256:6e51ecafc37cbc4a35e851b5610767561f89e7f0de7d2e91032b74a24f854199

export CGO_ENABLED=1 GOTELEMETRY=off GOTOOLCHAIN=local
os=${RUNNER_OS:-Linux}
suffix=""
if [ "$os" = Windows ]; then suffix=".exe"; fi
version_flag="-X github.com/soykot360/Github-Runner-Manager/internal/buildinfo.Version=${APP_VERSION:-}"

box() {
    local image pass=() name
    case "$1" in
        ubuntu-26.04*) image=$UBUNTU_2604_IMAGE ;;
        ubuntu-24.04*) image=$UBUNTU_2404_IMAGE ;;
        fedora) image=$FEDORA_IMAGE ;;
        playwright) image=$PLAYWRIGHT_IMAGE ;;
        *) echo "Unknown host: $1" >&2; exit 2 ;;
    esac
    for name in APP_VERSION NODE_VERSION CI GH_TOKEN POLICY_SHA GITHUB_REPOSITORY GITHUB_REF GITHUB_SHA; do pass+=(-e "$name"); done
    # Privileged, with the kernel's security files: WebKit's sandbox needs user namespaces, and the package test loads
    # the shipped AppArmor profile, as on a real machine.
    docker run --rm --privileged --shm-size=2g -v "$PWD":/work -w /work -v /sys/kernel/security:/sys/kernel/security \
        "${pass[@]}" "$image" bash .github/scripts/ci.sh "$2"
}

apt_install() {
    export DEBIAN_FRONTEND=noninteractive
    # The image leaves out documentation, which the package tests look at.
    rm -f /etc/dpkg/dpkg.cfg.d/excludes
    apt-get -o Acquire::Retries=3 -qq update
    apt-get -o Acquire::Retries=3 -qq -y install "$@" > /dev/null
}

# Go in go.mod's version and Node.js in $NODE_VERSION, checked against their publishers' checksums.
toolchain() {
    local go node file folder
    case "$(uname -m)" in x86_64) go=amd64 node=x64 ;; aarch64) go=arm64 node=arm64 ;; *) exit 1 ;; esac
    folder=$(mktemp -d)
    file="go$(sed -n 's/^go //p' go.mod).linux-$go.tar.gz"
    curl -fsSL --retry 3 -o "$folder/$file" "https://dl.google.com/go/$file"
    printf '%s  %s\n' "$(curl -fsSL --retry 3 "https://dl.google.com/go/$file.sha256")" "$folder/$file" | sha256sum --check --strict
    tar -C /usr/local -xzf "$folder/$file"
    ln -s /usr/local/go/bin/* /usr/local/bin/
    file="node-v$NODE_VERSION-linux-$node.tar.gz"
    curl -fsSL --retry 3 -o "$folder/$file" "https://nodejs.org/dist/v$NODE_VERSION/$file"
    curl -fsSL --retry 3 "https://nodejs.org/dist/v$NODE_VERSION/SHASUMS256.txt" | grep "  $file\$" | (cd "$folder" && sha256sum --check --strict)
    tar -C /usr/local --strip-components=1 --no-same-owner -xzf "$folder/$file"
    rm -rf -- "$folder"
    test "$(go env GOHOSTARCH)" = "$go"
    test "$(node --version)" = "v$NODE_VERSION"
}

formatting() {
    local unformatted
    unformatted="$(gofmt -l cmd desktop internal)"
    if [ -n "$unformatted" ]; then echo "$unformatted"; exit 1; fi
}

frontend() {
    npm --prefix desktop/ui ci --ignore-scripts
    npm --prefix desktop/ui run typecheck
    npm --prefix desktop/ui run build
}

desktop() {
    local linker_flags="$version_flag" smoke_linker_flags=""
    mkdir -p dist
    if [ "$os" = macOS ]; then
        smoke_linker_flags="-extldflags=-mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET"
        linker_flags="$linker_flags $smoke_linker_flags"
    fi
    # A console program would open a console window beside the app, and closing that ends it.
    if [ "$os" = Windows ]; then linker_flags="$linker_flags -H=windowsgui"; fi
    go vet -tags desktop,production ./desktop
    go build -tags desktop,production -trimpath -ldflags "$linker_flags" -o "dist/ghrunner-desktop$suffix" ./desktop
    go build -tags desktop,production,desktopsmoke -trimpath -ldflags "$smoke_linker_flags" -o "$RUNNER_TEMP/ghrunner-desktop-smoke$suffix" ./desktop
    test "$(./dist/ghrunner-desktop"$suffix" --version)" = "$APP_VERSION"
}

cli() {
    local plan out
    mkdir -p dist
    go build -trimpath -ldflags "$version_flag" -o "dist/ghrunner$suffix" ./cmd/ghrunner
    test "$(./dist/ghrunner"$suffix" version)" = "$APP_VERSION"
    "./dist/ghrunner$suffix" doctor
    # Runner setup: a dry run plans without a token or changes. The privileged helper
    # refuses to run unelevated; Windows CI is already elevated, so there it refuses
    # anything but its own private pipe.
    plan="$("./dist/ghrunner$suffix" runner add --url https://github.com/octo/app --name ci-dry-run --dry-run </dev/null)"
    grep -q '"Operating-system user"' <<<"$plan"
    if out="$("./dist/ghrunner$suffix" helper --socket /nonexistent/s 2>&1)"; then exit 1; fi
    if [ "$os" = Windows ]; then
        grep -q 'invalid helper pipe name' <<<"$out"
    else
        grep -q 'administrator authorization' <<<"$out"
    fi
}

official_runner() {
    node --input-type=module <<'JS'
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
const suffix = process.platform === 'win32' ? '.exe' : '';
const parent = mkdtempSync(join(tmpdir(), 'official-runner-'));
try {
  const result = JSON.parse(execFileSync(resolve('dist', 'ghrunner' + suffix),
    ['runner', 'package', 'stage', parent], { encoding: 'utf8', timeout: 320_000 }));
  const listener = join(result.path, 'bin', 'Runner.Listener' + suffix);
  const version = execFileSync(listener, ['--version'],
    { cwd: result.path, encoding: 'utf8', timeout: 30_000 }).trim();
  assert.equal(version, result.runner_version);
  console.log('Staged official Runner.Listener ' + version);
} finally {
  rmSync(parent, { recursive: true, force: true });
}
JS
}

notices() (
    export GOFLAGS=-tags=desktop,production
    notices="$(mktemp -d)"
    trap 'rm -rf -- "$notices"' EXIT
    cp LICENSE THIRD_PARTY_NOTICES.md "$notices/"
    cp "$(go env GOROOT)/LICENSE" "$notices/Go-LICENSE"
    cp "$(go env GOROOT)/PATENTS" "$notices/Go-PATENTS"
    python3 -B .github/scripts/reviewed-go-licenses.py "$notices/reviewed" > "$notices/reviewed-go-inventory.csv"
    reviewed=$(cut -d, -f1 "$notices/reviewed-go-inventory.csv" | paste -sd, -)
    test -n "$reviewed"
    go run github.com/google/go-licenses/v2@v2.0.1 check --ignore "$reviewed" ./cmd/ghrunner ./desktop --allowed_licenses Apache-2.0,BSD-2-Clause,BSD-3-Clause,ISC,MIT
    go run github.com/google/go-licenses/v2@v2.0.1 report --ignore "$reviewed" ./cmd/ghrunner ./desktop > "$notices/go-inventory.csv"
    go run github.com/google/go-licenses/v2@v2.0.1 save --ignore "$reviewed" ./cmd/ghrunner ./desktop --save_path "$notices/go"
    wails_version="$(go list -m -f '{{.Version}}' github.com/wailsapp/wails/v3)"
    wails_dir="$(go list -m -f '{{.Dir}}' github.com/wailsapp/wails/v3)"
    node .github/scripts/collect-npm-licenses.mjs desktop/ui "$notices/npm" "$wails_version" "$wails_dir/LICENSE"
    tar -C "$notices" -czf dist/third-party-notices.tar.gz .
)

sbom() {
    go run github.com/CycloneDX/cyclonedx-gomod/cmd/cyclonedx-gomod@v1.12.0 bin -json -std -output dist/cli.cdx.json "dist/ghrunner$suffix"
    go run github.com/CycloneDX/cyclonedx-gomod/cmd/cyclonedx-gomod@v1.12.0 bin -json -std -output dist/desktop-go.cdx.json "dist/ghrunner-desktop$suffix"
    npm --prefix desktop/ui sbom --sbom-format cyclonedx --omit=dev --package-lock-only > dist/desktop-npm.cdx.json
    {
        printf 'Commit %s\nVersion %s\n' "$(git rev-parse HEAD)" "$APP_VERSION"
        go version
        sqlcipher :memory: 'PRAGMA cipher_version;'
        if [ "${1:-}" = fedora ]; then grep -E '^(NAME|VERSION_ID)=' /etc/os-release; fi
    } > dist/BUILDINFO.txt
    # The RPMs hold the programs; the release has no separate Fedora archives.
    if [ "${1:-}" = fedora ]; then rm dist/ghrunner dist/ghrunner-desktop; fi
    node --input-type=module <<'JS'
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
const hashes = readdirSync('dist').sort().map(name => {
  const hash = createHash('sha256').update(readFileSync('dist/' + name)).digest('hex');
  return hash + '  ' + name;
});
writeFileSync('dist/SHA256SUMS', hashes.join('\n') + '\n');
JS
}

ubuntu() {
    apt_install ca-certificates curl git sudo build-essential python3 procps apparmor \
        libsqlcipher-dev sqlcipher pkg-config sqlite3 gnome-keyring dbus libgtk-4-dev libwebkitgtk-6.0-dev xvfb xauth \
        dpkg-dev desktop-file-utils xdotool
    toolchain
    # An ordinary account with sudo, as on a computer: root would hide permission mistakes and get around the sandbox rules.
    useradd --create-home --groups adm,sudo ci
    echo 'ci ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/ci
    chown -R ci: /work
    setpriv --reuid ci --regid ci --init-groups env HOME=/home/ci USER=ci LOGNAME=ci bash .github/scripts/ci.sh ubuntu-tests
}

ubuntu_tests() {
    RUNNER_TEMP=$(mktemp -d)
    export RUNNER_TEMP
    formatting
    go vet ./...
    go test -count=1 -cover ./...
    frontend
    desktop
    if grep -qx 'VERSION_ID="24.04"' /etc/os-release; then
        # Ubuntu 24.04 blocks WebKit's sandbox without an AppArmor profile: give the smoke binary,
        # which lives outside /usr/bin, a copy of the profile the 24.04 DEB ships.
        local profile="$RUNNER_TEMP/ghrunner-desktop-smoke.apparmor"
        sed -e "s#^profile ghrunner-desktop /usr/bin/ghrunner-desktop #profile ghrunner-desktop-smoke $RUNNER_TEMP/ghrunner-desktop-smoke #" \
            -e 's#<local/ghrunner-desktop>#<local/ghrunner-desktop-smoke>#' packaging/ubuntu/ghrunner-desktop.apparmor > "$profile"
        grep -q '^profile ghrunner-desktop-smoke ' "$profile"
        sudo apparmor_parser -r "$profile"
    fi
    dbus-run-session -- bash -e -s <<'SCRIPT'
        export XDG_DATA_HOME="$RUNNER_TEMP/secret-service"
        mkdir -m 700 "$XDG_DATA_HOME"
        printf "%s" ci-test-password | gnome-keyring-daemon --unlock --components=secrets
        GHRUNNER_TEST_NATIVE_VAULT=1 go test -count=1 -run "^TestNativeVaultRoundTrip$" ./internal/accounts
        xvfb-run -a "$RUNNER_TEMP/ghrunner-desktop-smoke"
SCRIPT
    go test -race -count=1 ./...
    cli
    official_runner
    notices
    bash packaging/ubuntu/build.sh dist
    bash packaging/ubuntu/test-install.sh dist "$APP_VERSION"
    sbom
}

fedora() {
    dnf -y -q install git tar gcc pkgconf-pkg-config sqlcipher sqlcipher-devel gtk4-devel webkitgtk6.0-devel rpm-build desktop-file-utils gnome-keyring dbus-daemon xorg-x11-server-Xvfb xdotool util-linux
    toolchain
    frontend
    go build -trimpath -ldflags "$version_flag" -o dist/ghrunner ./cmd/ghrunner
    go build -tags desktop,production -trimpath -ldflags "$version_flag" -o dist/ghrunner-desktop ./desktop
    test "$(./dist/ghrunner version)" = "$APP_VERSION"
    go test -count=1 ./internal/state ./internal/accounts
    # The dependency notices the Ubuntu build of the same commit collected.
    mv dist/ubuntu/third-party-notices.tar.gz dist/
    rm -r dist/ubuntu
    bash packaging/fedora/build.sh dist
    bash packaging/fedora/test-install.sh dist "$APP_VERSION"
    sbom fedora
}

security() {
    apt_install --no-install-recommends ca-certificates curl git gcc libc6-dev python3 shellcheck \
        libsqlcipher-dev pkg-config libgtk-4-dev libwebkitgtk-6.0-dev
    toolchain
    go run github.com/rhysd/actionlint/cmd/actionlint@v1.7.12
    python3 -B -m unittest discover -s .github/scripts -p 'test_*.py'
    python3 .github/scripts/check-tracked-files.py
    # Committed history, for secrets
    go run github.com/zricethezav/gitleaks/v8@v8.30.1 git --redact --log-opts=--all .
    npm --prefix desktop/ui ci --ignore-scripts
    npm --prefix desktop/ui audit --audit-level=high
    npm --prefix desktop/ui run build
    go run golang.org/x/vuln/cmd/govulncheck@v1.11.0 -tags desktop,production ./...
}

# Screenshots and, after a failure, the report go to stdout as a tar archive: the sandbox hands files back only when all passed.
ui() {
    exec 3>&1 1>&2
    cd desktop/ui
    trap 'mkdir -p gallery playwright-report test-results && tar -cf - gallery playwright-report test-results >&3' EXIT
    npm ci --ignore-scripts --no-audit --no-fund
    npm run typecheck
    npm run build
    # Every screen and state, light and dark, for design review of this exact commit.
    CI=true PLAYWRIGHT_VISUAL=1 GALLERY_DIR=gallery npx playwright test
}

toolchain_update() {
    {
        apt_install --no-install-recommends ca-certificates curl git python3
        toolchain
        ln -s "$(scripts/get-tool.sh gh)" /usr/local/bin/gh
    } >&2
    python3 -B .github/scripts/toolchain_update.py --apply
}

case "${1:-}" in
    summary) shift; "$@" | tee -a "$GITHUB_STEP_SUMMARY" ;;
    box) [ $# = 3 ] || exit 2; box "$2" "$3" ;;
    formatting|frontend|desktop|cli|official-runner|notices|sbom|ubuntu|ubuntu-tests|fedora|security|ui|toolchain-update) "${1//-/_}" ;;
    *) echo "usage: ci.sh box HOST STEP | summary COMMAND | STEP" >&2; exit 2 ;;
esac
