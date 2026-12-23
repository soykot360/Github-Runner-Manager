# 4. Operate runners

[User guide](README.md) › Operate runners

Everything here works on runners this app set up (or [adopted](3-add-runner.md#more-ways-to-add-runners)).
Changes ask for administrator approval. People who are not administrators
manage only the runners they set up, unless an administrator gives them a
[role](6-maintain.md#roles).

## See your runners

**Desktop:** **Runners** (under **This computer**) lists every runner with:

| Column | Shows |
| --- | --- |
| **Service** | **Running**, **Running a job**, **Stopped** or **Not installed**, and whether it starts at boot |
| **GitHub** | **Online**, **Busy** (running a job), **Offline** or **Not registered**, as GitHub reports it. Without a chosen account it says **Choose an account** |

A runner whose setup did not finish says **Setup did not finish. Retry or
remove it** under its name: run the same setup again, or remove it.

**CLI:**

```sh
ghrunner runner list                    # every runner: settings, setup steps and service state, as JSON
ghrunner runner list --github           # also GitHub's online and busy state (needs an account)
ghrunner monitor --format csv           # one line per runner: service running, GitHub status, busy, problem
```

The `service` part of each runner in `runner list` reads like
`{"installed": true, "running": true, "start_at_boot": true, "busy": false}`.

## Runner details

Select a runner's name (Desktop) to open its page. **Stop**, **Restart** and
**Edit labels** are at the top; the rest is in tabs:

| Tab or button | Shows |
| --- | --- |
| **Overview** | Target, service, GitHub status and ID, labels, runner version, persistent or ephemeral |
| **Access and security** | The runner user, folders it may use, Docker, the outbound limit, and each security control checked on this computer |
| **Toolchains** | Node.js, Python, Go, Java and .NET versions installed for it ([step 6](6-maintain.md#toolchains)) |
| **Recent jobs** | Jobs it ran recently in its repository |
| **Logs** | Recent service and runner logs, secrets removed; reading them needs administrator approval |
| **Settings** | Reconfigure in place, clone, and serve just-in-time jobs |
| **Lifecycle** | The last setup or repair, step by step; start at boot, repair, runner version, removal |

![Runner details: overview](images/runner-details.png)

![Runner details: access and security controls](images/runner-details-access.png)

CLI equivalents:

```sh
ghrunner runner logs NAME               # service log and the runner's own diagnostics (--lines 500 for more)
ghrunner runner jobs OWNER/REPO NAME    # recent jobs it ran (--runs 50 to scan more workflow runs)
ghrunner runner inspect repo OWNER/REPO RUNNER_ID   # GitHub's view; the ID is in `runner list --github`
```

## Start, stop and restart

Desktop: the runner's **Actions** menu.

![A runner's Actions menu](images/runners-menu.png)

| Desktop | CLI | What happens |
| --- | --- | --- |
| **Start…** | `ghrunner runner start NAME` | Starts the service; the runner goes online |
| **Stop…** | `ghrunner runner stop NAME` | Stops the service; GitHub shows it offline. Nothing is removed |
| **Restart…** | `ghrunner runner restart NAME` | Stop and start |
| **Don't start at boot…** / **Start at boot…** | `ghrunner runner disable NAME` / `ghrunner runner enable NAME` | Whether the service starts with the computer |

Each Desktop action shows what it changes before it runs.

**A running job is protected.** Stop, restart, repair, update and removal
refuse while the runner is running a job, or when the app can't tell. Wait
for the job, or confirm in the Desktop (or pass `--force` in the CLI) to
cancel the job. `--dry-run` shows whether a job is running without changing
anything:

```sh
ghrunner runner stop NAME --dry-run
```

![Stop: what it changes, and the running job](images/runner-stop.png)

## Labels

Labels decide which jobs a runner takes. The built-in labels
(`self-hosted`, OS, architecture) always stay.

```sh
ghrunner runner reconfigure NAME --labels linux-build,gpu    # replaces the custom labels
```

In the Desktop: **Edit labels** in the runner's menu or details. Both need a
saved account.

## Change settings in place

`reconfigure` changes only what you pass; the runner keeps its registration
and history.

```sh
ghrunner runner reconfigure NAME --dry-run                   # current and new settings
ghrunner runner reconfigure NAME --docker                    # add rootless Docker (--docker=false removes it)
ghrunner runner reconfigure NAME --read /srv/data --write /srv/out   # replaces the folder list
ghrunner runner reconfigure NAME --no-folders                # removes every extra folder
ghrunner runner reconfigure NAME --outbound web              # only DNS, HTTP and HTTPS out
ghrunner runner reconfigure NAME --start-at-boot=false
ghrunner runner reconfigure NAME --group builders            # organization runners
```

Desktop: open the runner, then **Settings → Reconfigure in place**.

The runner user, work folder, profile and registration can't change in place.
Make a new runner with them instead, then remove the old one:

```sh
ghrunner runner clone NAME --name NAME-2 --yes
```

## Change the runner version

GitHub's runner program updates itself unless you turned automatic updates
off. To choose the version yourself:

```sh
ghrunner runner update NAME --dry-run           # versions, verification and effects
ghrunner runner update NAME                     # the version this app pins
ghrunner runner update NAME --version latest    # or an exact version such as 2.338.2
ghrunner runner rollback NAME                   # back to the version the last update replaced
```

The new version is downloaded, checked against its published SHA-256, and
installed beside the current one; the service switches to it and the old one
is kept for rollback. On Linux, runners on the same computer share one copy
of each version.

Desktop: **Change runner version…** in the runner's menu.

## Repair

`repair` reinstalls the service and applies the runner's folder, Docker,
login and outbound settings again. Use it after someone changed them by hand,
after an OS upgrade, or when [diagnostics](5-diagnostics.md) point to it.

```sh
ghrunner runner repair NAME --dry-run
ghrunner runner repair NAME
```

Desktop: **Repair…** in the runner's menu.

## Several runners at once

```sh
ghrunner runner bulk restart --all --dry-run
ghrunner runner bulk restart --all              # start, stop, restart, enable, disable, repair or update
ghrunner runner bulk update build-01 build-02 --version latest
```

One administrator approval covers them all; each runner is changed and
recorded on its own, and one failure does not stop the others. Desktop:
select the runners in **Runners**, then choose an action from **Change selected**.

Next: [health check and diagnostics](5-diagnostics.md).
