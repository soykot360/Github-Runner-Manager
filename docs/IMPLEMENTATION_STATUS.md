# Implementation status

The integration branch contains a development preview. The production
acceptance gates in [the implementation plan](IMPLEMENTATION_PLAN.md) remain open.

| Area | Implementation and evidence | Remaining work |
| --- | --- | --- |
| Encrypted state | `internal/state` uses the native SQLCipher 4 library, applies the schema migration in a transaction, and holds temporary tables in memory. The integration test checks reopen, wrong-key rejection, plaintext SQLite rejection when available, and absence of account metadata in the file. Verified locally on macOS ARM64 with SQLCipher 4.20.0 and Go 1.27.4. | On-disk tamper and recovery tests, backup, restore, key rotation, release dependency pins |
| GitHub access | GitHub Cloud PAT profiles with immutable IDs, explicit per-query selection, local credential rotation and removal. Private SQLCipher metadata, native vault references, and cross-process state locking. Local tests cover restart, account isolation, cross-identity rotation rejection and a missing database key. | GHES, GitHub App, OAuth, permission negotiation, groups, lifecycle and authorized live tests |
| Runner downloads | `runner package download DIRECTORY` verifies the pinned size and SHA-256 for six official GitHub Actions runner packages. Unit tests reject corruption, truncation, oversize transfers and disallowed redirects. A live macOS ARM64 download matched the official SHA-256 for v2.338.2. | Extraction policy for upstream Node symlinks, host preflight, provisioning and updates |
| Privilege boundary and OS adapters | Development CLI can report the host and locate relevant tools | Management daemon, IPC authorization, privileged helper, restricted users, ACLs, dependencies and native runner services on all platforms |
| Desktop and packaging | Preview CLI builds in the existing CI | Wails and Carbon Desktop, parity, native packages and upgrade/uninstall tests, signed releases, checksums, SBOM and provenance |
| Governance | Active branch and tag rulesets, Dependabot vulnerability alerts and security updates, private vulnerability reporting, secret scanning and push protection. Actions require full SHA pins and read-only default tokens. The protected release environment requires maintainer approval. | Release automation, authorized live test fixtures, native signing credentials and independent security review |

SQLCipher increment [4c9de00](https://github.com/soykot360/Github-Runner-Manager/commit/4c9de00edbc337caec4adb28551f3059452f4199) passed [CI on Ubuntu 24.04, Windows 2025 and macOS 26](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46453944203) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46453944037). No supported production OS or architecture has passed the complete
installation and runner lifecycle acceptance tests.

The account increment [31ade40](https://github.com/soykot360/Github-Runner-Manager/commit/31ade407445c5b6762aeb02630c0c2ea1eb79bdb) passed [CI with native Secret Service, Credential Manager and Keychain tests](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46454618710) and [CodeQL](https://github.com/soykot360/Github-Runner-Manager/actions/runs/46454618812).
