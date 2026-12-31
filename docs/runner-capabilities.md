# Runner capability matrix

This matrix lists every runner operation, the Desktop control and CLI command
that perform it, the credential it needs, where it works and the evidence
behind it. Desktop and CLI call the same Rust code (`crates/core`), so validation, review text and errors are identical.

Evidence keys:

- **Live**: exercised end to end against GitHub with real jobs on a disposable
  Ubuntu 24.04 arm64 systemd host, private test repository, 2026-12-04.
- **Unit**: Rust tests with a fake host or a mock GitHub API, on macOS, Linux
  and Windows.
- **UI**: Playwright tests of the Desktop screens with a mocked backend, in
  Chromium and WebKit, light and dark, minimum and default window sizes, axe.
- **Live R**: restricted-profile acceptance on the same kind of host, 2026-12-05:
  two runners on one restricted user, rootless Docker jobs, login and outbound
  controls, busy guard, interrupted setup, removing one then the last runner.
- **Pending**: implemented, native acceptance not yet run.

The live acceptance workflows ran up to 0.1.1-beta.2 and are no longer in the
repository, so **Live** entries record those runs, not later versions. CI still
runs the unit and UI tests and the native package, vault and WebView checks on
every platform.

## Required and optional

Still open: the OAuth device sign-in has run against a fake GitHub only. A
live run needs an OAuth or GitHub App with device flow enabled and a person to
enter the code in a browser.

Removed, not missing: enterprise-level runners, GitHub Enterprise Server and
GHE.com. Records from older versions are kept and flagged; see
[migration](migration.md#from-versions-that-managed-github-enterprise).

Optional, and not counted as missing: destination allowlists for outbound
traffic (not offered; the port filter is, see limit 8), hosted orchestration of
runners on cloud machines (not built), and paid code signing or notarization
(the [installation](installation.md) guide states the trust limits).

## Credentials and what they can do

| Credential | Registers | Removes | Lists repos and orgs | Reads runners | Labels, groups, delete on GitHub |
| --- | --- | --- | --- | --- | --- |
| Registration token, copied from the target's *New self-hosted runner* page (1 hour) | Yes, only its own target | No | No | No | No |
| Removal token (1 hour) | No | Yes, only its own target | No | No | No |
| Saved account (PAT, GitHub CLI session, browser device login, GitHub App installation) | Requests a fresh registration token just before registering | Requests a removal token just before removing | Yes | Yes | Yes, with the permissions below |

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

| Operation | Repository | Organization |
| --- | --- | --- |
| List or read runners | classic `repo`; FG Administration: read | classic `admin:org`; FG Self-hosted runners: read |
| Registration or removal token, delete runner, set labels | classic `repo`; FG Administration: write | classic `admin:org`; FG Self-hosted runners: write |
| Runner group membership | not applicable | classic `admin:org`; FG Self-hosted runners: write |
| Group repository access | not applicable | classic `admin:org`; FG Self-hosted runners: write |
| Job activity | classic `repo`; FG Actions: read | needs a repository |

The Add Runner review and every token error name the permission needed. SAML
SSO and organization approval failures are reported with GitHub's hint.

## Operations

| Area | Operation | Desktop | CLI | Credential | Linux | macOS | Windows | Evidence |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Add | Registration-token path, no account | Runners → Add runner → *Paste a registration token*; *Add runner with a token* (empty Runners page and Accounts) opens this mode even when accounts are saved | `ghrunner runner add --url URL --registration-token-stdin` | Registration token | Yes | Yes | Yes (1) | Live (Ubuntu, Fedora, macOS, Windows; x64 and ARM64), Unit, UI |
| Add | Account path, searchable targets, the account chosen in the top bar preselected | Runners → Add runner, or Runners on GitHub → Add runner → *Use a saved account* | `ghrunner [--account ID] runner add --url URL` | Account | Yes | Yes | Yes (1) | Live (Ubuntu, Fedora, macOS, Windows; x64 and ARM64), UI |
| Add | Organization target, runner group | Add runner, group list from the account | `--url https://github.com/ORG --group NAME` | Either | Yes | Yes | Yes (1) | Live (organization runner on every acceptance host), Unit, UI |
| Add | Name, labels, workspace, ephemeral, no auto-update, start at boot | Runner settings step | `--name --labels --workspace --ephemeral --disable-update --no-start-at-boot` | — | Yes | Yes | Yes (1) | Live, Unit, UI |
| Add | JIT configuration | CLI only | `ghrunner runner add --jit`, `ghrunner runner jit NAME [--jobs N]` | Account | Yes | Yes | Yes | Live (2) |
| Add | Review and dry run (no token, no change) | Review step | `--dry-run` | None | Yes | Yes | Yes | Live, Unit, UI, CI smoke |
| Users | New dedicated non-admin user (default) | *User and work folder* options | `--create-user NAME` (default `ghr-NAME`) | OS authorization | `useradd --system` with an unused ID from 500 to 899, no shell, locked password | Hidden account, own group | Yes (1) | Live on every acceptance host, Live R |
| Users | Existing non-admin user (admins, your own account, login shells, usable passwords and sudo rules refused for the restricted profile) | *User and work folder* options | `--existing-user NAME` | OS authorization | Yes | Yes | Yes (1) | Live, Live R, Unit |
| Users | Restricted profile (default) or standard | Profile choice | `--profile restricted\|standard` | — | Yes | Login and SSH only (6) | Yes (1) | Live R, Unit, UI |
| Users | Several runners on one user: shared access shown, mismatched policies refused, shared resources handed over on removal | Note under *Run jobs as*; *Users* list under the runners and the runner page show who shares; removal review | `--existing-user NAME`; `remove --dry-run` | OS authorization | Yes | Yes | Yes (1) | Live R, Unit, UI |
| Users | Move a runner to another existing or new user; the registration stays, an interrupted move is finished by repair | Runner actions → Change user… | `ghrunner runner change-user NAME USER [--create]` | OS authorization | Yes | Yes | Yes (1) | Unit, UI |
| Isolation | SSH and SFTP denied (sshd `DenyGroups`), no interactive login, sudo cannot elevate; checked with `sshd -T`, `passwd -S`, `sudo -l` | Runner page › Overview › Security controls | `runner list` (`controls`) | OS authorization | Yes | Yes | Yes (1) | Live R (ssh, sftp, su, sudo refused; control user allowed); live on macOS 26 Apple Silicon and Intel (Native lifecycle: ssh and sftp with a valid key refused before a session, `sshd -T` shows `DenyGroups ghrm-nologin`) |
| Isolation | Service sandbox: read-only system, private /tmp, other homes and the manager's state hidden, no privilege gain; effective access checked as the service | Runner page › Overview › Security controls | `runner list` | OS authorization | systemd | No (6) | Yes (1) | Live R, Unit |
| Isolation | Outbound limited to DNS, HTTP and HTTPS ports per runner user, to any host | *Outbound network* › Web ports only | `--outbound web` | OS authorization | nftables by port (8), boot unit the services require | No (6) | Yes (1) | Live R (SSH out blocked, HTTPS open) |
| Isolation | Outbound limited to GitHub and listed websites per runner user, through a proxy the app runs on the computer; blocks name lookups and programs that ignore proxy settings; needs the Restricted profile, without Docker | *Outbound network* › Only the websites I list | `--outbound sites:NAME,*.NAME` | OS authorization | nftables and a proxy service with its own user | No | No | Unit, Playwright |
| Workspace | Outside home folders, including another volume; a new dedicated user with the restricted profile gets the default `.../work/<name>` without being asked | Work folder field (shown for the standard profile or an existing user) | `--workspace PATH` | OS authorization | Yes | Yes | Yes (1) | Live (second volume) |
| Folders | Extra read-only or read/write folder; symlinks resolved; credentials, system and others' folders refused; parents get traverse only | Add folder | `--read PATH`, `--write PATH` | OS authorization | POSIX ACL with default ACL | ACL with inheritance | Yes (1) | Live (grant and denial checked by a job), Unit |
| Folders | Existing ACLs kept: prior entries and masks saved before the first change and restored on removal; a grant that would widen a masked entry is refused | — | — | OS authorization | Yes | Top folder only (7) | Yes (1) | Live R (byte-identical after refusal and after removal), Unit |
| Docker | Rootless Docker (default when Docker is on): the user's own daemon, set up, verified and removed by the manager | *Docker for jobs: Rootless* | `--docker` | OS authorization | Docker CE rootless extras, subordinate IDs, linger | No (3) | No (3) | Live R (`docker run`, container job, service container) |
| Docker | Rootful Docker (`docker` group, `docker-users` on Windows): standard profile only, with explicit consent and risk shown | *Docker for jobs: Rootful* | `--profile standard --docker-rootful` | OS authorization | `docker` group, verified, revoked on removal | No (3) | Steps only (3) | Live (earlier build), Unit |
| Dependencies | Detect and install runtime libraries from apt, during setup or on their own (the standalone check lists missing packages first and installs after confirmation and OS authorization) | Add runner review lists them and setup installs them; Health and backup › Health › *Runner libraries*: Check, then Install missing libraries… | Automatic in `runner add`; `ghrunner runner deps` | OS authorization | apt hosts | None needed | Yes (1) | Live (libicu, acl) |
| Setup | Progress, cancel, retry from the failed step, idempotent | Progress view: Stop after this step, Retry | Ctrl+C; rerun the same command (exit code 3) | Token only if not yet registered | Yes | Yes | Yes (1) | Live (interrupt + retry; also macOS 26 and Windows Server 2025, recovery jobs), Unit, UI |
| Inventory | Runners set up on this computer | Runners (refreshes by itself) | `ghrunner runner list [--github]` | None; account for GitHub state | Yes | Yes | Yes | Live, UI |
| Inventory | Runners on GitHub | Runners on GitHub | `ghrunner runners SCOPE TARGET` | Account | Yes | Yes | Yes | Earlier releases, UI |
| Inventory | Adopt an existing installation | Health and backup › Adopt a runner | `ghrunner runner adopt FOLDER` | OS authorization | Yes | Yes | Yes | Live on Ubuntu (4) |
| States | Running/stopped, starts at boot or not, GitHub online/offline/busy as separate columns | Runner table | `runner list --github` | Account for GitHub state | Yes | Yes | Yes (1) | Live, UI |
| Service | Start, stop, restart (busy guard asks before cancelling a job) | Runner actions | `ghrunner runner start\|stop\|restart NAME [--force]` | OS authorization | systemd | LaunchDaemon | Yes (1) | Live (busy guard during a real job), Unit, UI |
| Service | Start at boot on or off | Runner page › Settings | `ghrunner runner enable\|disable NAME` | OS authorization | systemd | launchd | Yes (1) | Live |
| Logs | Service and runner diagnostics, tokens removed | Runner page › Logs | `ghrunner runner logs NAME` | OS authorization | journald + `_diag` | `_diag` | Yes (1) | Live, Unit |
| Labels | Replace custom labels; built-in labels kept | Runner actions → Edit labels | `ghrunner runner labels SCOPE TARGET RUNNER_ID LABEL...` | Account | Yes | Yes | Yes | Live, Unit |
| Groups | Move a runner between groups | GitHub runner details → Move to runner group | `ghrunner groups add-runner\|remove-runner SCOPE TARGET GROUP_ID RUNNER_ID` | Account | Yes | Yes | Yes | Unit, UI |
| Groups | Repository access of a selected-repositories group | CLI only | `ghrunner groups allow-repo\|deny-repo ORG GROUP_ID OWNER/REPO` | Account | Yes | Yes | Yes | Unit |
| Reconfigure | Every setting but the name: folders, Docker (none, rootless, rootful), profile, outbound limit, user, work folder, start at boot, labels, group, variables and limits change in place; what is no longer asked for is undone as removal undoes it; repository or organization, one-job mode, automatic updates and leaving just-in-time mode register the runner again, last, and a refusal by GitHub keeps the old registration | Runners › runner › Settings; a review before anything but a restart | `ghrunner runner reconfigure NAME [--url U] [--profile P] [--docker=BOOL] [--docker-rootful=BOOL] [--create-user U\|--existing-user U] [--workspace F] [--ephemeral=BOOL] [--disable-update=BOOL] [--jit=BOOL] [--registration-token-stdin] [--read P] [--write P] [--no-folders] [--start-at-boot=BOOL] [--outbound any\|web\|sites:…] [--labels L] [--group G] [--env N=V] [--no-env] [--cpus N] [--memory MB] [--dry-run]` | OS authorization; account for labels and group; account or token to register again | Yes | Yes | Yes | Unit (every combination of profile, Docker, mode and work folder into every other, refusals, a refused registration); Playwright with a mocked backend |
| Edit a user | Profile, Docker access and outbound limit of every runner of a user together | Runners › Users on this computer › Actions › Edit access… | `ghrunner runner edit-user USER [--profile P] [--docker=BOOL] [--docker-rootful=BOOL] [--outbound O] [--dry-run] --yes` | OS authorization; administrators or the `admin` role | Yes | Yes | Yes | Unit; Playwright with a mocked backend |
| Jobs at the same time | One runner takes one job at a time; 1 to 16 jobs by adding or removing copies (`NAME-2`, `NAME-3`…) with the same settings, each with its own workspace; the runner itself becomes `NAME-1` unless you keep its name | Runners › runner › Settings › *Jobs at the same time*: number, review, with an account or pasted tokens; a busy copy is not removed unless forced | `ghrunner runner scale NAME JOBS [--keep-name] [--force]` or a fleet file | Same as add and remove | Yes | Yes | Yes | Unit (plan, a user per copy); Playwright (add, rename, remove, force, limits) |
| Rename | A new name here and on GitHub: registered again, the old registration removed; files, workspace, user, access and toolchains stay; a rename that stops partway is finished by setup | Runners → Actions → Rename…; Runner page › Settings › Rename… | `ghrunner runner rename NAME NEW [--force]` | Account, or a registration and a removal token | Yes | Yes | Yes | Unit, Playwright |
| Clone | New runner with a managed runner's settings, its own workspace and (for a dedicated user) its own user | Runners › runner › Settings › *Clone*: name, optional user, review; with no account chosen the review asks for a registration token (used once, not saved); a JIT source needs an account | `ghrunner runner clone SOURCE --name NEW [--user U] [--registration-token-stdin] [--dry-run]` | Same as add | Yes | Yes | Yes | Unit; Playwright (token and user sent, Apply disabled without a token) |
| Adopt | Take over a runner set up by hand: keeps its registration, labels and history; moves .runner/.credentials into a managed install for a restricted user; removes the svc.sh/config.cmd service; deletes the old registration files | Health and backup › Adopt a runner: folder, existing user, profile, rootless Docker, review; with an account it reads labels and the busy state (without one it runs offline and says so); a busy runner needs *Cancel the running job and adopt now* | `ghrunner runner adopt FOLDER [--user U] [--profile P] [--docker] [--offline] [--force] [--dry-run]` | OS authorization; account for labels and busy check (optional) | systemd unit | LaunchAgent of the folder owner | SCM service (the runner key is machine-scope DPAPI, so it survives the change of service account) | Unit (no re-registration, work folder repointed, old files removed, links refused); live on Ubuntu, macOS 26 and Windows Server 2025 (recovery jobs; on Windows configured by the administrator, then run by the restricted service account) |
| Updates | Upstream automatic runner updates (default) | On unless *Turn off automatic updates* | default; `--disable-update` | — | Yes | Yes | Yes (1) | Live (installed 2.338.2, GitHub reports version) |
| JIT | A managed install with no standing registration; the supervisor registers a single-use runner per job (generate-jitconfig), places it in the install, starts the sandboxed service, waits until GitHub removes it after the job; interrupt stops the service and removes an unused registration | Runner page › Settings › Serve just-in-time jobs, while the app runs | `ghrunner runner add --jit ...`, `ghrunner runner jit NAME [--jobs N]` | Account (Administration or organization self-hosted runners write); one OS authorization per run | Yes | Yes | Yes | Unit (fresh registration per job, unexpected files refused, cancel cleanup); Live (one job on every acceptance host) |
| Updates | Manager-controlled version: install a chosen or the latest official version beside the current one, switch while stopped (busy guard), keep the replaced version, roll back | Update runner… on an outdated runner; Runner page › Settings › Change runner version…, Roll back to … | `ghrunner runner update NAME [--version V\|latest] [--force] [--dry-run]`, `ghrunner runner rollback NAME` | OS authorization; none for the release lookup | Yes | Yes | Yes (1) | Unit (swap, rollback, busy refusal, registration kept), UI; live on Ubuntu (recovery job) and on all six desktop platforms (Desktop click-through) |
| Repair | Reinstall service, reapply user, folder, Docker, login and outbound settings, recheck; never restarts other runners | Runner actions → Repair; *Finish setup* for unfinished runners | `ghrunner runner repair NAME [--dry-run] [--force]` | OS authorization | Yes | Yes | Yes (1) | Live (deleted unit and stripped ACL restored), Live R (peer job unaffected); live on macOS 26 and Windows Server 2025 (deleted launchd daemon or SCM service restored, recovery jobs) |
| Job variables | Up to 50 variables for every job, such as a proxy, which the runner itself also uses; kept in plain text in the runner's `.env`; names the runner sets itself are refused | Add runner › *Folders, Docker, network and limits*; Runners › runner › Settings | `--env NAME=VALUE` on `runner add` and `runner reconfigure` | OS authorization | Yes | Yes | Yes | Unit, Playwright |
| Limits | Most processors and memory for the runner's service and its jobs together, and containers of rootless Docker; those of the computer's own Docker run outside it | Same places | `--cpus N`, `--memory MB` | OS authorization | systemd `CPUQuota`, `MemoryMax` | No | Yes: a job object, set again at each start | Unit, Playwright |
| Register again | A runner GitHub deleted registers again under its name; files, workspace, user, access and settings stay | *Not on GitHub* status → Register again…; Runner page › Settings | `ghrunner runner register NAME [--force] [--dry-run]` | Account or registration token | Yes | Yes | Yes | Unit, Playwright |
| Clean work folder | Deletes checkouts, downloaded actions and temporary files; keeps the tool cache; refuses a folder that existed before setup | Runner actions → Clean work folder…; Runners › select › More | `ghrunner runner clean NAME [--wait\|--force] [--dry-run]`, `bulk clean` | OS authorization | Yes | Yes | Yes | Unit, Playwright |
| Scheduled cleaning | Cleans a work folder every so many days, also when nobody is signed in; waits while a job runs; the system starts a copy of the program that only administrators can change, every hour | Runner page › Settings › Scheduled cleaning | `ghrunner runner clean-schedule NAME DAYS` | OS authorization | systemd timer | launchd daemon | Scheduled task | Unit, Playwright |
| Follow the waiting jobs | Adds copies while jobs wait for the runner's labels and removes idle ones, between a least and a most number, while the app or the command runs | Runner page › Settings › Follow the waiting jobs | `ghrunner runner autoscale NAME [--min N] [--max N] [--idle MINUTES]` | Account; one OS authorization per run | Yes | Yes | Yes | Unit, Playwright |
| Jobs | Wait: stop, restart, repair, update, rollback, reconfigure and clean can start when the running job finishes, with the authorization given at once | *If a job is running* in each dialog | `--wait` | — | Yes | Yes | Yes | Unit, Playwright |
| Notifications | This computer's runners are checked every minute while the app runs, also with its window closed: problems in the tray menu, one notification for each new one; start at sign-in | Health and backup › Health › *While the window is closed* | `ghrunner monitor --watch N` | None | Yes | Yes | Yes | Unit (what is told, and when), Playwright (settings) |
| Jobs | Busy guard: repair, stop, restart and removal refuse while a job runs or when it can't be told; force is explicit | Confirmation dialog | exit 1 without `--wait` or `--force`; `--dry-run` shows *Running job* | — | Yes | Yes | Yes (1) | Live R, Unit, UI |
| Removal | Stop; Don't start at boot; Remove local; Unregister; delete work folder; delete user, as separate choices; only what setup created is deleted; a user or grant another runner still uses is kept; forced removal cancels a job, goes on past failed steps and lists what stays, also for a damaged record; several at once | Runners → Actions → Stop, Remove…; Runner page › Settings › Don't start at boot; runner page → Settings → Remove from this computer… | `stop`, `disable`, `remove NAME [--unregister] [--delete-workspace] [--delete-user] [--force]`, `bulk remove` | Removal token or account for unregister | Yes | Yes | Yes (1) | Live (both credential paths), Unit, UI |
| Removal | Delete from GitHub when the computer is gone | GitHub runner details → Delete on GitHub | `ghrunner runner delete-remote SCOPE TARGET RUNNER_ID` | Account | Yes | Yes | Yes | Live, Unit, UI |
| Fleet plan/apply | A JSON or YAML fleet file (`fleet export` writes the current runners as one): a template (`defaults`) every runner starts from, per-runner overrides, optional `prune`; plan lists add, reconfigure, remove, unchanged and conflicts (what can't change, with the reason); apply refuses a plan with conflicts before changing anything, then runs each step on its own and reports each result | Tools and access › Fleet file; applying on this computer only | `ghrunner fleet plan\|apply FILE`, `ghrunner fleet export` | Account (tokens, labels, groups, unregistering); OS authorization per step | Yes | Yes | Yes | Unit (template merge, unknown fields refused, plan actions, conflict refusal); live on Ubuntu (operations job: export plans unchanged, prune removes exactly the dropped runner) |
| Bulk actions | Start, stop, restart, enable, disable, repair, clean or update several runners (or `--all`) under one authorization; each operation is checked against roles and ownership and audited on its own; one failure does not stop the rest | Runners › select, then the bar above the list; Update all | `ghrunner runner bulk ACTION NAME... \| --all [--dry-run]` | OS authorization once | Yes | Yes | Yes | Unit (per-operation authorization and audit, nested batches refused); live on Ubuntu (operations job: bulk stop and start); Playwright with a mocked backend |
| Preflight | Free space for runner files and workspace, a `noexec` workspace mount (Linux), HTTPS to every github.com host the runner needs, dependencies | Health and backup › Health | `ghrunner preflight --url URL [--workspace DIR]` | None | Yes | Yes | Yes (no mount check) | Unit (fake network); ran on macOS |
| Monitoring | Memory, load, disks, runner services, GitHub online/busy state; alerts for stopped services, low disk or memory, runners GitHub reports offline; JSON or CSV, `--watch`, `--fail-on-alert` for probes | Health and backup › Health | `ghrunner monitor [--github] [--format csv] [--watch N] [--fail-on-alert]` | None (GitHub state needs an account) | Yes | Yes | Yes (no load average) | Unit (alerts, memory readings); ran on macOS |
| Alerts | Tells once about each new problem of this computer and of the other computers chosen: a system notification, a webhook, e-mail | Health and backup › Health | None; `ghrunner monitor --watch N --fail-on-alert` in a script | Your SSH key for other computers | Yes | Yes | Yes | Unit (channels, bodies, secrets kept out of errors), UI |
| Usage | Processor and memory of a runner's processes, size of its folders | Runner page › Overview | `ghrunner runner usage NAME` | OS authorization | Yes | Yes | Yes | Unit, UI |
| Workflow runs | List runs by status, dispatch a `workflow_dispatch` workflow with inputs, cancel, re-run (all or failed jobs) | Workflow runs | `ghrunner workflow runs\|dispatch\|cancel\|rerun` | Account with Actions read/write | Yes | Yes | Yes | Unit (fake API; invalid names never reach GitHub); dispatch live on every acceptance host |
| Toolchains | Node.js, Python (actions/python-versions), Unit, Java (Temurin), .NET SDK from their publishers, verified against the publisher's SHA-256/SHA-512; one read-only shared copy, linked into each runner's tool cache (or a writable copy) as the runner user, with the `.complete` marker setup-* actions look for; proven by running the tool as the runner user; side-by-side versions, pins, update beside the current version, rollback, repair (re-download and verify), remove and purge; history | Tools and access › Tools for jobs | `ghrunner toolchain versions\|list\|install\|update\|pin\|remove\|rollback\|repair` | OS authorization (own runners; --all needs administrator or admin role) | Yes (Python: Ubuntu only) | Yes | Yes (junctions) | Unit (engine, extraction safety, attach scripts), catalogs against the real publishers, a real Node.js download run; Live (`setup-node` used the installed Node on every acceptance host) |
| Audit | Hash-chained trail of every helper change and refusal (who, when, what, result); verify detects edited, missing or reordered entries; export as JSON Lines | Tools and access › Audit trail | `ghrunner audit list\|verify\|export FILE` | OS authorization (administrators, admin or auditor role) | Yes | Yes | Yes | Unit (chain, tamper detection, refusals recorded) |
| State backup | Runner journals (settings, created resources), roles, saved folder permissions and recorded OS rights; encrypted and authenticated (Argon2id, AES-256-GCM), at most 8 MiB; every entry validated before anything is applied; restore only fills in missing journals for runners still installed whose owner is here; version 1 (checksummed) files still read | Health and backup › Backup › Back up / Restore runner state | `ghrunner backup runners FILE`, `ghrunner backup restore-runners FILE` | OS authorization (administrators, admin role) | Yes | Yes | Yes | Unit (round trip, wrong passphrase, tampering, null and invalid entries, version 1 migration, interrupted restore, restore then exact ACL cleanup, helper transport limit); Playwright (Desktop dialog) |
| Scheduled backup | The same encrypted backup every so many days into a chosen folder, keeping a chosen number of its own files; the passphrase stays in a file only administrators can read | Health and backup › Backup › Scheduled backup | `ghrunner backup schedule [FOLDER] [--every DAYS] [--keep N] [--off]` | OS authorization (administrators, admin role) | Yes | Yes | Yes | Unit, Playwright |
| Roles | admin, operator, auditor, viewer for OS users or groups, enforced by the helper; without a role people manage only their own runners; non-administrators get a sudo rule for the helper alone | Tools and access › Roles | `ghrunner access list\|grant\|revoke ROLE --user U\|--group G` | OS authorization | sudoers.d rule checked by visudo | sudoers.d rule | Administrators only | Unit (scoping, refusals), visudo syntax |
| Jobs | Recent jobs a runner ran in its repository, or in the 10 most recently changed repositories of its organization; up to 100 runs | Runner page › Jobs | `ghrunner runner jobs OWNER/REPO\|ORG NAME` | Account | Yes | Yes | Yes | Live, Unit |
| Other computers | Add by SSH address or import from `~/.ssh/config`, name, change the name or address, choose one or all; Runners and Health and backup then act on the chosen one | Computers | None: run `ghrunner` there through `ssh` | Your SSH key; root or `sudo` without a password to change runners | Yes | Yes | No | Unit, UI; add, control, repair and remove run by hand against an Ubuntu computer |
| Other computers | Install the app where it is missing (CLI or Desktop), or update one too old to answer, in the version used here, verified here and again there | Computers › Add computer or Check connection | None | Same | Ubuntu 24.04 and 26.04 | No | No | Unit, UI |
| Other computers | App version, available updates and runners of every computer; update the app and the runners there, one or all together | Computers › Update… or Update all… | `ghrunner update install` there | Same | Ubuntu | Yes | No | Unit, UI |

CLI commands print JSON on success. Exit codes: 0 success, 1 failure, 2 invalid
request (nothing changed), 3 setup or removal stopped partway (run the same
command again to continue). Non-interactive runs need `--yes`; without
`--url` in a terminal, `runner add` asks for each setting.

Commands that change runners, GitHub settings or roles have `--dry-run`
(`fleet apply` previews with `fleet plan`; `runner jit` serves jobs and has
none). Account, profile backup and application update commands do not. Commands that work out
a plan (runner add, clone, adopt, reconfigure, rename, scale, remove, update, control, bulk,
toolchains, `fleet plan`) show it, and `runner deps --dry-run` lists the
missing libraries; commands that send exactly what they are
given (groups, labels, delete-remote, workflow, access, restore-runners,
rotate-key) show the request and send nothing. Shell completion
(`ghrunner completion bash|zsh|fish|powershell`) completes commands, flags,
managed runner names and toolchain names.

Desktop and CLI differences: CSV and JSON output, exit codes, `--watch` and
`--fail-on-alert` for monitoring, `--dry-run` on commands that send exactly
what they are given, `doctor` and shell completion are CLI only, because they
serve scripts and terminals. Desktop shows the same reviews in its dialogs
before anything changes. Toolchains, fleet files, workflow runs, roles, the audit trail,
just-in-time runners, runner packages, group repository access and database
key tools are in the CLI and its manager only, to keep the Desktop to
everyday work. Every other operation above has a Desktop control at the path
given. Managing another computer over SSH is Desktop only; in a terminal, run
`ghrunner` there through `ssh`.

## Interactive CLI Manager

`ghrunner manager` is a menu-driven terminal interface for the same work. It
runs each CLI command in-process with the person's answers, so validation,
reviews, exit codes, the privileged helper and the audit trail are the CLI's.
It needs an interactive terminal (it also works over `ssh -t`), refuses to
run as root or as an elevated administrator, and asks for administrator
approval per change, as the CLI does. Numbers choose, `/text` searches a list,
`b` goes back, `q` quits; in a question Enter keeps the default, `:b` returns
to the previous step and `:c` cancels the task. Ctrl-C stops a running action
after its current step and otherwise leaves; Ctrl-D leaves. Tokens and
passphrases are read without echo after the review and go to the command on
standard input, never as arguments. Every change shows the command's
`--dry-run` review first (or, for commands without one, the command line) and
needs a *y*; a review that reports a running job asks separately before adding
`--force`. Scripts keep using the plain commands; nothing about their flags,
JSON or exit codes changed.

| Area | Desktop | CLI Manager | CLI |
| --- | --- | --- | --- |
| Account for the session | The account chosen in the top bar | Accounts › an account › *Use for this session* (the default or only account is chosen at start) | `--account ID` |
| Connect accounts | Accounts | Accounts › *Add a personal access token*, *Connect a GitHub CLI session*, *Add a GitHub App installation* | `account add`, `account connect-gh`, `account app-installations`, `account add-app` |
| Manage accounts | Accounts | Accounts › an account › Make it the default, Verify, Check access, Rename, Replace its token or App key, Remove | `account default\|verify\|check-access\|rename\|rotate\|rotate-app-key\|remove` |
| Account settings backup | Accounts | Accounts › *Back up or restore account settings* | `backup create\|restore\|rotate-key` |
| Add a runner | Runners → Add runner, or Runners on GitHub → Add runner | Home or Runners on this computer › *Add a runner*; Runners on GitHub › *Add a runner here*: credential (saved account or token pasted after the review), target (my repositories or organizations, or a URL), name, labels, group, just-in-time, boot, ephemeral, auto-update, new or existing user, profile, work folder, extra folders, Docker, outbound filter, review | `runner add` |
| Local runners | Runners (runner table) | Runners on this computer: each with scope, target, running or stopped, boot policy, GitHub online/busy (with an account) and problems | `runner list [--github]` |
| Another computer's runners | The bar at the top: a computer, or *All computers* | – | `ssh ADDRESS ghrunner …` |
| Control | Runner actions; start at boot in Runner page › Settings | Runner › Start, Stop, Restart, Start at boot, Don't start at boot | `runner start\|stop\|restart\|enable\|disable` |
| Repair, finish setup | Runner actions → Repair; *Finish setup* | Runner › Repair, or Finish setup for an unfinished runner | `runner repair`; `runner add` again |
| Version | Update runner… on an outdated runner; Runner page › Settings › Change runner version…, Roll back to … | Runner › Change runner version, Roll back version | `runner update`, `runner rollback` |
| Reconfigure | Runners › runner › Settings | Runner › Reconfigure: repository, labels, group, how it takes jobs, automatic updates, work folder, boot, profile, Docker, outbound, extra folders, variables, limits | `runner reconfigure` |
| Edit a user | Runners › Users on this computer › Actions | Runner › Edit user access: profile, Docker, outbound | `runner edit-user` |
| Register again, clean | Runner page; Runner actions → Clean work folder… | Runner › *Register again*, *Clean work folder* | `runner register`, `runner clean`, `runner clean-schedule` |
| Clone, adopt | Runners › runner › Settings › *Clone*; Health and backup › Adopt a runner | Runner › Clone (account or token, optional user); Runners on this computer › *Adopt a runner folder* (user, profile, Docker; offline without an account) | `runner clone`, `runner adopt` |
| Rename, jobs at the same time | Runners → Actions → Rename…; Runners › runner › Settings | Runner › *Rename*, *Jobs at the same time* | `runner rename`, `runner scale` |
| Just-in-time jobs | Runner page › Settings › *Serve just-in-time jobs* | Runner › *Serve just-in-time jobs* | `runner jit` |
| Logs, jobs, labels | Runner page › Logs, Jobs; Runner actions → Edit labels | Runner › Logs, Recent jobs, Edit labels | `runner logs`, `runner jobs`, `runner labels` |
| Remove from this computer | Runners → Actions → Remove (*Also remove it from GitHub*) | Runner › *Remove from this computer*: asks whether to unregister (removal token after the review when there is no account) and whether to delete the work folder and user setup created; offers to force it after a failure | `runner remove [--unregister] [--delete-workspace] [--delete-user] [--force]`, `runner bulk remove` |
| Runners on GitHub | Runners on GitHub | Runners on GitHub: repository or organization, from my list or typed; each runner's OS, online/offline, busy | `runners SCOPE TARGET`, `repos`, `orgs` |
| GitHub runner actions | GitHub runner details → Move to runner group, Delete on GitHub; labels: Edit labels on a runner of the chosen computer | Details, Recent jobs, Edit labels, Move to a runner group, Return to the default group, *Delete on GitHub* (unregister only; it names the runner, ID and target) | `runner inspect`, `runner jobs`, `runner labels`, `groups add-runner\|remove-runner`, `runner delete-remote` |
| Group permissions | CLI only | Runners on GitHub (organization) › *Runner groups and repository access* | `groups list\|allow-repo\|deny-repo` |
| Health | Health and backup › Health | Operations › Health, Preflight, *Check this installation* | `monitor [--github]`, `preflight`, `version`, `database check`, `doctor` |
| Runner libraries | Health and backup › Health › *Runner libraries* | Operations › *Runner libraries*: lists missing packages, installs after a *y* | `runner deps [--dry-run]` |
| Several runners | Runners › select, then the bar above the list; Update all | Operations › *Change several runners* | `runner bulk` |
| Toolchains | Tools and access › Tools for jobs | Operations › Toolchains: installed, versions, install, update, pin, roll back, repair, remove | `toolchain list\|versions\|install\|update\|pin\|rollback\|repair\|remove` |
| Fleet file | Tools and access › Fleet file | Operations › Fleet file: export, plan, apply | `fleet export\|plan\|apply` |
| Workflow runs | Workflow runs | Operations › Workflow runs: list, running, dispatch, cancel, re-run, re-run failed | `workflow runs\|dispatch\|cancel\|rerun` |
| Audit and roles | Tools and access › Audit trail, Roles | Operations › Audit trail and roles | `audit list\|verify\|export`, `access list\|grant\|revoke` |
| Runner state backup | Health and backup › Backup › Back up / Restore runner state | Operations › Runner state backup | `backup runners\|restore-runners\|schedule` |
| Runner packages | CLI only | Operations › Runner packages | `runner package download\|stage` |
| Language | *Language* at the top of the window: English, Bangla in Latin letters | – (English) | – (English) |
| Application updates | Application updates | Operations › Application updates: check, preferences, channel and interval, download, verify, install | `update check\|preferences\|preferences set\|download\|verify\|install` |

CLI only, by design: `completion` (shell scripts), `helper` (started by the
CLI itself), `setup` (a printed guide; the manager's Accounts menu does the
work), CSV output, `--watch` and `--fail-on-alert`. A test
(`crates/cli/src/manager`) fails when a new command is neither in the
manager nor on this list. Evidence: unit tests with a scripted terminal and a
fake command runner (review before change, tokens after the review and only on
standard input, consent before `--force`, back, cancel, search, end of input);
the live acceptance job *Interactive CLI Manager* (up to 0.1.1-beta.2) drove the
real binary in a pseudo-terminal on a disposable Ubuntu host: added a runner with
the saved account, ran a job, stopped and started it, ran another job, removed it
with unregister, then checked that it refuses scripts and root and leaves on
Ctrl-C and Ctrl-D.

## Unsupported or limited

1. **Windows host setup** passes the Windows CI account test (create a local
   account, grant and restore folder access, effective-access checks, run as
   the account, load and unload its profile) and live acceptance on Windows
   Server 2025 and Windows 11 ARM64 (setup, isolated job, busy guard,
   lifecycle, toolchain, organization and JIT runners, removal); live
   recovery and privilege checks run on Linux only. How Windows differs: the runner account is a local account with
   a random password nobody is told, replaced whenever the manager acts as it
   and handed straight to the service; console, Remote Desktop, network and
   batch sign-in are denied through LSA rights, and the account gets
   `SeServiceLogonRight`. An existing account is accepted only when every
   sign-in is already denied, so a person's password is never replaced. The
   service is a Windows service running the runner's `RunnerService.exe`. Folder
   access is an inheritable NTFS entry for the account on the folder; only the
   account's own explicit entries are recorded and restored. Traverse access
   needs no change (Windows lets every account pass through folders). The
   outbound limit is a set of Windows Firewall block rules for the account's
   SID, effective while a firewall profile is on. `SeServiceLogonRight` is
   recorded when the manager adds it and revoked when the last runner using
   the account is removed; a right the account already had stays. UAC authorizes
   the helper, which talks to the app over a named pipe that only the app's
   account and elevated administrators can open and accepts only the process UAC
   started.
2. **JIT runners.** A JIT configuration is a one-time secret, so the
   supervisor (`ghrunner runner jit`) registers a fresh single-use runner for
   each job, places it in the managed install and starts the service; after
   the job GitHub removes the registration. Nothing reusable stays on disk.
   Ephemeral runners give the one-job behavior with a regular registration.
3. **Docker on macOS and Windows.** GitHub runs container jobs, service
   containers and container actions on Linux runners only. On Windows, steps can
   call `docker` when the runner user is in the `docker-users` group; Docker
   Desktop answers only while the person who uses it is signed in. On macOS
   Docker Desktop's socket belongs to the signed-in user and can't be shared
   with a separate runner account.
4. **Adopting existing installations.** The manager moves the registration
   into a managed install for a restricted user, removes the hand-made service
   and old registration files, and from then on undoes only what it created.
   Runners it has not adopted keep working untouched. Live on Ubuntu, macOS 26
   and Windows Server 2025; on Windows the runner's key is machine-scope DPAPI,
   so a runner configured by an administrator keeps its registration under the
   restricted service account without registering again.
5. **Runner versions.** The pinned version is verified against a digest
   compiled into this app; any other version against the SHA-256 that
   actions/runner publishes in its release notes, read from GitHub over HTTPS,
   so trust for those rests on GitHub's release page. Only `bin` and
   `externals` are switched; the registration, `_diag` and `_work` stay. One
   earlier version is kept for rollback. With GitHub's automatic updates on, the
   runner may update itself again later; turn them off at setup to pin a
   version. GitHub stops sending jobs to runners more than 30 days behind.
6. **Restricted profile on macOS.** What macOS enforces for the runner user:
   a hidden account that is not an administrator, with no login shell
   (`/usr/bin/false`) and no usable password (`*`); SSH and SFTP refused by
   sshd's `DenyGroups` (checked live with `sshd -T` and a real key); no sudo;
   a LaunchDaemon with `UserName`, so the service starts without a login
   session; folder access only through the ACL entries the manager adds and
   removes. What it cannot enforce: launchd has no equivalent of the systemd
   sandbox (read-only system, private `/tmp`, hidden homes), and macOS has no
   per-user outbound filter, so a job can read whatever file modes let any
   local user read and reach any network destination. *Access and security*
   shows those two as not available. Where that boundary matters, use an
   isolated deployment instead: a dedicated macOS virtual machine or Mac per
   runner, ideally with single-use JIT runners (`ghrunner runner jit`), so a
   job never shares a host with people's files. Native macOS acceptance
   passes on Apple Silicon and Intel.
7. **ACL conflict check on macOS** inspects the granted folder itself, not
   every file below it.
8. **Outbound limit is by port, not host.** Anything reachable on ports 80 and
   443 stays reachable. Rootless Docker containers reach the network through
   the runner user's own slirp4netns process, so the limit applies to them
   too (tested live: HTTPS works and SSH is refused from inside a rootless
   container). They run outside the service sandbox.
