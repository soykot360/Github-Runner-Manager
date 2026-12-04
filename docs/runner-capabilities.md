# Runner capability matrix

This matrix lists every runner operation, the Desktop control and CLI command
that perform it, the credential it needs, where it works and the evidence
behind it. Desktop and CLI call the same Go packages (`internal/runners`,
`internal/githubapi`), so validation, review text and errors are identical.

Evidence keys:

- **Live**: exercised end to end against GitHub with real jobs on a disposable
  Ubuntu 24.04 arm64 systemd host, private test repository, 2026-12-04.
- **Go**: Go tests with a fake host (`internal/runners`) or a mock GitHub API
  (`internal/githubapi`), on macOS and Linux.
- **UI**: Playwright tests of the Desktop screens with a mocked backend, in
  Chromium and WebKit, light and dark, minimum and default window sizes, axe.
- **Pending**: implemented, native acceptance not yet run.

## Credentials and what they can do

| Credential | Registers | Removes | Lists repos and orgs | Reads runners | Labels, groups, delete on GitHub |
| --- | --- | --- | --- | --- | --- |
| Registration token, copied from the target's *New self-hosted runner* page (1 hour) | Yes, only its own target | No | No | No | No |
| Removal token (1 hour) | No | Yes, only its own target | No | No | No |
| Saved account (PAT, GitHub CLI session, browser device login) | Requests a fresh registration token just before registering | Requests a removal token just before removing | Yes | Yes | Yes, with the permissions below |

Host changes (users, folders, Docker, services, dependencies) never use a
GitHub credential. They go through operating-system authorization to the
[privileged runner helper](architecture.md#privileged-runner-helper).

Tokens are never saved. They pass from the Desktop or CLI to the helper over its
private socket, then to the upstream `config.sh` in the environment variable
`ACTIONS_RUNNER_INPUT_TOKEN`, which upstream reads as a secret input and masks.
They never appear in process arguments, the setup journal, logs or diagnostics.
While `config.sh` runs (a few seconds), its environment can be read by root and
by the runner user, which is the account the token registers.

## GitHub permissions

From GitHub's REST reference and fine-grained permission tables, checked
2026-12-04. "FG" means fine-grained personal access tokens and GitHub App
tokens. All also require admin access to the target.

| Operation | Repository | Organization | Enterprise |
| --- | --- | --- | --- |
| List or read runners | classic `repo`; FG Administration: read | classic `admin:org`; FG Self-hosted runners: read | classic `manage_runners:enterprise`; FG not accepted |
| Registration or removal token, delete runner, set labels | classic `repo`; FG Administration: write | classic `admin:org`; FG Self-hosted runners: write | classic `manage_runners:enterprise` |
| Runner group membership | not applicable | classic `admin:org`; FG Self-hosted runners: write | classic `manage_runners:enterprise` |
| Group repository access | not applicable | classic `admin:org`; FG Self-hosted runners: write | not applicable |
| Job activity | classic `repo`; FG Actions: read | needs a repository | needs a repository |

The Add Runner review and every token error name the permission needed. SAML
SSO and organization approval failures are reported with GitHub's hint.

## Operations

| Area | Operation | Desktop | CLI | Credential | Linux | macOS | Windows | Evidence |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Add | Registration-token path, no account | Runners → Add runner → *Paste a registration token*; Accounts empty state | `ghrunner runner add --url URL --registration-token-stdin` | Registration token | Yes | Yes | No (1) | Live, Go, UI; macOS Pending |
| Add | Account path, searchable targets, default account preselected | Add runner → *Use a saved account* | `ghrunner [--account ID] runner add --url URL` | Account | Yes | Yes | No (1) | Live, UI; macOS Pending |
| Add | Organization target, runner group | Add runner, group list from the account | `--url https://HOST/ORG --group NAME` | Either | Yes | Yes | No (1) | Go, UI; org live test skipped by scope decision |
| Add | Enterprise target | Manual URL | `--url https://HOST/enterprises/NAME` | Either; classic token for account | Yes | Yes | No (1) | Go (parsing, endpoints); live Pending |
| Add | GitHub Enterprise Server | Manual URL; account must belong to that host | `--url https://HOST/...` (GHES API at `https://HOST/api/v3`) | Token, or a GitHub CLI session on that host | Yes | Yes | No (1) | Go; live Pending |
| Add | Name, labels, workspace, ephemeral, no auto-update, start at boot | Runner settings step | `--name --labels --workspace --ephemeral --disable-update --no-start-at-boot` | — | Yes | Yes | No (1) | Live, Go, UI |
| Add | JIT configuration | Not offered | Not offered | | | | | Unsupported (2) |
| Add | Review and dry run (no token, no change) | Review step | `--dry-run` | None | Yes | Yes | Reports unsupported | Live, Go, UI, CI smoke |
| Users | New dedicated non-admin user (default) | User and permissions step | `--create-user NAME` (default `ghr-NAME`) | OS authorization | `useradd --system`, no shell | Hidden account, own group | No (1) | Live; macOS Pending |
| Users | Existing non-admin user (admins and your own account refused) | User and permissions step | `--existing-user NAME` | OS authorization | Yes | Yes | No (1) | Live, Go |
| Workspace | Outside home folders, including another volume | Work folder field | `--workspace PATH` | OS authorization | Yes | Yes | No (1) | Live (second volume) |
| Folders | Extra read-only or read/write folder; symlinks resolved; credentials, system and others' folders refused; parents get traverse only | Add folder | `--read PATH`, `--write PATH` | OS authorization | POSIX ACL with default ACL | ACL with inheritance | No (1) | Live (grant and denial checked by a job), Go |
| Docker | Off by default; rootful socket only with explicit consent and risk shown | Docker checkbox | `--docker` | OS authorization | `docker` group, verified as runner user, revoked on removal | No (3) | No (1) | Live |
| Dependencies | Detect and install runtime libraries from apt | Review lists them; installed during setup | Automatic in `runner add`; `ghrunner runner deps` | OS authorization | apt hosts | None needed | No (1) | Live (libicu, acl) |
| Setup | Progress, cancel, retry from the failed step, idempotent | Progress view: Stop after this step, Retry | Ctrl+C; rerun the same command (exit code 3) | Token only if not yet registered | Yes | Yes | No (1) | Live (interrupt + retry), Go, UI |
| Inventory | Runners set up on this computer | Runners → On this computer | `ghrunner runner list [--github]` | None; account for GitHub state | Yes | Yes | Lists none | Live, UI |
| Inventory | Runners on GitHub | Runners → On GitHub | `ghrunner runners SCOPE TARGET` | Account | Yes | Yes | Yes | Earlier releases, UI |
| Inventory | Adopt an existing installation | Not offered | Not offered | | | | | Unsupported (4) |
| States | Running/stopped, starts at boot or not, GitHub online/offline/busy as separate columns | Runner table | `runner list --github` | Account for GitHub state | Yes | Yes | No (1) | Live, UI |
| Service | Start, stop, restart (busy guard asks before cancelling a job) | Runner actions | `ghrunner runner start\|stop\|restart NAME [--force]` | OS authorization | systemd | LaunchDaemon | No (1) | Live (busy guard during a real job), Go, UI |
| Service | Start at boot on or off | Runner actions | `ghrunner runner enable\|disable NAME` | OS authorization | systemd | launchd | No (1) | Live |
| Logs | Service and runner diagnostics, tokens removed | Runner actions → Logs | `ghrunner runner logs NAME` | OS authorization | journald + `_diag` | `_diag` | No (1) | Live, Go |
| Labels | Replace custom labels; built-in labels kept | Runner actions → Edit labels | `ghrunner runner labels SCOPE TARGET RUNNER_ID LABEL...` | Account | Yes | Yes | Yes | Live, Go |
| Groups | Move a runner between groups | GitHub runner details → Move to runner group | `ghrunner groups add-runner\|remove-runner SCOPE TARGET GROUP_ID RUNNER_ID` | Account | Yes | Yes | Yes | Go, UI |
| Groups | Repository access of a selected-repositories group | Runner groups → group → Allow or Remove repository | `ghrunner groups allow-repo\|deny-repo ORG GROUP_ID OWNER/REPO` | Account | Yes | Yes | Yes | Go, UI |
| Updates | Upstream automatic runner updates (default) | On unless *Turn off automatic updates* | default; `--disable-update` | — | Yes | Yes | No (1) | Live (installed 2.338.2, GitHub reports version) |
| Updates | Manager-controlled runner update | Not offered | Not offered | | | | | Unsupported (5) |
| Repair | Reinstall service, reapply folder and Docker access, recheck | Runner actions → Repair; *Finish setup* for unfinished runners | `ghrunner runner repair NAME` | OS authorization | Yes | Yes | No (1) | Live (deleted unit and stripped ACL restored) |
| Removal | Stop; Don't start at boot; Remove local; Unregister; delete work folder; delete user, as separate choices; only what setup created is deleted | Runner actions → Stop, Don't start at boot, Remove… | `stop`, `disable`, `remove NAME [--unregister] [--delete-workspace] [--delete-user]` | Removal token or account for unregister | Yes | Yes | No (1) | Live (both credential paths), Go, UI |
| Removal | Delete from GitHub when the computer is gone | GitHub runner details → Delete on GitHub | `ghrunner runner delete-remote SCOPE TARGET RUNNER_ID` | Account | Yes | Yes | Yes | Live, Go, UI |
| Jobs | Recent jobs a runner ran in a repository | Runner actions → Recent jobs | `ghrunner runner jobs OWNER/REPO NAME` | Account | Yes | Yes | Yes | Live, Go |

CLI commands print JSON on success. Exit codes: 0 success, 1 failure, 2 invalid
request (nothing changed), 3 setup or removal stopped partway (run the same
command again to continue). Non-interactive runs need `--yes`; without
`--url` in a terminal, `runner add` asks for each setting.

## Unsupported or limited

1. **Windows host setup.** A Windows service account and UAC helper are not
   built. On Windows the app manages labels, groups, jobs and GitHub-side
   removal; register Windows hosts with GitHub's `config.cmd`, which installs
   the service as NETWORK SERVICE.
2. **JIT runners.** A JIT configuration is a one-time secret consumed by
   `run.sh --jitconfig`; the persistent service wrapper cannot reuse it.
   Ephemeral runners give the one-job behavior with a regular registration.
3. **Docker on macOS.** Docker Desktop's socket belongs to the signed-in user
   and cannot be shared with a separate runner account.
4. **Adopting existing installations.** Their credentials and files were not
   created by the manager, so removal could not tell what is safe to undo. The
   app lists only runners it set up; existing ones keep working untouched.
5. **Manager-controlled runner updates.** Runners keep GitHub's built-in
   automatic update. If you turn it off, GitHub stops sending jobs to a runner
   once it falls more than 30 days behind an available release; update by
   removing and adding the runner, which installs the version this app pins
   (shown in `runner list` as `runner_version`, and by GitHub as `version`).
