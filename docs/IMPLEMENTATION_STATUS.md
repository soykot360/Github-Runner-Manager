# Implementation status

The integration branch contains a development preview. The production
acceptance gates in [the implementation plan](IMPLEMENTATION_PLAN.md) remain open.

| Area | Implementation and evidence | Remaining work |
| --- | --- | --- |
| Encrypted state | `internal/state` uses the native SQLCipher 4 library, applies the schema migration in a transaction, and holds temporary tables in memory. The integration test checks reopen, wrong-key rejection, plaintext SQLite rejection when available, and absence of account metadata in the file. Verified locally on macOS ARM64 with SQLCipher 4.20.0 and Go 1.27.4. | On-disk tamper and recovery tests, backup, restore, key rotation, release dependency pins |
| GitHub access | GitHub Cloud PAT profiles with immutable IDs, explicit per-query selection, local credential rotation and removal. Private SQLCipher metadata, native vault references, and cross-process state locking. Local tests cover restart, account isolation, cross-identity rotation rejection and a missing database key. | GHES, GitHub App, OAuth, permission negotiation, groups, lifecycle and authorized live tests |
| Runner downloads | `runner package download DIRECTORY` verifies the pinned size and SHA-256 for six official GitHub Actions runner packages. Unit tests reject corruption, truncation, oversize transfers and disallowed redirects. Staging also rejects traversal and links and skips the known optional Node tool aliases. A macOS ARM64 download matched the published digest and ran the extracted official `Runner.Listener --version` (2.338.2). | Host preflight, provisioning and updates |
| Privilege boundary and OS adapters | Development CLI can report the host and locate relevant tools | Management daemon, IPC authorization, privileged helper, restricted users, ACLs, dependencies and native runner services on all platforms |
| Desktop and packaging | Wails 3.1, React 19.3, TypeScript 7 and Carbon supply native account, inventory and package views. Local macOS ARM64 desktop build and frontend typecheck, build and npm audit passed. | Native desktop CI evidence, full feature parity, accessibility validation, native installer and upgrade/uninstall tests, signed releases, checksums, SBOM and provenance |
| Governance | Active branch and tag rulesets, Dependabot vulnerability alerts and security updates, private vulnerability reporting, secret scanning and push protection. Actions require full SHA pins and read-only default tokens. The protected release environment requires maintainer approval. | Release automation, authorized live test fixtures, native signing credentials and independent security review |

SQLCipher increment [4c9de00](https://github.com/soykot360/Github-Runner-Manager/commit/4c9de00edbc337caec4adb28551f3059452f4199) passed [CI on Ubuntu 24.04, Windows 2025 and macOS 26](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46453944203) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46453944037). No supported production OS or architecture has passed the complete
installation and runner lifecycle acceptance tests.

The account increment [31ade40](https://github.com/soykot360/Github-Runner-Manager/commit/31ade407445c5b6762aeb02630c0c2ea1eb79bdb) passed [CI with native Secret Service, Credential Manager and Keychain tests](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46454618710) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46454618812).

The runner-download increment [f0504ec](https://github.com/soykot360/Github-Runner-Manager/commit/f0504ecf5e6e55ed769a6a9246d9b6b795fa91e6) passed [CI](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46455146774) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46455146659).

The first desktop PR run passed the vulnerability checks and Windows integration. Ubuntu 24.04 WebKit exited when its Bubblewrap subprocess could not create a UID map. The native desktop CI matrix now uses Ubuntu 26.04 with its packaged Bubblewrap profile. Ubuntu 24.04 remains in the vulnerability and CodeQL jobs.
