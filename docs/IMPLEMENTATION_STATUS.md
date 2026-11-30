# Implementation status

The integration branch contains a development preview. The production
acceptance gates in [the implementation plan](IMPLEMENTATION_PLAN.md) remain open.

| Area | Implementation and evidence | Remaining work |
| --- | --- | --- |
| Encrypted state | `internal/state` uses the native SQLCipher 4 library, applies the schema migration in a transaction, and holds temporary tables in memory. The integration test checks reopen, wrong-key rejection, plaintext SQLite rejection when available, and absence of account metadata in the file. Verified locally on macOS ARM64 with SQLCipher 4.20.0 and Go 1.27.4. | CI evidence, on-disk tamper and recovery tests, backup, restore, key rotation, release dependency pins |
| GitHub access | Existing read-only GitHub Cloud discovery for repositories, organizations and runners | Persistent account profiles, GHES, authentication methods, groups, lifecycle and authorized live tests |
| Privilege boundary and OS adapters | Development CLI can report the host and locate relevant tools | Management daemon, IPC authorization, privileged helper, restricted users, ACLs, dependencies and native runner services on all platforms |
| Desktop and packaging | Preview CLI builds in the existing CI | Wails and Carbon Desktop, parity, native packages and upgrade/uninstall tests, signed releases, checksums, SBOM and provenance |
| Governance | Active branch and tag rulesets, Dependabot vulnerability alerts and security updates, private vulnerability reporting, secret scanning and push protection. Actions require full SHA pins and read-only default tokens. The protected release environment requires maintainer approval. | Release automation, authorized live test fixtures, native signing credentials and independent security review |

CI platform coverage and exact commit links will be recorded here after runs
finish. No supported production OS or architecture has passed the complete
installation and runner lifecycle acceptance tests.
