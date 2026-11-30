# Architecture and production gates

Target: Go modular monolith, unprivileged Wails/React/TypeScript desktop with IBM Carbon, Cobra CLI, local daemon and restricted privileged helper. Linux, Windows, macOS. Local-first, no telemetry by default.

Storage: SQLCipher encrypted SQLite, native OS vault, separate keys for database, credentials and backup, Argon2id for portable backup passwords, AES-256-GCM records, OS-level full-disk encryption for official runner data.

Accounts: immutable multi-account profiles; GitHub Cloud/Enterprise, PAT, App, device flow where authorized. Automatic resource discovery, scope permissions, groups, selected repositories.

Native management: dedicated non-admin user by default; shared/existing/account/org alternatives. systemd, Windows SCM, launchd. Automatic mandatory dependencies and minimum permissions. ACL-first folder grants with preview, effective access, inheritance, rollback, symlink and reparse-point defenses. Never execute runner-writable scripts as administrator. Authenticated IPC with capability allowlists.

Lifecycle: verified downloads, registration, native service setup, online verification, labels, groups, updates, repair, import, force removal, operation journals and compensating rollback.

Dependencies: trusted package adapters, required auto-install, update policies, per-runner toolchains, pinning, dry run and approval for system-wide modifications. Protect active jobs and shared production resources.

## Production gates (not yet satisfied)

- Complete GUI and CLI parity, multi-account persistence, SQLCipher, key rotation and encrypted backup.
- Native privileged service and ACL tests on disposable Linux, Windows and macOS.
- Authorized live runner registration, online verification and removal tests.
- Failure injection, IPC fuzzing, privilege boundary review and independent security review.
- Secret scans, dependency scans, CodeQL, SBOM, provenance and signed native installers.
- Maintainer-only merge, protected release environment, semantic release automation.
- No unsigned production fallback or stable publication before all gates pass.

Current implementation: read-only GitHub Cloud discovery, environment-token CLI, OS/tool detection and authenticated encryption primitives. No persisted vault, runner mutation, desktop, privileged service or production CD.
