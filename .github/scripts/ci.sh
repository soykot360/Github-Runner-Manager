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

export CARGO_TERM_COLOR=never AWS_LC_SYS_PREBUILT_NASM=1
os=${RUNNER_OS:-Linux}
suffix=""
if [ "$os" = Windows ]; then suffix=".exe"; fi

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
    if [ "$2" = security ]; then semgrep_scan; fi
    # Privileged, with the kernel's security files: WebKit's sandbox needs user namespaces, and the package test loads
    # the shipped AppArmor profile, as on a real machine.
    docker run --rm --privileged --shm-size=2g -v "$PWD":/work -w /work -v /sys/kernel/security:/sys/kernel/security \
        "${pass[@]}" "$image" bash .github/scripts/ci.sh "$2"
}

# Rules, limits and image: scripts/tool-versions.env. Any finding fails; a false alarm gets "nosemgrep: rule -- why".
semgrep_scan() (
    # shellcheck source=/dev/null
    . scripts/tool-versions.env
    # shellcheck disable=SC2086 # a list of options
    docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e SEMGREP_RULES="$SEMGREP_RULES" -v "$PWD":/src:ro -w /src "$SEMGREP_IMAGE" \
        semgrep scan $SEMGREP_FLAGS --error --quiet --text
)

apt_install() {
    export DEBIAN_FRONTEND=noninteractive
    # The image leaves out documentation, which the package tests look at.
    rm -f /etc/dpkg/dpkg.cfg.d/excludes
    apt-get -o Acquire::Retries=3 -qq update
    apt-get -o Acquire::Retries=3 -qq -y install "$@" > /dev/null
}

rust_version() { sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml; }

# Rust in Cargo.toml's version, for this machine, the interface and the targets given, and Node.js in $NODE_VERSION, checked against
# their publishers' checksums.
toolchain() {
    local arch node file folder version part
    arch=$(uname -m)
    case "$arch" in x86_64) node=x64 ;; aarch64) node=arm64 ;; *) exit 1 ;; esac
    folder=$(mktemp -d)
    version=$(rust_version)
    for part in "rust-$version-$arch-unknown-linux-gnu" "${@/#/rust-std-$version-}" "rust-std-$version-wasm32-unknown-unknown"; do
        curl -fsSL --retry 3 -o "$folder/$part.tar.xz" "https://static.rust-lang.org/dist/$part.tar.xz"
        curl -fsSL --retry 3 "https://static.rust-lang.org/dist/$part.tar.xz.sha256" | (cd "$folder" && sha256sum --check --strict)
        tar -C "$folder" --no-same-owner -xJf "$folder/$part.tar.xz"
        "$folder/$part/install.sh" --prefix=/usr/local --disable-ldconfig --without=rust-docs > /dev/null
    done
    file="node-v$NODE_VERSION-linux-$node.tar.gz"
    curl -fsSL --retry 3 -o "$folder/$file" "https://nodejs.org/dist/v$NODE_VERSION/$file"
    curl -fsSL --retry 3 "https://nodejs.org/dist/v$NODE_VERSION/SHASUMS256.txt" | grep "  $file\$" | (cd "$folder" && sha256sum --check --strict)
    tar -C /usr/local --strip-components=1 --no-same-owner -xzf "$folder/$file"
    rm -rf -- "$folder"
    test "$(rustc --version | cut -d" " -f2)" = "$version"
    test "$(node --version)" = "v$NODE_VERSION"
}

lints() { cargo clippy --workspace --all-targets --locked -- -D warnings; }

tests() { cargo test --workspace --locked; }

frontend() {
    npm --prefix desktop/ui ci --ignore-scripts
    npm --prefix desktop/ui run wasm
    npm --prefix desktop/ui run build
}

desktop() {
    mkdir -p dist
    cargo build --release --locked --package ghrunner-desktop --features smoke
    cp "target/release/ghrunner-desktop$suffix" "$RUNNER_TEMP/ghrunner-desktop-smoke$suffix"
    GHRUNNER_VERSION=$APP_VERSION cargo build --release --locked --package ghrunner-desktop
    cp "target/release/ghrunner-desktop$suffix" dist/
    test "$("./dist/ghrunner-desktop$suffix" --version)" = "$APP_VERSION"
}

cli() {
    local plan out
    mkdir -p dist
    GHRUNNER_VERSION=$APP_VERSION cargo build --release --locked --package ghrunner
    cp "target/release/ghrunner$suffix" dist/
    test "$("./dist/ghrunner$suffix" version)" = "$APP_VERSION"
    "./dist/ghrunner$suffix" doctor
    # Runner setup: a dry run plans without a token or changes. The privileged helper
    # refuses to run unelevated; Windows CI is already elevated, so there it refuses
    # anything but its own private pipe.
    plan="$("./dist/ghrunner$suffix" runner add --url https://github.com/octo/app --name ci-dry-run --dry-run </dev/null)"
    echo "$plan"
    grep -q '"Operating-system user"' <<<"$plan"
    if out="$("./dist/ghrunner$suffix" helper --socket /nonexistent/s 2>&1)"; then exit 1; fi
    echo "$out"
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
    notices="$(mktemp -d)"
    trap 'rm -rf -- "$notices"' EXIT
    cp LICENSE THIRD_PARTY_NOTICES.md "$notices/"
    python3 -B .github/scripts/rust_inventory.py notices "$notices/rust"
    node .github/scripts/collect-npm-licenses.mjs desktop/ui "$notices/npm"
    tar -C "$notices" -czf dist/third-party-notices.tar.gz .
)

sbom() {
    python3 -B .github/scripts/rust_inventory.py sbom ghrunner dist/cli.cdx.json "$APP_VERSION"
    python3 -B .github/scripts/rust_inventory.py sbom ghrunner-desktop dist/desktop.cdx.json "$APP_VERSION"
    npm --prefix desktop/ui sbom --sbom-format cyclonedx --omit=dev --package-lock-only > dist/desktop-npm.cdx.json
    {
        printf 'Commit %s\nVersion %s\n' "$(git rev-parse HEAD)" "$APP_VERSION"
        rustc --version
        grep -o -m 1 'sqlcipher-src@[^"]*' dist/cli.cdx.json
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

# An ordinary account, as on a computer: root would hide permission mistakes and get around the sandbox rules.
as_ci() {
    setpriv --reuid ci --regid ci --init-groups env HOME=/home/ci USER=ci LOGNAME=ci "$@"
}

ubuntu() {
    apt_install ca-certificates curl git sudo build-essential perl xz-utils python3 procps apparmor \
        pkg-config gnome-keyring dbus libgtk-3-dev libwebkit2gtk-4.1-dev xvfb xauth \
        dpkg-dev desktop-file-utils xdotool
    toolchain
    useradd --create-home --groups adm,sudo ci
    echo 'ci ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/ci
    chown -R ci: /work
    as_ci bash .github/scripts/ci.sh ubuntu-tests
}

ubuntu_tests() {
    RUNNER_TEMP=$(mktemp -d)
    export RUNNER_TEMP
    frontend
    tests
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
        gdbus wait --session --timeout 20 org.freedesktop.secrets # else the first question starts a second one
        GHRUNNER_TEST_NATIVE_VAULT=1 cargo test --locked --package ghrunner-core native_vault
        xvfb-run -a "$RUNNER_TEMP/ghrunner-desktop-smoke"
SCRIPT
    cli
    official_runner
    notices
    bash packaging/ubuntu/build.sh dist
    bash packaging/ubuntu/test-install.sh dist "$APP_VERSION"
    sbom
}

fedora() {
    dnf -y -q install git tar gcc gcc-c++ make perl xz pkgconf-pkg-config gtk3-devel webkit2gtk4.1-devel rpm-build desktop-file-utils gnome-keyring dbus-daemon xorg-x11-server-Xvfb xdotool util-linux
    toolchain
    frontend
    export GHRUNNER_VERSION=$APP_VERSION
    cargo build --release --locked --package ghrunner --package ghrunner-desktop
    mkdir -p dist
    cp target/release/ghrunner target/release/ghrunner-desktop dist/
    test "$(./dist/ghrunner version)" = "$APP_VERSION"
    useradd --create-home ci
    as_ci CARGO_TARGET_DIR=/home/ci/target cargo test --locked --package ghrunner-core -- state:: accounts::
    # The dependency notices the Ubuntu build of the same commit collected.
    mv ubuntu/third-party-notices.tar.gz dist/
    bash packaging/fedora/build.sh dist
    bash packaging/fedora/test-install.sh dist "$APP_VERSION"
    sbom fedora
}

security() {
    local tool
    apt_install --no-install-recommends ca-certificates curl git gcc libc6-dev python3 xz-utils perl make \
        pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev
    toolchain
    PATH="$(mktemp -d):$PATH"
    for tool in shellcheck actionlint gitleaks osv-scanner; do ln -s "$(scripts/get-tool.sh "$tool")" "${PATH%%:*}/$tool"; done
    actionlint
    python3 -B -m unittest discover -s .github/scripts -p 'test_*.py'
    python3 .github/scripts/check-tracked-files.py
    # Committed history, for secrets
    gitleaks git --redact --log-opts=--all .
    npm --prefix desktop/ui audit --package-lock-only --audit-level=high
    osv-scanner scan source --lockfile Cargo.lock
    lints
}

# Lints the Windows and macOS code on Linux: mistakes show long before the jobs on those systems end. Lints need no
# machine code, so the C libraries are "compiled" to empty files. Building, testing and signing need the real systems.
cross() {
    local tools target name failed=0
    apt_install --no-install-recommends ca-certificates curl gcc libc6-dev clang perl make xz-utils
    toolchain x86_64-pc-windows-gnu aarch64-apple-darwin
    tools=$(mktemp -d)
    cat > "$tools/cc" <<'EOF'
#!/usr/bin/env bash
out="" previous="" compile=""
for argument in "$@"; do
    if [ "$previous" = -o ]; then out=$argument; fi
    if [ "$argument" = -c ]; then compile=1; fi
    previous=$argument
done
if [ -n "$compile" ] && [ -n "$out" ]; then : > "$out"; else exec clang "$@"; fi
EOF
    chmod +x "$tools/cc"
    for target in x86_64-pc-windows-gnu aarch64-apple-darwin; do
        name=${target//-/_}
        export "CC_$name=$tools/cc" "CXX_$name=$tools/cc" "AR_$name=ar" "RANLIB_$name=true"
        cargo clippy --workspace --exclude ghrunner-ui --all-targets --locked --target "$target" -- -D warnings || failed=1
    done
    return "$failed" # after both, to show the mistakes of both
}

# Screenshots and, after a failure, the report go to stdout as a tar archive: the sandbox hands files back only when all passed.
ui() {
    exec 3>&1 1>&2
    apt_install --no-install-recommends ca-certificates curl xz-utils gcc libc6-dev
    toolchain
    cargo run --locked --package ghrunner-ui-build
    cargo test --locked --package ghrunner-ui
    cd desktop/ui
    trap 'mkdir -p gallery playwright-report test-results && tar -cf - gallery playwright-report test-results >&3' EXIT
    npm ci --ignore-scripts --no-audit --no-fund
    npm run build
    # Every screen and state, light and dark, for design review of this exact commit.
    CI=true PLAYWRIGHT_VISUAL=1 GALLERY_DIR=gallery npx playwright test
}

toolchain_update() {
    {
        apt_install --no-install-recommends ca-certificates curl git python3 xz-utils libatomic1
        toolchain
        ln -s "$(scripts/get-tool.sh gh)" /usr/local/bin/gh
    } >&2
    python3 -B .github/scripts/toolchain_update.py --apply
}

case "${1:-}" in
    summary) shift; "$@" | tee -a "$GITHUB_STEP_SUMMARY" ;;
    box) [ $# = 3 ] || exit 2; box "$2" "$3" ;;
    lints|tests|frontend|desktop|cli|official-runner|notices|sbom|ubuntu|ubuntu-tests|fedora|security|cross|ui|toolchain-update) "${1//-/_}" ;;
    *) echo "usage: ci.sh box HOST STEP | summary COMMAND | STEP" >&2; exit 2 ;;
esac
