# Runner capability matrix

This matrix lists every runner operation, the Desktop control and CLI command
that perform it, the credential it needs and where it works. **Status** reflects
evidence on the commit that last changed this file, not intent:

- **Verified (live)**: exercised end to end against GitHub on a disposable host.
- **Verified (tests)**: covered by automated tests with a mocked GitHub or host.
- **Implemented**: code exists, acceptance evidence is pending.
- **Unsupported**: not offered; the reason column says why.

Desktop and CLI call the same Go packages (`internal/runners`, `internal/githubapi`),
so validation, review text and error messages are identical.

## Credentials and what they can do

| Credential | Registers a runner | Removes a runner | Lists repos/orgs | Reads runners | Edits labels or groups |
| --- | --- | --- | --- | --- | --- |
| Registration token (from the GitHub settings page, 1 hour) | Yes, only for its own target | No | No | No | No |
| Removal token (1 hour) | No | Yes, only for its own target | No | No | No |
| Saved account (PAT, GitHub CLI session, OAuth device login) | Yes, requests a fresh token when you confirm | Yes | Yes | Yes | Yes, with the permissions below |
| GitHub App tokens | Not a sign-in method of this app | | | | |

Local host changes (users, folders, Docker, services) never use a GitHub
credential. They go through operating-system authorization (polkit or sudo on
Linux, the administrator prompt on macOS) to the restricted helper described in
[architecture](architecture.md#privileged-runner-helper).

## GitHub permissions per operation

From GitHub's REST reference and its fine-grained permission tables
(checked 2026-12-04). "FG" covers fine-grained personal access tokens and GitHub
App tokens.

| Operation | Repository scope | Organization scope | Enterprise scope |
| --- | --- | --- | --- |
| List, get runners | classic `repo`; FG Administration: read | classic `admin:org`; FG Self-hosted runners: read | classic `manage_runners:enterprise`; FG not listed |
| Registration token, removal token, JIT config | classic `repo`; FG Administration: write | classic `admin:org`; FG Self-hosted runners: write | classic `manage_runners:enterprise`; FG not listed |
| Delete runner on GitHub | as above, write | as above, write | as above |
| Add, replace, remove custom labels | as above, write | as above, write | as above |
| Runner groups: list, create, rename, delete, members, repository access | not applicable | classic `admin:org`; FG Self-hosted runners: read/write | Not offered (no documented token type) |

All tokens also need admin access to the repository, organization or enterprise.

## Operations

| Area | Operation | Desktop | CLI | Credential | Linux | macOS | Windows | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Add | Registration-token path | Runners → Add runner → *Use a registration token* | `ghrunner runner add --target URL --registration-token-stdin` | Registration token | Yes | Yes | No (1) | Implemented |
| Add | Account path, repository or organization | Add runner → *Use a connected account* | `ghrunner runner add --account ID --target URL` | Account with write permission | Yes | Yes | No (1) | Implemented |
| Add | Enterprise target | Account path, manual URL | `--target https://github.com/enterprises/NAME` | Classic token with `manage_runners:enterprise` | Yes | Yes | No (1) | Implemented, unverified live |
| Add | GitHub Enterprise Server host | Manual target URL | `--target https://HOST/OWNER/REPO` | As for the scope | Yes | Yes | No (1) | Implemented, unverified live |
| Add | Ephemeral (one job) | Advanced settings | `--ephemeral` | Either | Yes | Yes | No (1) | Implemented |
| Add | JIT configuration | Not offered | Not offered | | | | | Unsupported (2) |
| Add | Dry run and review | Review step | `--dry-run` | None | Yes | Yes | Yes | Implemented |
| Users | Dedicated non-admin user (default) | Runner user step | `--create-user NAME` | OS authorization | Yes | Yes | No (1) | Implemented |
| Users | Existing eligible user | Runner user step | `--existing-user NAME` | OS authorization | Yes | Yes | No (1) | Implemented |
| Workspace | Custom location, another drive | Runner user step | `--workspace PATH` | OS authorization | Yes | Yes | No (1) | Implemented |
| Folders | Extra read-only or read/write folder | Advanced → Additional folder access | `--read PATH`, `--write PATH` | OS authorization | Yes (POSIX ACL) | Yes (ACL) | No (1) | Implemented |
| Docker | Grant access (off by default) | Advanced → Docker access | `--docker` | OS authorization | Rootful socket via `docker` group, needs consent | No (3) | No (1) | Implemented |
| Dependencies | Detect and install runtime libraries | Review step | `ghrunner runner deps` | OS authorization | apt hosts | None needed | No (1) | Implemented |
| Inventory | Local runners managed by this app | Runners → This computer | `ghrunner runner list` | None | Yes | Yes | No (1) | Implemented |
| Inventory | Remote runners on GitHub | Runners → GitHub | `ghrunner runners SCOPE TARGET` | Account | Yes | Yes | Yes | Verified (live, earlier releases) |
| Inventory | Adopt an existing local installation | Not offered | Not offered | | | | | Unsupported (4) |
| Service | Start, stop, restart | Runner actions | `ghrunner runner start|stop|restart ID` | OS authorization | systemd | launchd | No (1) | Implemented |
| Service | Start at boot on/off | Runner actions | `ghrunner runner enable|disable ID` | OS authorization | systemd | launchd | No (1) | Implemented |
| Service | Status: running, boot, GitHub state | Runner table | `ghrunner runner status ID` | Account optional for GitHub state | Yes | Yes | No (1) | Implemented |
| Service | Logs (redacted) | Runner actions → Logs | `ghrunner runner logs ID` | OS authorization | Yes | Yes | No (1) | Implemented |
| Configuration | Edit custom labels | Remote runner details | `ghrunner runner labels SCOPE TARGET RUNNER_ID` | Account, write | Yes | Yes | Yes | Implemented |
| Configuration | Group membership | Runner groups view | `ghrunner groups add-runner|remove-runner` | Account, org write | Yes | Yes | Yes | Implemented |
| Updates | Upstream automatic runner updates | Default on, advanced toggle | `--disable-update` | | Yes | Yes | No (1) | Implemented |
| Updates | Manager-controlled runner update | Not offered | Not offered | | | | | Unsupported (5) |
| Repair | Reapply service and permissions, retry failed setup | Runner actions → Repair | `ghrunner runner repair ID` | OS authorization | Yes | Yes | No (1) | Implemented |
| Removal | Stop, disable, unregister, remove local files | Runner actions → Remove (separate choices) | `ghrunner runner remove ID [--unregister] [--delete-workspace] [--delete-user]` | Removal token or account; OS authorization | Yes | Yes | No (1) | Implemented |
| Removal | Delete from GitHub when the host is gone | Remote runner details → Delete on GitHub | `ghrunner runner delete-remote SCOPE TARGET RUNNER_ID` | Account, write | Yes | Yes | Yes | Implemented |
| Jobs | Current job of a busy runner (repository scope) | Runner details | `ghrunner runner status ID --jobs` | Account, Actions: read | Yes | Yes | Yes | Implemented |

Reasons for unsupported or limited combinations:

1. Windows host operations need a separate service account and UAC design. This
   round implements the GitHub-side operations on Windows only. Use the
   upstream `config.cmd` for Windows hosts until that lands.
2. JIT configurations are single-use secrets passed to `run.sh`. A persistent
   service cannot reuse them, so the manager registers ephemeral runners
   instead.
3. Docker Desktop on macOS exposes a socket owned by the signed-in user. Sharing
   it with a separate service account is not supported by Docker.
4. Existing installations store credentials the manager did not create; adopting
   them safely needs an ownership audit that is not implemented yet.
5. The manager pins one verified runner version. Runners keep GitHub's own
   automatic update unless you disable it. Disabled runners must be updated by
   hand within GitHub's support window (see GitHub's runner update policy).
