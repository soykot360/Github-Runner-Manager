# Architecture

The CLI and the Desktop share the same Rust code (`crates/core`) for accounts, the
GitHub API, runner setup and operation, and application updates. Both run in the active user's desktop session or
terminal and use a process lock when opening profile state.

```mermaid
flowchart LR
    User --> CLI[CLI]
    User --> UI[Desktop: Carbon interface in WebAssembly]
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
4. One typed request (`install`, `repair`, `remove`, `control`, `update`,
   `rollback`, `reconfigure`, `edit-user`, `rename`, `register`, `clean`, `jit`, `logs`, `deps`, `toolchain`,
   `toolchain-all`, `access`, `audit`, `backup`, `restore`, `schedule-clean`,
   `schedule-backup`, `autoscale`, or a `batch` of
   these) carries validated fields only. The helper checks the caller's role
   and ownership for each operation and appends it to the audit trail. There is no field for a command,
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
so a link planted by a job cannot make root write or read elsewhere. A
per-runner lock serializes operations, and only the user who set up a runner, an
administrator or someone with a [role](guide/6-maintain.md#roles) can operate it.

Runner files live in `/opt/github-runner-manager/runners/<name>` (owned by the
runner user, mode 0700), the default work folder in `.../work/<name>`, and
dedicated users' homes in `.../home/<user>`. On Linux the files under `bin` and
`externals` (about 650 MB per runner version) are hard links to one copy per
version in `.../packages/<version>`. Root owns that copy, nobody can write it,
and it is shared while the staged tree is still root's, never in a live runner
folder. A runner owns its folders, so GitHub's self-update can still replace
them. The last runner of a version to go takes the copy with it. Existing
runners switch to the shared copy at their next `runner update`. Services are named
`io.github.soykot360.runner.<name>`: a systemd unit with the same settings as
upstream's `svc.sh`, or a LaunchDaemon with `UserName` so it runs without a
signed-in session. Status and the runner list are read without privileges.

## Other computers over SSH

The Desktop manages another computer's runners by starting the `ghrunner`
installed there through the system's `ssh`, one short session per operation. The sessions
to one computer share a connection for a minute (`ControlMaster`, not on Windows):

```mermaid
flowchart LR
    UI[Desktop here] -->|token request| GitHub[GitHub API]
    UI -->|ssh, JSON lines| Remote[ghrunner remote]
    Remote -->|sudo -n, or already root| Helper[Runner helper there]
```

`crates/backend` holds both ends (`computers.rs` and `serve.rs`). The request names one of
a fixed list of the operations the local Desktop uses itself;
progress and the result come back as JSON lines. Closing the connection
cancels before the next step. Work that needs a GitHub account (tokens,
labels, groups, online state) is done here, so no account reaches the other
computer. The protocol number changes when the two ends stop being compatible.
Requests from here run unattended there, so the helper is started with
`sudo -n` and never prompts.

A computer without the app gets it from `install.rs`: a fixed probe
reads its system, the DEB of this exact version is authenticated here against
the signed release manifest (as for an update), and a fixed shell program
receives it on standard input, compares its SHA-256 and runs APT. The checksum
is the only value placed in that program.

### Decision: one-shot helper and a plaintext hash-chained audit trail

The original plan called for a long-running management daemon that owns local
state, and an encrypted, tamper-evident audit store. The shipped design does
neither, on purpose:

- **No daemon.** Each privileged operation starts the same signed binary in
  helper mode for one authorization (pkexec, sudo or the macOS administrator
  prompt over a private Unix socket; UAC and a per-call named pipe on
  Windows that only the requesting account and elevated administrators can
  open, checked against the exact process UAC started). The helper serves one
  request (or one `batch`) and exits. Nothing privileged listens between
  operations, so there is no standing root socket to attack, no
  daemon-to-client authentication scheme to get wrong and no root process to
  update in place. Runner state stays authoritative in root-owned journals,
  which any helper run reads fresh. The costs: every change needs a new OS
  authorization (bulk actions and fleet apply group theirs into one), nothing
  privileged runs on a schedule, and long JIT supervision keeps the
  CLI open for its duration.
- **Audit trail not encrypted.** Entries are appended by the helper to
  `state/journal/audit/audit.log`, readable only by root (and by holders of
  the auditor or admin role through the helper). Each entry carries the hash
  of the one before it; `ghrunner audit verify` reports edits, gaps and
  reordering. Entries contain no tokens or other secrets, so encryption would
  add only confidentiality against root, and any key the helper can use, root
  can use too. Limits: an administrator can rewrite the whole chain
  consistently (keep the head hash from `audit verify` somewhere else to
  detect that); if the trail can't be written, the operation has already
  happened and the error says so; retention prunes old files, and `verify`
  reports where the kept chain starts.

Reopening either decision is a new requirement, not a defect: a daemon would
be needed for unattended privileged scheduling, and an external append-only
store for protection against a malicious administrator.

## Containers

```mermaid
flowchart TB
    subgraph Person["People"]
        Admin[Administrator or operator]
    end
    subgraph Host["Computer running runners"]
        CLI[ghrunner CLI]
        Desktop[Desktop app: system WebView + Carbon]
        Helper[Privileged helper: same binary, one request per authorization]
        Profiles[(Encrypted profiles: SQLCipher)]
        Vault[OS vault: Keychain, Secret Service, Credential Manager]
        Journals[(Root-owned journals, roles, audit trail, toolchain state)]
        Runners[Runner services, one OS account each]
        Store[(Read-only toolchain store)]
    end
    GitHub[GitHub.com API]
    Releases[Publishers: runner releases, nodejs.org, go.dev, Temurin, Microsoft]

    Admin --> CLI & Desktop
    CLI & Desktop --> Profiles & Vault
    CLI & Desktop -->|registration, labels, groups, workflow runs| GitHub
    CLI & Desktop -->|socket, after OS authorization| Helper
    Helper --> Journals & Runners & Store
    Helper -->|verified downloads| Releases
    Runners -->|jobs| GitHub
```

## Runner lifecycle

```mermaid
stateDiagram-v2
    [*] --> Planned: add, clone, adopt, fleet plan
    Planned --> SettingUp: apply (token requested just in time)
    SettingUp --> SettingUp: retry resumes at the failed step
    SettingUp --> Running: verify
    Running --> Stopped: stop, disable
    Stopped --> Running: start, enable
    Running --> Running: reconfigure, update, rollback, repair, toolchains
    Running --> Removing: remove
    Stopped --> Removing: remove
    SettingUp --> Removing: remove an unfinished setup
    Removing --> [*]: unregister, undo only what setup added
```

Setup steps, in order: `user`, `directories`, `package`, `dependencies`,
`folders`, `docker`, `isolation`, `register`, `service`, `verify`. Each is
recorded in the journal; a JIT runner registers just in time for each job, and
an adopted runner keeps its existing registration.

## Setup sequence

```mermaid
sequenceDiagram
    participant U as CLI or Desktop (user)
    participant G as GitHub
    participant H as Helper (root or administrator)
    participant R as Runner account
    U->>U: validate request, preview every change
    U->>H: start through pkexec, sudo, macOS prompt or UAC
    H-->>U: connects back; both check the peer's identity
    U->>G: request registration token (account) just before it is needed
    U->>H: install request + token over the private socket
    H->>H: authorize role and owner, lock runner, journal each step
    H->>R: config and file work as the runner account
    R->>G: register
    H->>H: install service, verify it runs, append audit entry
    H-->>U: progress events, then the record
```

## Stored data

```mermaid
erDiagram
    ACCOUNT {
        text id PK "UUID"
        text login
        int github_id
        text host
        text method "pat, gh, device, app"
        text display_name
        int is_default
    }
    VAULT_ENTRY {
        text name PK "database key, per-account credential, pending rotation key"
    }
    RUNNER_JOURNAL {
        text name PK
        json request
        int owner_uid
        json grants "folder access replaced, to restore"
        bool registered
        bool installed
        text runner_version
        text previous_runner_version
        json steps
    }
    ACCESS_GRANT {
        text role "admin, operator, auditor, viewer"
        text kind "user or group"
        text name
        text id "uid, gid or SID"
    }
    AUDIT_ENTRY {
        int seq PK
        text actor
        text op
        text runner
        text result
        text prev "hash of the previous entry"
        text hash
    }
    TOOL_STATE {
        text tool
        text version
        text runner
        text mode "link or copy"
    }
    ACCOUNT ||--|| VAULT_ENTRY : "credential in"
    RUNNER_JOURNAL ||--o{ AUDIT_ENTRY : "changes recorded in"
    RUNNER_JOURNAL ||--o{ TOOL_STATE : "toolchains attached"
    ACCESS_GRANT }o--o{ RUNNER_JOURNAL : "authorizes operations on"
```

Profiles live in the user's SQLCipher database (schema version 3, migrated
on open); secrets only in the OS vault. Journals, roles, the audit trail and
toolchain state live under the root-owned manager folder and hold no secrets.

## Platform evidence

The live acceptance and Desktop click-through runs below ended with
0.1.1-beta.2; CI repeats the build, package, vault and WebView checks on every
change.

| Host | Verified paths |
| --- | --- |
| Ubuntu 26.04 x64 and ARM64 | CLI, desktop WebView, Secret Service, SQLCipher, staging, DEB install, live runner acceptance (x64 also recovery and privilege) |
| Ubuntu 24.04 x64 and ARM64 | CLI, desktop WebView, Secret Service, SQLCipher, staging, own DEB install; live runner setup (restricted profile) on a 24.04 x64 server; stable acceptance and Desktop click-through jobs |
| Fedora 45 x64 and ARM64 | Native build, RPM install, desktop WebView, Secret Service, SQLCipher, live runner acceptance |
| Windows Server 2025 x64, Windows 11 ARM64 | CLI, desktop WebView, Credential Manager, SQLCipher, staging, x64 and ARM64 installers, runner account host test, live runner acceptance |
| macOS 26 Apple Silicon and Intel | CLI, desktop WebView, Keychain, SQLCipher, staging, DMG, live runner acceptance |

[GitHub Actions](https://github.com/soykot360/Github-Runner-Manager/actions)
contains the native and security test results. Earlier
live acceptance runs covered every host above (see the [capability matrix](runner-capabilities.md)). See the [roadmap](../ROADMAP.md).
