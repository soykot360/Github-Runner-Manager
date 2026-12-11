# 7. Remove and uninstall

[User guide](README.md) › Remove and uninstall

## Pause a runner instead

To stop a runner for a while, don't remove it: **Stop** it, or turn off
**start at boot** ([operate](4-operate.md#start-stop-and-restart)). It keeps
its registration and settings.

## Remove a runner

Removal stops and uninstalls the service, revokes the folder and Docker
access setup gave it, and deletes the runner's files. Three more choices are
separate, and each only deletes what setup created:

| Choice | Desktop | CLI flag |
| --- | --- | --- |
| Also remove it from GitHub | **Also remove it from GitHub** (with an account) | `--unregister` |
| Delete the work folder and its contents | **Delete the work folder** | `--delete-workspace` |
| Delete the runner user | **Delete the user ghr-NAME** | `--delete-user` |

A user shared with another runner is kept until the last of its runners is
removed.

**Desktop:** the runner's **Actions → Remove…**, pick the choices, then
**Remove runner**.

![Remove a runner: what it removes, and the extra choices](images/remove-runner.png)

**CLI:**

```sh
ghrunner runner remove NAME --unregister --delete-workspace --delete-user --dry-run   # what goes and what stays
ghrunner runner remove NAME --unregister --delete-workspace --delete-user --yes
```

Without a saved account, unregister with a one-hour **removal token** from the
target's runner settings page on GitHub (or from `gh`):

```sh
gh api -X POST repos/OWNER/REPO/actions/runners/remove-token --jq .token |
  ghrunner runner remove NAME --unregister --removal-token-stdin --yes
```

For an organization use `orgs/ORG/actions/runners/remove-token`. Removal
refuses while a job is running unless you confirm (Desktop) or pass
`--force`, which cancels the job. If it stops partway, run the same command
again.

## Remove a runner whose computer is gone

The runner stays on GitHub as **Offline**. Delete it there: **Runners on
GitHub**, select it, **Delete on GitHub…**, or:

```sh
ghrunner runners repo OWNER/REPO                       # find its ID
ghrunner runner delete-remote repo OWNER/REPO RUNNER_ID
```

You can also delete it on GitHub's **Settings → Actions → Runners** page.

## Remove a saved account

**Accounts → Actions → Remove**, or `ghrunner account remove ID`. This
deletes the account and its secret from this computer only. Revoke the token
on GitHub (**Settings → Developer settings → Personal access tokens**) when
it should stop working everywhere.

## Uninstall the app

Uninstalling the app does **not** remove runners: their services keep
running. Remove the runners first if you want them gone.

| Computer | Uninstall |
| --- | --- |
| Ubuntu | `sudo apt remove ghrunner-desktop ghrunner-cli` |
| Fedora | `sudo dnf remove ghrunner-desktop ghrunner-cli` |
| macOS | Drag **GitHub Runner Manager** from **Applications** to the Bin; `sudo rm /usr/local/bin/ghrunner` |
| Windows | **Settings → Apps → Installed apps → GitHub Runner Manager → Uninstall** |

Your saved accounts and their secrets stay, so a reinstall finds them. To
remove them too, remove each account first (above), then delete the
accounts folder listed in [where things are kept](README.md#where-things-are-kept).

After the last runner is removed, `/opt/github-runner-manager` (Windows:
`C:\ProgramData\github-runner-manager`) holds only records and the audit
trail. Export the trail first if you need it
(`ghrunner audit export trail.jsonl`), then delete the folder as an
administrator.
