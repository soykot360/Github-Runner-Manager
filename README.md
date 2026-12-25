# GitHub Runner Manager

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/branding/wordmark-dark.svg">
  <img src="assets/branding/wordmark-light.svg" alt="GitHub Runner Manager" width="440">
</picture>

[**User guide**](docs/guide/README.md) · [Download the preview](https://github.com/soykot360/Github-Runner-Manager/releases) · [Installation and verification](docs/installation.md) · [CLI reference](docs/guide/cli-reference.md) · [Brand assets](assets/branding/README.md)

[![Production branch CI](https://github.com/soykot360/Github-Runner-Manager/actions/workflows/ci.yml/badge.svg?branch=production)](https://github.com/soykot360/Github-Runner-Manager/actions/workflows/ci.yml?query=branch%3Aproduction)

Development preview of a cross-platform, local-first GitHub Actions runner administration platform. It manages repository and organization runners on github.com: GitHub account profiles and discovery, and setting up and operating self-hosted runners on Linux, macOS and Windows from the Desktop app or CLI ([capabilities](docs/runner-capabilities.md)). The Desktop also manages the runners of your other Linux and macOS computers [over SSH](docs/guide/4-operate.md#other-computers).

![The Desktop app: runners on this computer with their service and GitHub state](docs/guide/images/runners.png)

## Get started

The [user guide](docs/guide/README.md) walks through every task with the Desktop app and the CLI:

1. [Install](docs/guide/1-install.md) the Desktop app or the `ghrunner` CLI from [Releases](https://github.com/soykot360/Github-Runner-Manager/releases).
2. [Connect GitHub](docs/guide/2-connect-github.md), or use a one-hour registration token instead.
3. [Add a runner](docs/guide/3-add-runner.md) and send it jobs with `runs-on: [self-hosted, LABEL]`.
4. [Operate](docs/guide/4-operate.md), [check health and diagnose](docs/guide/5-diagnostics.md), [maintain](docs/guide/6-maintain.md) and [remove](docs/guide/7-remove.md) runners.

```sh
ghrunner preflight --url https://github.com/OWNER/REPO   # disk, network, libraries
ghrunner runner add --url https://github.com/OWNER/REPO  # asks for the registration token and settings
ghrunner monitor --format csv                            # one health line per runner
```

## Build and test

The CLI requires [Rust](https://rustup.rs) 1.100.1, a C compiler, `make` and Perl. SQLCipher and OpenSSL are built from source with it, so no other library is needed. On Windows use the Microsoft C++ build tools and [Strawberry Perl](https://strawberryperl.com).

```sh
cargo build --release --package ghrunner   # target/release/ghrunner
cargo test --workspace
```

## Use the CLI with an account

See [GitHub CLI and PAT setup, permissions and troubleshooting](docs/authentication.md), [connect GitHub](docs/guide/2-connect-github.md), and [application updates](docs/updates.md).

```sh
./ghrunner account gh-sessions
./ghrunner account connect-gh LOGIN
./ghrunner account list
./ghrunner --account ID repos
./ghrunner --account ID orgs
./ghrunner --account ID runners repo OWNER/REPO
```

Use the profile ID from `account connect-gh` or `account list`. For a personal access token, use `account add`. `account add` and `account rotate ID` accept a masked token prompt, or a single line through redirected standard input with `--token-stdin`. `account remove ID` removes the local profile and stored token. Revoke tokens in GitHub when they should cease to work there.

Profiles live in a SQLCipher database. Its key and per-account tokens live in the active user's Keychain, Credential Manager, or Secret Service. On Linux, profile commands require an unlocked Secret Service collection in the user's session. A server without a desktop has none: add runners with registration tokens, or [run a keyring](docs/guide/1-install.md#linux-the-account-vault). If the database key is lost, restore a [profile backup](docs/guide/6-maintain.md#backups) and reconnect the accounts.

The earlier discovery commands still accept `GHRUNNER_TOKEN` when a profile is omitted. See `ghrunner --help`, `ghrunner doctor`, [architecture and platform evidence](docs/architecture.md), and the [security policy](SECURITY.md).

Use `ghrunner runner package download DIRECTORY` to download the pinned upstream
runner archive for the current OS and architecture. The command verifies SHA-256
and size before returning the path. Run it with an existing directory.

## Build the desktop preview

Use Node.js 26.15.1 and the CLI build prerequisites above. On Linux also install
`libgtk-3-dev` and `libwebkit2gtk-4.1-dev` (Fedora: `gtk3-devel` and
`webkit2gtk4.1-devel`). On Windows the desktop preview uses
the Microsoft Edge WebView2 runtime.

```sh
rustup target add wasm32-unknown-unknown
npm --prefix desktop/ui ci --ignore-scripts
npm --prefix desktop/ui run wasm    # the interface, compiled to WebAssembly
npm --prefix desktop/ui run build
cargo build --release --package ghrunner-desktop   # target/release/ghrunner-desktop
```

Open the desktop program as your normal
user. It shares account profiles with the CLI and uses embedded assets.

`ghrunner runner package stage DIRECTORY` prepares the verified runner files in a
separate subdirectory. Staging keeps the official runner executables and skips
the bundled Node command symlinks.

List runner groups with `ghrunner --account ID groups list org ORGANIZATION`.
GitHub makes them available according to the
selected token's permissions and the target's plan.

## Preview build evidence

See [installation and verification](docs/installation.md) for the native packages
and how to verify their publisher. [Third-party notices](THIRD_PARTY_NOTICES.md) describe
the dependency license inventory included with the builds.

The [CI workflow](https://github.com/soykot360/Github-Runner-Manager/actions/workflows/ci.yml)
uploads the development CLI and desktop binaries with SHA-256 checksums, build
information and CycloneDX SBOMs. Repository push runs attest the files after CI
passes. The Linux desktop needs GTK 3 and WebKitGTK 4.1, the Windows one the
WebView2 runtime; the CLI needs neither.

Run `ghrunner database check` to verify SQLCipher page authentication and the SQLite structure.

See the [user guide](docs/guide/README.md), [administrator guide](docs/administration.md),
[developer guide](docs/development.md), [dependency maintenance](docs/dependency-maintenance.md),
[threat model](docs/threat-model.md), [troubleshooting](docs/troubleshooting.md),
[migration](docs/migration.md) (including from versions that managed GitHub Enterprise),
[Desktop design review](docs/desktop-review.md),
[privacy policy](PRIVACY.md), and [roadmap](ROADMAP.md). The project is maintained
by [@soykot360](https://github.com/soykot360) under the [Apache 2.0 license](LICENSE).
