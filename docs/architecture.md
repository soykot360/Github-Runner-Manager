# Architecture

The Cobra CLI and Wails desktop expose the same account, GitHub API, and
runner staging packages. Both run in the active user's desktop session or
terminal and use a process lock when opening profile state.

```mermaid
flowchart LR
    User --> CLI[Cobra CLI]
    User --> UI[Carbon desktop through Wails]
    CLI --> Profiles[Account service]
    UI --> Profiles
    Profiles --> SQLCipher[(Encrypted profiles)]
    Profiles --> Vault[OS credential vault]
    CLI --> GitHub[GitHub REST API and release hosts]
    UI --> GitHub
    Profiles --> GitHub
```

SQLCipher holds account UUIDs, GitHub logins, and GitHub user IDs. The
operating-system vault stores the database key and per-profile credentials.
Portable profile backups derive a separate key with Argon2id and authenticate
their version, salt, and ciphertext with AES-256-GCM.

The download package selects an official runner asset for the requested OS
and architecture, verifies its pinned SHA-256 and byte length, and stages
regular files inside a private directory. The selected version is independent
of the application version.

## Platform evidence

| Host | Verified preview paths |
| --- | --- |
| Ubuntu 26.04 x64 | CLI, desktop WebView, Secret Service, SQLCipher, staging |
| Windows Server 2025 x64 | CLI, desktop WebView, Credential Manager, SQLCipher, staging |
| macOS 26 Apple Silicon | CLI, desktop WebView, Keychain, SQLCipher, staging |

[GitHub Actions](https://github.com/soykot360/Github-Runner-Manager/actions)
contains the native and security test results. Service-based lifecycle
management and additional architectures require separate validation before
a production release. See the [roadmap](../ROADMAP.md).
