# Implementation status

The integration branch contains a development preview. The production
acceptance gates in [the implementation plan](IMPLEMENTATION_PLAN.md) remain open.

| Area | Implementation and evidence | Remaining work |
| --- | --- | --- |
| Encrypted state | `internal/state` uses the native SQLCipher 4 library, applies the schema migration in a transaction, and holds temporary tables in memory. The integration test checks reopen, wrong-key rejection, plaintext SQLite rejection when available, absence of account metadata in the file, and a damaged encrypted page. The CLI and desktop expose the SQLCipher page and SQLite structure checks. Verified locally on macOS ARM64 with SQLCipher 4.20.0 and Go 1.27.4. | Crash recovery tests, backup, restore, database-key rotation, and native release dependency pins |
| GitHub access | GitHub Cloud PAT profiles with immutable IDs, explicit per-query selection, local credential rotation and removal. Private SQLCipher metadata, native vault references, and cross-process state locking. Local tests cover restart, account isolation, cross-identity rotation rejection and a missing database key. CLI and desktop list runner groups and enterprise runner inventory. The API adapter requests short-lived GitHub registration and removal tokens through redacted types, tested against HTTP fixtures. | GHES, GitHub App, OAuth, permission negotiation, group access changes, native registration and authorized live tests |
| Runner downloads | `runner package download DIRECTORY` verifies the pinned size and SHA-256 for six official GitHub Actions runner packages. Unit tests reject corruption, truncation, oversize transfers and disallowed redirects. Staging also rejects traversal and links and skips the known optional Node tool aliases. A macOS ARM64 download matched the published digest and ran the extracted official `Runner.Listener --version` (2.338.2). | Host preflight, provisioning and updates |
| Privilege boundary and OS adapters | Development CLI can report the host and locate relevant tools | Management daemon, IPC authorization, privileged helper, restricted users, ACLs, dependencies and native runner services on all platforms |
| Desktop and packaging | Wails 3.1, React 19.3, TypeScript 7 and Carbon supply native account, inventory and package views. Local macOS ARM64 desktop build and frontend typecheck, build and npm audit passed. GitHub native WebView smoke validated account loading from the real encrypted state and vault on Windows 2025, macOS 26 and Ubuntu 26.04 across the first desktop and staging runs. | Full feature parity, accessibility validation, native installer and upgrade/uninstall tests, and signed releases. CI produces preview checksums, Go and npm SBOMs, and build provenance after native and security gates. |
| Governance | Active branch and tag rulesets, Dependabot vulnerability alerts and security updates, private vulnerability reporting, secret scanning and push protection. Actions require full SHA pins and read-only default tokens. The protected release environment requires maintainer approval. | Release automation, authorized live test fixtures, native signing credentials and independent security review |

SQLCipher increment [4c9de00](https://github.com/soykot360/Github-Runner-Manager/commit/4c9de00edbc337caec4adb28551f3059452f4199) passed [CI on Ubuntu 24.04, Windows 2025 and macOS 26](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46453944203) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46453944037). No supported production OS or architecture has passed the complete
installation and runner lifecycle acceptance tests.

The account increment [31ade40](https://github.com/soykot360/Github-Runner-Manager/commit/31ade407445c5b6762aeb02630c0c2ea1eb79bdb) passed [CI with native Secret Service, Credential Manager and Keychain tests](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46454618710) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46454618812).

The runner-download increment [f0504ec](https://github.com/soykot360/Github-Runner-Manager/commit/f0504ecf5e6e55ed769a6a9246d9b6b795fa91e6) passed [CI](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46455146774) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46455146659).

The first desktop PR run passed the vulnerability checks and Windows integration. Ubuntu 24.04 WebKit exited when its Bubblewrap subprocess could not create a UID map. The native desktop CI matrix now uses Ubuntu 26.04 with its packaged Bubblewrap profile. Ubuntu 24.04 remains in the vulnerability and CodeQL jobs.

The [staging PR run](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46457589567) passed the Ubuntu 26.04 and macOS 26 desktop and staged-runner checks. Windows failed a POSIX mode assertion in the tar fixture. The fix limits the assertion to filesystems that report a POSIX execute bit. [CodeQL for Go and JavaScript/TypeScript](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46457589317) passed on that commit.

## Preview platform evidence

| Host | Evidence | Remaining validation |
| --- | --- | --- |
| Ubuntu 26.04 x64 | Native desktop WebView, Secret Service, SQLCipher, official runner staging and version check | Restricted user, systemd, ACLs, real job execution and installer lifecycle |
| Ubuntu 24.04 x64 | Earlier preview CLI, SQLCipher and Secret Service. Current Go security and CodeQL build. | Hosted WebKit 6.0 sandbox startup failed for the desktop smoke. |
| Windows 2025 x64 | Native desktop WebView, Credential Manager and SQLCipher across the desktop and account increments | SCM, NTFS ACLs, real job execution and installer lifecycle |
| macOS 26 Apple Silicon | Native desktop WebView, Keychain, SQLCipher, official runner staging and version check | launchd, macOS ACLs, real job execution and installer lifecycle |
| Linux ARM64, Windows ARM64, macOS Intel | Pinned upstream runner archives are available for selection. | Native build, runtime, lifecycle and installer evidence |

Track exact branch and pull request results in [PR #3](https://github.com/soykot360/Github-Runner-Manager/pull/3/checks).

## Release prerequisites

- Verify the native privilege boundary and a complete registration, online job,
  and removal cycle with an authorized disposable GitHub target.
- Verify signed native installers, upgrade and removal. The protected release
  environment currently has no signing secrets. It needs the approved Apple
  signing and notarization configuration, Windows code signing, and Linux package
  signing before stable promotion.
- Complete security review, release versioning and changelog automation, and
  verify the exact production commit and published artifacts.
