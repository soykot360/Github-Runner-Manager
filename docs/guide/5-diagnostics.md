# 5. Health check and diagnostics

[User guide](README.md) › Health check and diagnostics

## Checkup

Run these in order on each computer with runners. Each line says what a
healthy result looks like.

| # | Check | Healthy result | If not |
| --- | --- | --- | --- |
| 1 | `ghrunner version` | The version you expect | [Update](6-maintain.md#app-updates) |
| 2 | `ghrunner update check` | `"status": "up_to_date"` | `ghrunner update install` |
| 3 | `ghrunner doctor` | `"systemctl": true` on Linux (`"launchctl"` on macOS, `"sc.exe"` on Windows); `"git": true`; `"docker": true` if jobs use Docker | Install the missing tool |
| 4 | `ghrunner monitor` | `"alerts": []` | Read each alert; see the table below |
| 5 | `ghrunner runner list` | Every runner has `"installed": true, "running": true` | `ghrunner runner start NAME`, then `ghrunner runner logs NAME` |
| 6 | `ghrunner preflight --url URL` | Every check `"ok": true` | Its `detail` says what is missing |
| 7 | `ghrunner audit verify` | `"ok": true`. Note the `head` hash somewhere else: a later `head` that does not continue it means the trail was rewritten | Treat a break as tampering; see below |
| 8 | `ghrunner account verify` (computers with a saved account) | Who the account acts as | `ghrunner account rotate ID` with a new token |
| 9 | `ghrunner database check` (computers with a saved account) | `"integrity": "ok"` | See [troubleshooting](../troubleshooting.md) |

`ghrunner monitor --format csv` prints one easy-to-read line per runner:

```text
time,runner,target,service_running,github_status,busy,problem
2026-12-11T15:47:22Z,build-01,https://github.com/OWNER/REPO,true,online,false,
```

Add `--github` (with a saved account) to fill in `github_status` and `busy`.

**Desktop:** **Health and backup → Health** shows the chosen computer (memory, load, disks,
alerts) with **Refresh**, **Preflight** with **Run preflight**, and **Runner
libraries** with **Check runner libraries**. **Accounts** has, per account, **Verify
identity**. **About → Check for updates** checks the
version.

![Health and backup → Health](images/operations.png)

## Notifications

The Desktop checks this computer's runners every minute, also while its window is
closed. Its icon in the menu bar or notification area shows whether there is a
problem, and it notifies you once when a runner stops, when disk space or memory
runs low, or when a runner has another problem. Stopping a runner in the app
yourself doesn't count. Under **Health and backup → Health → While the window is
closed** you can turn notifications off and choose **Start the app when I sign in**.
On macOS its window then opens too. Choosing a notification opens the window, except on
Windows: use the icon there.

**Also watch NAME** there adds a computer from **Computers**: it is asked over SSH every five
minutes, and one that doesn't answer twice in a row is a problem of its own.

**Alerts elsewhere** sends the same problems, each once, while the app runs:

- **Webhook**: an `https://` address from Slack, Microsoft Teams, Discord or any service that
  takes a JSON message with `text`, `computer`, `problem` and `detail`.
- **E-mail**: your mail server with port 465, or 587 with STARTTLS. The connection is always
  encrypted.

Both are kept in the operating system vault and not shown again; **Send a test message** tries
them. Turning notifications off here doesn't turn these off. A server without the Desktop can
use `monitor`:

## Watch it automatically

`monitor` raises an alert for a stopped runner service, low disk (under
5 GiB or 10%), low memory (under 5%), a runner GitHub reports offline (with
`--github`), and runner problems. `--fail-on-alert` turns it into a probe that
exits 1 on any alert:

```sh
ghrunner monitor --watch 60                  # repeat every minute in a terminal
ghrunner monitor --fail-on-alert >/dev/null || echo "runner alert on $(hostname)"
```

For example, a cron line that writes alerts to the system log every five
minutes:

```cron
*/5 * * * * ghrunner monitor --fail-on-alert >/dev/null || logger -t ghrunner "runner alert: run ghrunner monitor"
```

## What a healthy runner log looks like

`ghrunner runner logs NAME` (Desktop: **Logs**) shows the service log and the
runner's own diagnostics, with secrets removed. A runner that works shows:

```text
√ Connected to GitHub
Current runner version: '2.338.2'
Listening for Jobs
Running job: build
Job build completed with result: Succeeded
```

If the log ends before `Listening for Jobs`, the runner is not taking jobs:
look at the last lines for the reason.

## Symptoms and fixes

| Symptom | Check | Fix |
| --- | --- | --- |
| GitHub shows the runner **Offline** | `ghrunner runner list`: is it `"running"`? | If not: `ghrunner runner start NAME`. If it is: read `ghrunner runner logs NAME`, run `ghrunner preflight --url URL` for network or proxy problems, then `ghrunner runner repair NAME` |
| Jobs wait in the queue and never start | The job's `runs-on` labels; the runner's labels (`ghrunner runner list`) | A job needs a runner with **all** its labels: add the missing label (`ghrunner runner reconfigure NAME --labels …`) or fix `runs-on`. For an organization runner, the repository must be allowed to use its group (`ghrunner groups allow-repo ORG GROUP_ID OWNER/REPO`). A busy runner takes the next job when it is free |
| The runner is gone from GitHub but still installed here | Its registration was removed on GitHub | `ghrunner runner register NAME` (Desktop: **Register again…**) |
| A job can't read or write a folder outside its work folder | `ghrunner runner list`: the runner's folders | `ghrunner runner reconfigure NAME --read FOLDER` or `--write FOLDER` (this replaces the list: name every folder) |
| A download in a job fails with `403` and *is not one of the websites this runner may reach* | `journalctl -u io.github.soykot360.runner-websites` | Add the website: `ghrunner runner reconfigure NAME --outbound sites:…` (this replaces the list) |
| `docker: permission denied` or `Cannot connect to the Docker daemon` in a job | Docker is off for the runner | `ghrunner runner reconfigure NAME --docker` |
| `actions/setup-node` and similar download on every job | `ghrunner toolchain list` | `ghrunner toolchain install node 22 --runner NAME` ([toolchains](6-maintain.md#toolchains)) |
| `monitor` alerts low disk | `ghrunner monitor`: `disks` | `ghrunner runner clean NAME` (Desktop: **Clean work folder…**) deletes what jobs left ([more](4-operate.md#free-disk-space)) |
| Stop, update or removal says a job is running | `ghrunner runner stop NAME --dry-run` | Add `--wait` to go ahead when the job finishes, or `--force` to cancel it |
| Setup ended with exit code 3 | The message names the failed step | Fix it and run the same command again; a registration token may need renewing |
| `administrator authorization` is refused | Where the app is installed | Run the installed package, not a copy in your home folder ([install](1-install.md#where-to-install)) |
| The Desktop can't reach another computer | `ssh ADDRESS` in a terminal: does it sign in without asking anything? | See the [messages for other computers](4-operate.md#other-computers) |
| `belongs to another user` | Who set the runner up | Ask an administrator for a [role](6-maintain.md#roles) |
| Account commands fail on a Linux server | The vault | See [the account vault on servers](1-install.md#linux-the-account-vault) |
| `401` or `Bad credentials` from GitHub | `ghrunner account verify` | The token expired or was revoked: `ghrunner account rotate ID` |
| `404` or "not found" for a repository you can see on GitHub | `ghrunner account check-access repo OWNER REPO` | The token can't reach it: add the repository to a fine-grained token, approve the token for the organization, or authorize SSO |
| `ghrunner audit verify` reports a break | Something changed the audit trail | Treat it as tampering: `ghrunner audit export trail.jsonl`, keep the computer as it is for investigation, and compare with your [backups](6-maintain.md#backups) |

[Troubleshooting](../troubleshooting.md) lists more error messages, including
platform-specific ones.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Done |
| 1 | Failed (or, with `--fail-on-alert`, an alert; with `audit verify`, a changed trail) |
| 2 | Refused before anything changed: fix the request |
| 3 | Stopped partway: run the same command again to continue |

## Sharing diagnostics safely

`ghrunner runner logs` already removes secrets. When you ask someone for
help, share that output, `ghrunner doctor`, `ghrunner monitor` and the error
message. Never share the runner's `.credentials`, `.credentials_rsaparams`
or `.runner` files, its `.env`, your tokens or App keys.

Next: [maintain](6-maintain.md).
