# Desktop and CLI guide

Build the programs using the [installation prerequisites](../README.md).
Launch Desktop as your normal user. In **Accounts → Connect account**, use an
existing GitHub CLI session or a personal access token. The repository, organization and runner views use the
profile selected in the sidebar. Token permissions depend on the target scope.

In the CLI, use `ghrunner account add`, `ghrunner account list`, then
`ghrunner --account ID repos` or
`ghrunner --account ID runners repo OWNER/REPO`. Successful commands print JSON
where applicable and exit with code 0. An error is reported on standard error
with exit code 1. Run `ghrunner --help` or `ghrunner completion --help` for
command details and completion setup.

Select a runner by name in **Runners on GitHub** to open its GitHub details. The CLI
equivalent is `ghrunner --account ID runner inspect repo OWNER/REPO RUNNER_ID`.
Use the numeric ID from the runner list. The details show GitHub status,
activity, and label types. GitHub also supplies the runner version and whether
it is ephemeral when those fields are available. Organization scopes require a
token with access to the selected organization.

Use **Runner packages** to download or prepare the verified upstream archive.
The CLI equivalents are `ghrunner runner package download DIRECTORY` and
`ghrunner runner package stage DIRECTORY`.

## Interactive CLI Manager

`ghrunner manager` opens a keyboard-driven menu in the terminal for accounts,
adding runners, runners on this computer and on GitHub, and operations. It
works over `ssh -t`, never runs elevated (each change asks for administrator
approval itself) and shows the review before every change. Type a number to
choose, `/text` to search, `b` to go back and `q` to quit; in a question,
Enter keeps the default, `:b` goes back a step and `:c` cancels. See the
[capability matrix](runner-capabilities.md#interactive-cli-manager) for what
each menu runs.

## Set up a runner on this computer

The Desktop opens on **This computer → Runners**. Choose **Add runner**; with
no runners yet the page also offers **Add runner with a token** and **Connect
GitHub account**. The account every GitHub action uses is shown, and changed,
in the bar at the top of the window. The wizard asks for:

1. **Target and credential**: a saved account (the current account is
   preselected and its repositories and organizations are searchable), or a
   registration token you copy from the target's *New self-hosted runner* page.
   Enter a github.com repository or organization URL by hand. The page says
   which permission the account needs.
2. **Runner settings**: name, extra labels, runner group, ephemeral, automatic
   updates and start at boot.
3. **Operating-system user and work folder**: the profile, a new dedicated user
   (default) or an existing non-admin user, and the work folder. A new
   dedicated user with the restricted profile gets the default work folder
   (`.../work/<name>`) without being asked; choose the standard profile or an
   existing user, or pass `--workspace`, to pick another. The
   **restricted** profile is the default: the runner user cannot log in, use
   SSH or SFTP (inbound), or gain root through sudo; its service runs in a
   systemd sandbox; Docker is rootless. Runners that share a user share its
   access; removing one keeps the user until the last of them is removed.
4. **Folders, Docker and network**: extra folders with read or read/write
   access, Docker (off by default; rootful only with the **standard** profile,
   and administrator-equivalent), and the optional outbound port limit: only
   DNS, HTTP and HTTPS ports out, to any host. It is a port filter, not a
   destination allowlist, and it is separate from the inbound login denial.
5. **Review**: every change, including dependencies to install. Then your
   computer asks for administrator authorization and the progress view shows
   each step. Stop after any step and choose Retry later to continue.

Select a runner's name for its details: overview, access and security controls,
toolchains and lifecycle. Stop, Restart, Don't start at boot and Repair each
show what they change before they run, and need consent to cancel a running
job. Remove deletes the runner from this computer and, optionally, unregisters
it; **Delete on GitHub** (in **Runners on GitHub**) only unregisters a runner
whose computer is gone.

The CLI does the same:

```sh
ghrunner runner add --url https://github.com/OWNER/REPO --dry-run
ghrunner runner add --url https://github.com/OWNER/REPO --read /srv/data --docker --outbound web --yes
ghrunner runner add --url https://github.com/OWNER/REPO --profile standard --docker-rootful --yes
gh api -X POST repos/OWNER/REPO/actions/runners/registration-token --jq .token |
  ghrunner runner add --url https://github.com/OWNER/REPO --registration-token-stdin --yes
ghrunner runner list --github
ghrunner runner stop|start|restart|enable|disable|logs|repair NAME [--dry-run] [--force]
ghrunner runner remove NAME --unregister --delete-workspace --delete-user --yes
```

Without `--url` in a terminal, `runner add` asks for each setting and hides
the token as you type. Removal choices are separate: Stop and Don't start at
boot keep everything; Remove uninstalls the service and files and revokes the
access setup added; unregistering, deleting the work folder and deleting the
user are extra choices, and only things setup created are deleted. If the
computer is gone, delete the runner from GitHub in its details or with
`ghrunner runner delete-remote SCOPE TARGET RUNNER_ID`.

Runners can share one user with `--existing-user`. They then share its folder
access, Docker daemon and policies, so the settings must match; removal keeps
what another runner of that user still needs, and the last removal restores
the computer. Each runner's service sandbox still limits it to its own
folders. Repair, stop, restart and removal refuse while a job is running, or
when the app can't tell, unless you pass `--force`; `--dry-run` shows what
would happen, including whether a job is running.

See the [capability matrix](runner-capabilities.md) for every operation, the
GitHub permissions each needs, and what Windows and macOS support.

## Local administration and recovery

- Use `ghrunner database check` or **Check local database** to verify the
  encrypted database and its structure.
- Use **Back up profiles** or `ghrunner backup create profiles.grmbackup` to
  save encrypted metadata in an existing directory on a filesystem that
  supports hard links. Provide a unique passphrase through the masked prompt
  or redirect one line with `--passphrase-stdin`.
- Use **Restore profiles** or `ghrunner backup restore profiles.grmbackup` to
  import missing profiles. Restoration preserves existing identities and
  rejects conflicting vault entries. Reconnect an imported profile with
  **Rotate** or `ghrunner account rotate ID`. The token must belong to the
  original GitHub identity.
- Use **Rotate database key** or `ghrunner backup rotate-key` to re-encrypt
  the local account database with a new random key and replace the key in the
  OS vault. Tokens and existing backups are unaffected. An interrupted rotation
  finishes the next time the database opens.
- Use `ghrunner backup runners state.grmstate` (administrator), or **Back up
  runner state** under Operations › Audit and roles, to save what the manager
  knows about the runners on this computer: each runner's journal (settings,
  what setup created), the roles, the folder permissions setup replaced and
  the OS rights it added. The file is encrypted and authenticated with a
  passphrase (Argon2id and AES-256-GCM, as profile backups) and holds no
  registration credentials. `ghrunner backup restore-runners state.grmstate`
  checks every entry first and brings back only journals that are missing
  here, for runners still installed here whose owner is an account here, with
  the saved permissions they need, and the roles when none are set; it never
  replaces live state. A restore that stops partway is finished by running it
  again. Version 1 backups (`state.json`, checksummed, unencrypted) are still
  read without a passphrase; a runner whose saved permissions are no longer on
  this computer is skipped, because its removal could not undo its grants.
  A backup is at most 8 MiB, so anything that can be saved can be restored
  through the helper. Runner registrations are not in the backup: a runner lost
  with its computer is set up again.
- In the desktop app, **Operations** holds the same tools: health, alerts,
  bulk changes and preflight; reconfigure, clone, adopt and JIT runners;
  toolchains; fleet plan and apply; workflow runs; the audit trail and roles.
  Saving and restoring runner state is in the CLI only.
- Before setting up a runner, `ghrunner preflight --url URL` checks disk
  space, the workspace mount, HTTPS to the GitHub hosts the runner needs and
  missing dependencies.
- `ghrunner monitor` reports memory, load, disks, runner services and alerts.
  Add `--github` for online and busy state, `--format csv` for spreadsheets,
  `--watch 60` to repeat, and `--fail-on-alert` to use it as a health probe.
- `ghrunner runner bulk restart --all` (or a list of names) changes several
  runners after one authorization; each change is checked and recorded alone.
- Keep the runners of a computer in a fleet file and run `ghrunner fleet plan
  fleet.json` to see the difference, then `ghrunner fleet apply fleet.json`.
  `defaults` is a template every runner starts from; each entry overrides it.
  Changes that need a runner set up again are reported as conflicts, and apply
  changes nothing until they are resolved.
- `ghrunner workflow runs|dispatch|cancel|rerun` manages workflow runs with an
  account that has Actions access.
- On Linux, unlock the user's Secret Service collection before opening the
  application. The desktop and CLI use the same vault and local state.
- Treat staged runner working folders as ordinary files on the host. Protect
  them separately with OS access controls and disk encryption.

Use [Application updates](updates.md) to check, verify and install releases.

## First connection

Run `ghrunner setup` in a terminal for the guided CLI connection. It checks
the encrypted database first and can reuse the active GitHub.com CLI session.

After connecting, Desktop opens the repositories visible to the account. Select
a repository or organization in **Runners** to see its runners. Use **Enter
target manually** for a resource GitHub did not list for the selected account.
A repository URL must match that account's GitHub host. Use **Check access** for
permission diagnostics and **Set default** to reuse a profile across Desktop
launches. Disconnecting a profile removes only the app's local connection.

[Authentication and permissions](authentication.md) · [Package setup](installation.md)
