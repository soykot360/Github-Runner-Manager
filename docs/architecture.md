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

## Privileged runner helper

Setting up and operating runners changes the host, so those steps run in a
short-lived helper with administrator rights. The Desktop and CLI themselves
always run as the regular user.

```mermaid
flowchart LR
    UI[Desktop or CLI, regular user] -->|creates private socket| Sock[(0700 temp folder)]
    UI -->|pkexec, sudo, or macOS admin prompt| Helper[Same binary, helper mode, root]
    Helper -->|connects back| Sock
    Helper --> Host[useradd or dscl, ACLs, docker group, apt, systemd or launchd]
    Helper -->|as runner user| Config[upstream config.sh]
    Helper --> Journal[(state/UID/NAME.json)]
```

1. The caller creates a Unix socket inside a new private folder and starts its
   own executable in helper mode (`ghrunner helper --socket PATH`, or
   `ghrunner-desktop --runner-helper --socket PATH`) through polkit's `pkexec`,
   `sudo` in a terminal, or the macOS administrator prompt.
2. Before asking, and again in the helper, the executable and every folder
   above it must belong to root (on macOS, also to the person asking) and not
   be writable by other accounts. The helper refuses to start unless it runs
   as root, reads the socket owner, requires the folder to be private and owned
   by the same user, matching `PKEXEC_UID` or `SUDO_UID` when present, and
   checks the connected process's user ID from the kernel.
3. The caller checks from the kernel that the other end of the socket is root
   before sending anything.
4. One typed request (`install`, `repair`, `remove`, `control`, `logs`,
   `deps`) carries validated fields only. There is no field for a command,
   shell text or arbitrary file path; every path is derived from the runner
   name or checked against the folder rules. Steps stream back as progress
   events; closing the connection cancels before the next step.
5. The registration or removal token travels only over this socket and into
   the upstream runner's protected environment input.

Each runner has a non-secret journal in
`/opt/github-runner-manager/state/journal/<name>.json`, readable and writable
only by root, and a display copy in `state/<owner uid>/` that only its owner
can list. The helper reads only the root copy, so editing the display copy
changes nothing it does. The journal records the
request and what the manager created (user, work folder, folder grants,
Docker group membership, registration), so retries resume at the failed step,
the same request is required to resume, and removal undoes only those changes.
The state folder is traverse-only, so runner jobs cannot list other runners.
Inside a runner's own folders, which its jobs control, file work such as
copying the service wrapper and reading diagnostics runs as the runner user,
so a link planted by a job cannot make root write or read elsewhere. A per-runner lock serializes operations, and
only the user who set up a runner can operate it.

Runner files live in `/opt/github-runner-manager/runners/<name>` (owned by the
runner user, mode 0700), the default work folder in `.../work/<name>`, and
dedicated users' homes in `.../home/<user>`. Services are named
`io.github.soykot360.runner.<name>`: a systemd unit with the same settings as
upstream's `svc.sh`, or a LaunchDaemon with `UserName` so it runs without a
signed-in session. Status and the runner list are read without privileges.

## Platform evidence

| Host | Verified preview paths |
| --- | --- |
| Ubuntu 26.04 x64 | CLI, desktop WebView, Secret Service, SQLCipher, staging |
| Windows Server 2025 x64 | CLI, desktop WebView, Credential Manager, SQLCipher, staging |
| macOS 26 Apple Silicon | CLI, desktop WebView, Keychain, SQLCipher, staging |

[GitHub Actions](https://github.com/soykot360/Github-Runner-Manager/actions)
contains the native and security test results. Runner setup and lifecycle
were accepted live on Ubuntu 24.04 arm64 with systemd; macOS service setup
still needs native acceptance, and Windows host setup is not implemented (see
the [capability matrix](runner-capabilities.md)). See the [roadmap](../ROADMAP.md).
