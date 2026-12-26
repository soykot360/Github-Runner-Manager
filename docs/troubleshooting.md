# Troubleshooting

For a step-by-step checkup and the most common problems, see
[health check and diagnostics](guide/5-diagnostics.md) in the user guide.

Start with `ghrunner doctor` (tools this computer has) and `ghrunner monitor`
(services, disk, memory and alerts; add `--github` for GitHub's view). Every
command that changes something reports what it did; exit code 2 means the
request was refused before anything changed, 3 means setup or removal stopped
partway.

| Symptom | Cause | What to do |
| --- | --- | --- |
| `administrator authorization` error, or the helper refuses to start | The helper runs only from an executable that root (or SYSTEM) owns and nobody else can write, in folders with the same protection | Use the installed package (`/usr/bin`, `/Applications`, `%LOCALAPPDATA%\Programs`), not a copy in your home folder or `go install` output |
| Setup stopped with exit code 3 | A step failed; the journal kept every finished step | Fix the cause shown, then run the same command again: it resumes at the failed step. A different request for the same name is refused until the runner is removed |
| `belongs to another user` | Only the person who set up a runner, an administrator, or someone with a role may change it | An administrator grants a role: `ghrunner access grant operator --user NAME` |
| A runner shows "Its status on GitHub is unknown", or `HTTP 404: resource is missing or hidden from this credential` | The account isn't an admin of that repository or organization, or it was renamed or deleted; the runner itself keeps working. Usual for one added with a registration token | Nothing, if you don't need its GitHub status here. Otherwise choose an account with admin access in the top bar, or give the token access to it (repository: Administration; organization: Self-hosted runners) |
| Account commands fail on Linux | The Secret Service collection is locked or missing | Unlock the login keyring in your session; on a server, use registration tokens or [run a keyring](guide/1-install.md#linux-the-account-vault) |
| `database check` fails or the key is missing | The vault entry for the database key was removed, or a key rotation was interrupted | An interrupted rotation finishes the next time the database opens. If the key is gone, restore a profile backup (`ghrunner backup restore`) and reconnect accounts |
| Runner runs here but GitHub shows it offline | Network or proxy, an expired registration, or the service cannot reach every GitHub host | `ghrunner preflight --url URL` checks each host; `ghrunner runner logs NAME` shows diagnostics with secrets removed; `ghrunner runner repair NAME` re-applies setup |
| `a job is running` when stopping, updating or removing | The runner is busy; the change would cancel the job | Wait, or pass `--force` (Desktop asks first) to cancel the job |
| `setup-node`, `setup-python` and others still download | The version was not installed for this runner, or the pin excludes it | `ghrunner toolchain list` shows what each runner has; install it with `ghrunner toolchain install TOOL VERSION --runner NAME` |
| `ghrunner audit verify` reports a break | An entry was changed, removed or the trail was truncated | Treat it as tampering: export the trail (`ghrunner audit export`), keep the host for investigation, and compare with your backups |
| Fleet apply refuses with a conflict | The file changes settings that need a new setup (user, workspace, profile, registration) | Remove the runner first, or clone it under a new name with the new settings |
| Windows: `prepare a private desktop` fails during setup | The helper could not create the private window station a runner script runs on (it must run elevated, in a signed-in session) | Run the command again from an administrator prompt; if it persists, report it with `ghrunner runner logs NAME` |
| macOS blocks the first launch | The app is ad-hoc signed and not notarized | Verify the download, then use **Open Anyway** in **System Settings → Privacy & Security** |
| Fedora: updates report `unsupported_platform` | The in-app updater installs DEB, DMG and Windows packages only | Install the newer RPMs with `dnf` |
| Linux: `--docker` fails with `apparmor_restrict_unprivileged_userns` | Ubuntu 23.10+ lets only profiled programs create user namespaces; Ubuntu 24.04+ ships a profile for `rootlesskit`, and the app adds `/etc/apparmor.d/github-runner-manager-rootlesskit` only when none exists (two profiles for one program conflict and the kernel then denies it) | Install `docker-ce-rootless-extras` from Docker's apt repository and run the setup again; a profile left by an earlier build is removed |
| Fedora: setup asks for `libssl.so.3` | Fedora 45 ships OpenSSL 4; the runner's .NET loads OpenSSL 3 | `sudo dnf install openssl3-libs` (the RPMs recommend it) |
| Windows: the runner service runs but GitHub never shows it online | The service's event log source is missing, so its non-administrator account cannot start the listener | Run `ghrunner runner repair NAME`: setup registers the `ActionsRunnerService` source |
| Linux: rootless Docker fails with `XDG_RUNTIME_DIR needs to be set` or `daemon.json: permission denied` | `/etc/environment` sets `XDG_*` folders of another user, and systemd passes them to every user's services | Run `ghrunner runner repair NAME`: setup pins the runner's Docker service to its own folders with a drop-in in `~/.config/systemd/user/docker.service.d/` |
| macOS: `verify` says the runner can list your home folder | Your home folder is open to every user; macOS creates it private (750) | `chmod o-rx ~`, then `ghrunner runner repair NAME` |
| `runner download request failed` | The connection to GitHub's release download dropped three times in a row | Check the network or proxy (`ghrunner preflight --url URL`), then run the same command again: setup resumes at the download |
| Windows: removing the runner's user failed with `being used by another process` (builds before this fix) | Windows keeps a service account's profile loaded after its service stops; removal now unloads it first | Update, then run the same `runner remove` again: it resumes at the user step |
| Windows: jobs do not find toolchains the manager installed | A machine-wide `RUNNER_TOOL_CACHE` (GitHub's own images set one) points the runner elsewhere; Windows services inherit it | Run `ghrunner runner repair NAME`: setup names the runner's own tool cache in its `.env` |
| Ubuntu 26.04: `verify` says the runner cannot read a `--read` or `--write` folder it can use (builds before this fix) | Ubuntu's Rust `/bin/test` ignores ACLs, so the check was wrong, not the grant | Update, then run the same command again |
| Another computer: `is not a known SSH host yet`, `refused the SSH sign-in`, `does not have GitHub Runner Manager`, `is too old` or `needs administrator rights` | The Desktop uses your own `ssh` and the app installed there | See the [messages for other computers](guide/4-operate.md#other-computers) |
| Helper version mismatch | The CLI and Desktop come from different releases | Update both packages to the same release |
