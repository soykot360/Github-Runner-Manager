# CLI reference

<!-- Generated from the command tree by the test in crates/cli/src/tests.rs.
     Do not edit by hand: change the command, then run
     UPDATE_CLI_REFERENCE=1 cargo test -p ghrunner reference -->

Every `ghrunner` command with its arguments, flags and examples, exactly as
`ghrunner COMMAND --help` prints them. For step-by-step tasks, start with the
[user guide](README.md).

- Every command accepts `--account ID` to choose the saved account it uses on
  GitHub; without it the default account is used (`ghrunner account list`
  shows the IDs).
- Results are JSON on standard output. Errors go to standard error. Exit codes:
  0 done, 1 failed, 2 refused before anything changed, 3 stopped partway (run
  the same command again to continue).
- Flags that end in `-stdin` read a secret (token or passphrase) from a pipe;
  never put secrets on the command line.
- `/opt/github-runner-manager` is the runner data folder on Linux and macOS; on
  Windows it is `C:\ProgramData\github-runner-manager`.
- SCOPE is `repo` (TARGET `OWNER/REPO`) or `org` (TARGET `ORGANIZATION`).

- [`ghrunner access`](#ghrunner-access): Give OS users or groups a role for runners set up on this computer
  - [`ghrunner access grant`](#ghrunner-access-grant): Give a role to a user or group
  - [`ghrunner access list`](#ghrunner-access-list): Show granted roles
  - [`ghrunner access revoke`](#ghrunner-access-revoke): Take a role back
- [`ghrunner account`](#ghrunner-account): Manage local GitHub account profiles
  - [`ghrunner account add`](#ghrunner-account-add): Save a personal access token for github.com
  - [`ghrunner account add-app`](#ghrunner-account-add-app): Save a GitHub App installation as an account; it requests short-lived tokens itself
  - [`ghrunner account app-installations`](#ghrunner-account-app-installations): List where a GitHub App is installed, to choose one for add-app
  - [`ghrunner account check-access`](#ghrunner-account-check-access): Probe identity and read-only GitHub access without changing any runner
  - [`ghrunner account connect-gh`](#ghrunner-account-connect-gh): Connect a github.com GitHub CLI session without saving a token copy
  - [`ghrunner account default`](#ghrunner-account-default): Set the default account, or clear it when no ID is supplied
  - [`ghrunner account gh-sessions`](#ghrunner-account-gh-sessions): List accounts already signed in to GitHub CLI
  - [`ghrunner account list`](#ghrunner-account-list): List saved accounts
  - [`ghrunner account remove`](#ghrunner-account-remove): Remove a saved account and its vault credential
  - [`ghrunner account rename`](#ghrunner-account-rename): Set the local display name for an account
  - [`ghrunner account rotate`](#ghrunner-account-rotate): Replace an account's token with a new one for the same GitHub identity
  - [`ghrunner account rotate-app-key`](#ghrunner-account-rotate-app-key): Replace a GitHub App account's private key after GitHub accepts the new one
  - [`ghrunner account verify`](#ghrunner-account-verify): Check that the selected account still works and show who it acts as
- [`ghrunner audit`](#ghrunner-audit): Read and check the trail of changes runner setup made on this computer
  - [`ghrunner audit export`](#ghrunner-audit-export): Write the kept audit entries as JSON Lines, exactly as recorded
  - [`ghrunner audit list`](#ghrunner-audit-list): Show the newest audit entries
  - [`ghrunner audit verify`](#ghrunner-audit-verify): Check every entry's hash and link; exits 1 if the trail was changed
- [`ghrunner backup`](#ghrunner-backup): Back up and restore local account profiles and runner state
  - [`ghrunner backup create`](#ghrunner-backup-create): Save an encrypted backup of profile metadata
  - [`ghrunner backup restore`](#ghrunner-backup-restore): Merge profiles from an encrypted backup
  - [`ghrunner backup restore-runners`](#ghrunner-backup-restore-runners): Bring back lost runner journals for runners still installed here, and roles if none are set (administrator)
  - [`ghrunner backup rotate-key`](#ghrunner-backup-rotate-key): Re-encrypt the account database with a new key kept in the OS vault
  - [`ghrunner backup runners`](#ghrunner-backup-runners): Save an encrypted backup of the runner journals, roles and saved permissions of this computer (administrator)
  - [`ghrunner backup schedule`](#ghrunner-backup-schedule): Back up the runner state by itself, or show the schedule (administrator)
- [`ghrunner completion`](#ghrunner-completion): Generate the autocompletion script for the specified shell
  - [`ghrunner completion bash`](#ghrunner-completion-bash): Generate the autocompletion script for bash
  - [`ghrunner completion fish`](#ghrunner-completion-fish): Generate the autocompletion script for fish
  - [`ghrunner completion powershell`](#ghrunner-completion-powershell): Generate the autocompletion script for powershell
  - [`ghrunner completion zsh`](#ghrunner-completion-zsh): Generate the autocompletion script for zsh
- [`ghrunner database`](#ghrunner-database): Manage encrypted local application state
  - [`ghrunner database check`](#ghrunner-database-check): Check SQLCipher page authentication and SQLite structure
- [`ghrunner doctor`](#ghrunner-doctor): Report this computer's OS, architecture and the tools runners use (git, Docker, service manager)
- [`ghrunner fleet`](#ghrunner-fleet): Declare this computer's runners in a file; plan and apply the difference
  - [`ghrunner fleet apply`](#ghrunner-fleet-apply): Make this computer's runners match the file
  - [`ghrunner fleet export`](#ghrunner-fleet-export): Print this computer's managed runners as a fleet file
  - [`ghrunner fleet plan`](#ghrunner-fleet-plan): Show what apply would change, changing nothing
- [`ghrunner groups`](#ghrunner-groups): List runner groups and manage their runners and repositories
  - [`ghrunner groups add-runner`](#ghrunner-groups-add-runner): Move a runner into a runner group
  - [`ghrunner groups allow-repo`](#ghrunner-groups-allow-repo): Let a repository use a group with selected-repository access
  - [`ghrunner groups deny-repo`](#ghrunner-groups-deny-repo): Stop a repository from using a group
  - [`ghrunner groups list`](#ghrunner-groups-list): List runner groups in an organization
  - [`ghrunner groups remove-runner`](#ghrunner-groups-remove-runner): Return a runner to the default group
- [`ghrunner manager`](#ghrunner-manager): Manage accounts, runners and operations interactively in this terminal
- [`ghrunner monitor`](#ghrunner-monitor): Report memory, load, disk, runner services and alerts
- [`ghrunner orgs`](#ghrunner-orgs): List organizations the account belongs to
- [`ghrunner preflight`](#ghrunner-preflight): Check disk space, the workspace mount, GitHub connectivity and dependencies before setup
- [`ghrunner repos`](#ghrunner-repos): List repositories the account can see
- [`ghrunner runner`](#ghrunner-runner): Set up, operate and remove self-hosted runners
  - [`ghrunner runner add`](#ghrunner-runner-add): Set up a runner on this computer: dedicated user, workspace, service and GitHub registration
  - [`ghrunner runner adopt`](#ghrunner-runner-adopt): Take over a runner set up by hand with config.sh
  - [`ghrunner runner autoscale`](#ghrunner-runner-autoscale): Add and remove copies of a runner with the jobs that wait for it
  - [`ghrunner runner bulk`](#ghrunner-runner-bulk): Start, stop, restart, enable, disable, repair, update, clean or remove several runners under one authorization
  - [`ghrunner runner change-user`](#ghrunner-runner-change-user): Run a runner as another operating-system user
  - [`ghrunner runner clean`](#ghrunner-runner-clean): Delete what jobs left in a runner's work folder to free disk space
  - [`ghrunner runner clean-schedule`](#ghrunner-runner-clean-schedule): Clean a runner's work folder by itself every so many days (0: no longer)
  - [`ghrunner runner clone`](#ghrunner-runner-clone): Set up a new runner with the settings of a managed one
  - [`ghrunner runner delete-remote`](#ghrunner-runner-delete-remote): Remove a runner from GitHub, e.g. when its computer is gone
  - [`ghrunner runner deps`](#ghrunner-runner-deps): Install libraries the runner needs from the system's package sources
  - [`ghrunner runner disable`](#ghrunner-runner-disable): Do not start the runner when the computer starts
  - [`ghrunner runner edit-user`](#ghrunner-runner-edit-user): Change what a user of runners may do, for all its runners at once
  - [`ghrunner runner enable`](#ghrunner-runner-enable): Start the runner when the computer starts
  - [`ghrunner runner inspect`](#ghrunner-runner-inspect): Read a runner's status and labels from GitHub
  - [`ghrunner runner jit`](#ghrunner-runner-jit): Run a JIT runner: a new single-use registration for each job
  - [`ghrunner runner jobs`](#ghrunner-runner-jobs): Show recent jobs a runner ran in a repository, or in the most recently changed ones of an organization
  - [`ghrunner runner labels`](#ghrunner-runner-labels): Replace a runner's custom labels on GitHub; built-in labels stay
  - [`ghrunner runner list`](#ghrunner-runner-list): List runners set up on this computer with service and GitHub state
  - [`ghrunner runner logs`](#ghrunner-runner-logs): Show recent service and runner diagnostics with secrets removed
  - [`ghrunner runner package`](#ghrunner-runner-package): Work with official GitHub Actions runner packages
    - [`ghrunner runner package download`](#ghrunner-runner-package-download): Download and verify the pinned runner archive for this platform
    - [`ghrunner runner package stage`](#ghrunner-runner-package-stage): Prepare a private directory from the verified runner archive
  - [`ghrunner runner reconfigure`](#ghrunner-runner-reconfigure): Change any setting of a runner that is set up
  - [`ghrunner runner register`](#ghrunner-runner-register): Register a runner again that GitHub no longer has
  - [`ghrunner runner remove`](#ghrunner-runner-remove): Uninstall the service and files; optionally unregister, delete the workspace or the user
  - [`ghrunner runner rename`](#ghrunner-runner-rename): Give a runner a new name, here and on GitHub
  - [`ghrunner runner repair`](#ghrunner-runner-repair): Reinstall the service and reapply folder, Docker, login and outbound settings
  - [`ghrunner runner restart`](#ghrunner-runner-restart): Restart the runner service
  - [`ghrunner runner rollback`](#ghrunner-runner-rollback): Switch back to the runner version the last update replaced
  - [`ghrunner runner scale`](#ghrunner-runner-scale): Set how many jobs a runner takes at the same time, by adding or removing copies
  - [`ghrunner runner start`](#ghrunner-runner-start): Start the runner service
  - [`ghrunner runner stop`](#ghrunner-runner-stop): Stop the runner service
  - [`ghrunner runner update`](#ghrunner-runner-update): Install another official runner version beside the current one and switch to it
  - [`ghrunner runner usage`](#ghrunner-runner-usage): Show the processor, memory and disk a runner and its job use now
- [`ghrunner runners`](#ghrunner-runners): List repository or organization runners
- [`ghrunner setup`](#ghrunner-setup): Check encrypted local storage and guide the first account connection
- [`ghrunner toolchain`](#ghrunner-toolchain): Install verified Node.js, Python, Go, Java and .NET builds for runners
  - [`ghrunner toolchain install`](#ghrunner-toolchain-install): Download, verify and add a version to runners
  - [`ghrunner toolchain list`](#ghrunner-toolchain-list): Show stored versions, what each runner has, pins and history
  - [`ghrunner toolchain pin`](#ghrunner-toolchain-pin): Limit update to a version or prefix ("" removes the pin)
  - [`ghrunner toolchain remove`](#ghrunner-toolchain-remove): Remove a version from runners
  - [`ghrunner toolchain repair`](#ghrunner-toolchain-repair): Download and verify a version again and re-add it where it is used
  - [`ghrunner toolchain rollback`](#ghrunner-toolchain-rollback): Remove the version the last update added
  - [`ghrunner toolchain update`](#ghrunner-toolchain-update): Install the newest version the pin allows beside the current one
  - [`ghrunner toolchain versions`](#ghrunner-toolchain-versions): List the versions the publisher offers for this computer
- [`ghrunner update`](#ghrunner-update): Check, verify and install GitHub Runner Manager application updates
  - [`ghrunner update check`](#ghrunner-update-check): Check for a newer authenticated application release
  - [`ghrunner update download`](#ghrunner-update-download): Download and verify the compatible CLI package
  - [`ghrunner update install`](#ghrunner-update-install): Download, verify and install the newest release over this one
  - [`ghrunner update preferences`](#ghrunner-update-preferences): Show update preferences
    - [`ghrunner update preferences set`](#ghrunner-update-preferences-set): Save a release channel and desktop check interval
  - [`ghrunner update verify`](#ghrunner-update-verify): Verify a local file against its signed release
- [`ghrunner version`](#ghrunner-version): Print the application version
- [`ghrunner workflow`](#ghrunner-workflow): List, dispatch, cancel and re-run workflow runs
  - [`ghrunner workflow cancel`](#ghrunner-workflow-cancel): Cancel a queued or running workflow run
  - [`ghrunner workflow dispatch`](#ghrunner-workflow-dispatch): Start a workflow that has a workflow_dispatch trigger
  - [`ghrunner workflow rerun`](#ghrunner-workflow-rerun): Run a finished workflow run again
  - [`ghrunner workflow runs`](#ghrunner-workflow-runs): List recent workflow runs

## ghrunner access

Give OS users or groups a role for runners set up on this computer

```text
Without a role, people manage only the runners they set up themselves.
  admin     every operation on every runner, roles and the audit trail
  operator  start, stop, restart, repair, update, roll back, logs, dependencies on every runner
  auditor   logs of every runner and the audit trail
  viewer    listing only (needs no role; recorded for your policy)
On Linux and macOS, granting a role to someone who is not an administrator
adds a sudo rule that lets them authorize only this program's helper, with
their own password; the helper then enforces the role. On Windows only
administrators can authorize the helper. Changes are recorded in the audit
trail. Administrators of this computer manage roles.
```

## ghrunner access grant

Give a role to a user or group

```text
ghrunner access grant ROLE [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
      --group string           OS group name
      --user string            OS account name
```

## ghrunner access list

Show granted roles

```text
ghrunner access list
```

## ghrunner access revoke

Take a role back

```text
ghrunner access revoke ROLE [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
      --group string           OS group name
      --user string            OS account name
```

## ghrunner account

Manage local GitHub account profiles

## ghrunner account add

Save a personal access token for github.com

```text
ghrunner account add [flags]
```

Flags:

```text
      --token-stdin[=true|false]   Read one token from a pipe or redirected standard input
```

## ghrunner account add-app

Save a GitHub App installation as an account; it requests short-lived tokens itself

```text
ghrunner account add-app [flags]
```

Examples:

```sh
ghrunner account add-app --app-id 123456 --key-file ~/Downloads/app.private-key.pem --installation 7890
```

Flags:

```text
      --app-id int         GitHub App ID, from the App's settings page
      --installation int   Installation ID; optional when the App is installed in one place
      --key-file string    Path to the App's private key (.pem); its contents go to the OS vault, the file is not kept
```

## ghrunner account app-installations

List where a GitHub App is installed, to choose one for add-app

```text
ghrunner account app-installations [flags]
```

Flags:

```text
      --app-id int        GitHub App ID, from the App's settings page
      --key-file string   Path to the App's private key (.pem); its contents go to the OS vault, the file is not kept
```

## ghrunner account check-access

Probe identity and read-only GitHub access without changing any runner

```text
ghrunner account check-access SCOPE [OWNER [REPOSITORY]]
```

## ghrunner account connect-gh

Connect a github.com GitHub CLI session without saving a token copy

```text
ghrunner account connect-gh LOGIN
```

Examples:

```sh
ghrunner account connect-gh octocat
```

## ghrunner account default

Set the default account, or clear it when no ID is supplied

```text
ghrunner account default [ID]
```

## ghrunner account gh-sessions

List accounts already signed in to GitHub CLI

```text
ghrunner account gh-sessions
```

## ghrunner account list

List saved accounts

```text
ghrunner account list
```

## ghrunner account remove

Remove a saved account and its vault credential

```text
ghrunner account remove ID
```

## ghrunner account rename

Set the local display name for an account

```text
ghrunner account rename ID NAME
```

## ghrunner account rotate

Replace an account's token with a new one for the same GitHub identity

```text
ghrunner account rotate ID [flags]
```

Flags:

```text
      --token-stdin[=true|false]   Read one token from a pipe or redirected standard input
```

## ghrunner account rotate-app-key

Replace a GitHub App account's private key after GitHub accepts the new one

```text
ghrunner account rotate-app-key ID [flags]
```

Flags:

```text
      --key-file string   Path to the new private key (.pem)
```

## ghrunner account verify

Check that the selected account still works and show who it acts as

```text
ghrunner account verify
```

## ghrunner audit

Read and check the trail of changes runner setup made on this computer

```text
Every change the privileged helper makes (setup, repair, update, rollback,
start, stop, removal, dependency installs) is recorded with who asked, when
and the result. Entries form a hash chain; verify reports any edited, missing
or reordered entry. The trail is readable by administrators only, so each
command asks for administrator authorization. Keep the head hash that verify
prints somewhere else to also detect a rewritten trail.
```

## ghrunner audit export

Write the kept audit entries as JSON Lines, exactly as recorded

```text
ghrunner audit export FILE
```

## ghrunner audit list

Show the newest audit entries

```text
ghrunner audit list [flags]
```

Flags:

```text
      --limit int   How many of the newest entries to show (at most 10000) (default 200)
```

## ghrunner audit verify

Check every entry's hash and link; exits 1 if the trail was changed

```text
ghrunner audit verify
```

## ghrunner backup

Back up and restore local account profiles and runner state

## ghrunner backup create

Save an encrypted backup of profile metadata

```text
ghrunner backup create FILE [flags]
```

Flags:

```text
      --passphrase-stdin[=true|false]   Read one passphrase from redirected input
```

## ghrunner backup restore

Merge profiles from an encrypted backup

```text
ghrunner backup restore FILE [flags]
```

Flags:

```text
      --passphrase-stdin[=true|false]   Read one passphrase from redirected input
```

## ghrunner backup restore-runners

Bring back lost runner journals for runners still installed here, and roles if none are set (administrator)

```text
ghrunner backup restore-runners FILE [flags]
```

Flags:

```text
      --dry-run[=true|false]            Show the change this would make, without making or sending it
      --passphrase-stdin[=true|false]   Read one passphrase from redirected input
```

## ghrunner backup rotate-key

Re-encrypt the account database with a new key kept in the OS vault

```text
ghrunner backup rotate-key [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner backup runners

Save an encrypted backup of the runner journals, roles and saved permissions of this computer (administrator)

```text
ghrunner backup runners FILE [flags]
```

Flags:

```text
      --passphrase-stdin[=true|false]   Read one passphrase from redirected input
```

## ghrunner backup schedule

Back up the runner state by itself, or show the schedule (administrator)

```text
Saves an encrypted backup to FOLDER now and then every --every days, also when
nobody is signed in, and deletes its own oldest files above --keep. The
passphrase is kept on this computer in a file only administrators can read, so
keep a copy of it elsewhere: without it nobody can open the backups. Without
FOLDER it shows the schedule; health reports a backup that failed.
```

```text
ghrunner backup schedule [FOLDER] [flags]
```

Flags:

```text
      --every int                       Days between two backups (default 1)
      --keep int                        How many of its backups stay in the folder (default 14)
      --off[=true|false]                No longer back up by itself; the files stay
      --passphrase-stdin[=true|false]   Read one passphrase from redirected input
```

## ghrunner completion

Generate the autocompletion script for the specified shell

```text
Generate the autocompletion script for ghrunner for the specified shell.
See each sub-command's help for details on how to use the generated script.
```

## ghrunner completion bash

Generate the autocompletion script for bash

```text
Generate the autocompletion script for the bash shell.

This script depends on the 'bash-completion' package.
If it is not installed already, you can install it via your OS's package manager.

To load completions in your current shell session:

	source <(ghrunner completion bash)

To load completions for every new session, execute once:

#### Linux:

	ghrunner completion bash > /etc/bash_completion.d/ghrunner

#### macOS:

	ghrunner completion bash > $(brew --prefix)/etc/bash_completion.d/ghrunner

You will need to start a new shell for this setup to take effect.
```

```text
ghrunner completion bash
```

Flags:

```text
      --no-descriptions[=true|false]   disable completion descriptions
```

## ghrunner completion fish

Generate the autocompletion script for fish

```text
Generate the autocompletion script for the fish shell.

To load completions in your current shell session:

	ghrunner completion fish | source

To load completions for every new session, execute once:

	ghrunner completion fish > ~/.config/fish/completions/ghrunner.fish

You will need to start a new shell for this setup to take effect.
```

```text
ghrunner completion fish [flags]
```

Flags:

```text
      --no-descriptions[=true|false]   disable completion descriptions
```

## ghrunner completion powershell

Generate the autocompletion script for powershell

```text
Generate the autocompletion script for powershell.

To load completions in your current shell session:

	ghrunner completion powershell | Out-String | Invoke-Expression

To load completions for every new session, add the output of the above command
to your powershell profile.
```

```text
ghrunner completion powershell [flags]
```

Flags:

```text
      --no-descriptions[=true|false]   disable completion descriptions
```

## ghrunner completion zsh

Generate the autocompletion script for zsh

```text
Generate the autocompletion script for the zsh shell.

If shell completion is not already enabled in your environment you will need
to enable it.  You can execute the following once:

	echo "autoload -U compinit; compinit" >> ~/.zshrc

To load completions in your current shell session:

	source <(ghrunner completion zsh)

To load completions for every new session, execute once:

#### Linux:

	ghrunner completion zsh > "${fpath[1]}/_ghrunner"

#### macOS:

	ghrunner completion zsh > $(brew --prefix)/share/zsh/site-functions/_ghrunner

You will need to start a new shell for this setup to take effect.
```

```text
ghrunner completion zsh [flags]
```

Flags:

```text
      --no-descriptions[=true|false]   disable completion descriptions
```

## ghrunner database

Manage encrypted local application state

## ghrunner database check

Check SQLCipher page authentication and SQLite structure

```text
ghrunner database check
```

## ghrunner doctor

Report this computer's OS, architecture and the tools runners use (git, Docker, service manager)

```text
ghrunner doctor
```

## ghrunner fleet

Declare this computer's runners in a file; plan and apply the difference

```text
A fleet file is JSON or YAML: "defaults" is a template every runner starts from,
each entry in "runners" overrides it, "url" may stand in for "target", and
"prune": true removes managed runners the file does not list.

  {"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
   "runners": [{"name": "build-01"}, {"name": "build-02", "labels": ["build", "gpu"]}]}

plan shows what apply would add, reconfigure in place, remove or leave alone.
Changes that need a runner set up again are conflicts: apply refuses the whole
plan until they are resolved. apply uses an account for registration tokens,
labels, groups and unregistering.
```

## ghrunner fleet apply

Make this computer's runners match the file

```text
ghrunner fleet apply FILE [flags]
```

Flags:

```text
      --force[=true|false]   Go ahead while a job may be running; it is cancelled
  -y, --yes[=true|false]     Apply without asking
```

## ghrunner fleet export

Print this computer's managed runners as a fleet file

```text
ghrunner fleet export
```

## ghrunner fleet plan

Show what apply would change, changing nothing

```text
ghrunner fleet plan FILE
```

## ghrunner groups

List runner groups and manage their runners and repositories

## ghrunner groups add-runner

Move a runner into a runner group

```text
ghrunner groups add-runner SCOPE TARGET GROUP_ID RUNNER_ID [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner groups allow-repo

Let a repository use a group with selected-repository access

```text
ghrunner groups allow-repo ORG GROUP_ID OWNER/REPO [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner groups deny-repo

Stop a repository from using a group

```text
ghrunner groups deny-repo ORG GROUP_ID OWNER/REPO [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner groups list

List runner groups in an organization

```text
ghrunner groups list SCOPE TARGET
```

## ghrunner groups remove-runner

Return a runner to the default group

```text
ghrunner groups remove-runner SCOPE TARGET GROUP_ID RUNNER_ID [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner manager

Manage accounts, runners and operations interactively in this terminal

```text
A menu-driven terminal interface for everyday work: accounts, adding runners,
runners on this computer and on GitHub, and operations. Type a number to choose,
/TEXT to search, b to go back and q to quit. In a question, Enter keeps the
default, :b goes back a step and :c cancels the task. Every change shows its
review first and runs the same command as the CLI; administrator approval is
asked for each change, never for the manager itself.
```

```text
ghrunner manager
```

## ghrunner monitor

Report memory, load, disk, runner services and alerts

```text
Alerts: a stopped runner service, low disk (under 5 GiB or 10%), low memory
(under 5%), a runner GitHub reports offline (with --github), and runner
problems. --format csv writes one row per runner for spreadsheets.
--fail-on-alert exits 1 when there is an alert, for schedulers and probes.
--watch repeats every N seconds until interrupted.
```

```text
ghrunner monitor [flags]
```

Flags:

```text
      --fail-on-alert[=true|false]   Exit 1 when there is an alert
      --format string                json or csv (default "json")
      --github[=true|false]          Also read online, offline and busy state from GitHub with an account
      --watch int                    Repeat every N seconds
```

## ghrunner orgs

List organizations the account belongs to

```text
ghrunner orgs
```

## ghrunner preflight

Check disk space, the workspace mount, GitHub connectivity and dependencies before setup

```text
ghrunner preflight [flags]
```

Flags:

```text
      --url string         Repository or organization URL on github.com
      --workspace string   Planned work folder
```

## ghrunner repos

List repositories the account can see

```text
ghrunner repos
```

## ghrunner runner

Set up, operate and remove self-hosted runners

## ghrunner runner add

Set up a runner on this computer: dedicated user, workspace, service and GitHub registration

```text
Set up a self-hosted runner on this computer.

Credentials: pass --registration-token-stdin with the token from the target's
"New self-hosted runner" settings page (no account needed), or let the
selected or default saved account request a token (--account ID).
Without --url in a terminal, add asks for each setting.

Exit codes: 0 done, 1 failed, 2 invalid request (nothing changed),
3 stopped partway (run the same command again to continue).
```

```text
ghrunner runner add [flags]
```

Examples:

```sh
ghrunner runner add --url https://github.com/OWNER/REPO --labels gpu --yes
echo "$TOKEN" | ghrunner runner add --url https://github.com/ORG --registration-token-stdin --read /srv/data --yes
ghrunner runner add --url https://github.com/OWNER/REPO --dry-run
```

Flags:

```text
      --cpus float                              Most processors the runner and its jobs may use together, such as 1.5 (Linux and Windows; 0: no limit)
      --create-user string                      Name of the new non-admin user that runs jobs (default: ghr-NAME)
      --disable-update[=true|false]             Turn off the runner's automatic updates
      --docker[=true|false]                     Let jobs use Docker: rootless Docker running as the runner user (Linux)
      --docker-rootful[=true|false]             Add the user to the docker group instead, docker-users on Windows (administrator-equivalent; needs --profile standard)
      --dry-run[=true|false]                    Show every change without requesting a token or changing anything
      --env stringArray                         Variable for every job, as NAME=VALUE, such as HTTPS_PROXY=http://proxy:3128 (repeatable). Kept in plain text: put secrets in GitHub's secrets
      --ephemeral[=true|false]                  Take one job, then unregister
      --existing-user string                    Run jobs as this existing non-admin user instead
      --group string                            Runner group (organization runners only)
      --jit[=true|false]                        Set up without registering; ghrunner runner jit NAME registers a single-use runner for each job
      --labels string                           Extra labels, comma separated; built-in labels are always kept
      --memory int                              Most memory they may use together, in MB (Linux and Windows; 0: no limit)
      --name string                             Runner name (default: this computer's name)
      --no-start-at-boot[=true|false]           Do not start the service when the computer starts
      --outbound string                         any, web (only DNS, HTTP and HTTPS ports, to any host; Linux, Windows), or sites:NAME,NAME (only GitHub and these websites, such as registry.npmjs.org or *.example.com; Linux) (default "any")
      --profile string                          restricted: no login, SSH or sudo, sandboxed service, rootless Docker only; standard: none of these limits (default "restricted")
      --read stringArray                        Give the runner read access to this folder (repeatable)
      --registration-token-stdin[=true|false]   Read the registration token from standard input instead of using an account
      --replace[=true|false]                    Take over the name if GitHub already has a runner called that, e.g. from a computer that is gone
      --url string                              Repository or organization URL on github.com, e.g. https://github.com/OWNER/REPO
      --workspace string                        Work folder outside any home folder (default: under /opt/github-runner-manager/work)
      --write stringArray                       Give the runner read and write access to this folder (repeatable)
  -y, --yes[=true|false]                        Apply without asking
```

## ghrunner runner adopt

Take over a runner set up by hand with config.sh

```text
The runner keeps its GitHub registration, labels, group and history. The
manager installs its own copy for a dedicated restricted user (or --user),
moves the registration files from FOLDER into it, removes the service svc.sh
or config.cmd set up for FOLDER, and deletes the old registration files so
FOLDER cannot run again. Delete FOLDER afterwards. With an account, labels and
the busy state are read from GitHub first (--offline skips this).
```

```text
ghrunner runner adopt FOLDER [flags]
```

Flags:

```text
      --docker[=true|false]    Let jobs use rootless Docker (Linux)
      --dry-run[=true|false]   Show every change without changing anything
      --force[=true|false]     Adopt even if GitHub reports a running job; the job is cancelled
      --offline[=true|false]   Do not read labels and busy state from GitHub
      --profile string         restricted or standard, as for runner add (default "restricted")
      --user string            Run it as this existing non-admin user instead of a new dedicated one
  -y, --yes[=true|false]       Apply without asking
```

## ghrunner runner autoscale

Add and remove copies of a runner with the jobs that wait for it

```text
Looks for waiting jobs whose labels this runner has, in its repository or in
the 10 most recently changed repositories of its organization. It adds copies
(NAME-2, NAME-3 and so on) up to --max, and removes copies that run no job
after fewer were enough for --idle minutes, down to --min. Runs until
interrupted; the copies then stay as they are. Needs one administrator
authorization for the whole run. The account token stays in the helper's
memory; an App installation token lasts an hour, so App accounts run at most
that long. Run it under a process manager to keep it going.
```

```text
ghrunner runner autoscale NAME [flags]
```

Examples:

```sh
ghrunner runner autoscale web --min 1 --max 4
```

Flags:

```text
      --idle int   Minutes that fewer must be enough before a copy goes (default 10)
      --max int    The most runners, counting NAME itself (default 4)
      --min int    Runners that always stay, counting NAME itself (default 1)
```

## ghrunner runner bulk

Start, stop, restart, enable, disable, repair, update, clean or remove several runners under one authorization

```text
ACTION is start, stop, restart, enable, disable, repair, update, clean or remove. Name
the runners, or pass --all for every runner you may manage. Each change is
checked and recorded on its own; one failure does not stop the others. remove
takes --unregister, --delete-workspace and --delete-user as runner remove
does. clean and remove ask first unless you pass --yes.
```

```text
ghrunner runner bulk ACTION [NAME...] [flags]
```

Flags:

```text
      --all[=true|false]                Every runner you may manage
      --delete-user[=true|false]        remove: also delete the users setup created
      --delete-workspace[=true|false]   remove: also delete the work folders setup created
      --dry-run[=true|false]            List the operations without changing anything
      --force[=true|false]              Act even if a job is running; running jobs are cancelled. remove also goes on when a step fails
      --unregister[=true|false]         remove: also remove them from GitHub, with an account
      --version string                  update: the runner version (default: the pinned one)
      --wait[=true|false]               If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
  -y, --yes[=true|false]                clean, remove: without asking
```

## ghrunner runner change-user

Run a runner as another operating-system user

```text
Moves a runner to USER, such as the user another runner already has. Runners
that share a user share its folder access, Docker access and login and outbound
policies, so their profile, outbound limit and rootful Docker must match.
The registration, labels and settings stay and GitHub needs no token. The work
folder is deleted and made again, empty, and a user that setup created and no
other runner uses is deleted with its home folder. A work folder that existed
before setup is never deleted, so such a runner cannot move. The copies of a
runner move with it.
```

```text
ghrunner runner change-user NAME USER [flags]
```

Examples:

```sh
ghrunner runner change-user web ghr-build --dry-run
ghrunner runner change-user web ghr-web --create --yes
```

Flags:

```text
      --create[=true|false]    Create USER as a new dedicated user instead of using an existing one
      --dry-run[=true|false]   Show what would change, without changing anything
      --force[=true|false]     Move even if a job is running or its state is unknown; a running job is cancelled
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
  -y, --yes[=true|false]       Move without asking
```

## ghrunner runner clean

Delete what jobs left in a runner's work folder to free disk space

```text
Delete checkouts, downloaded actions and temporary files from the work folder.
The tool cache, the registration and all settings stay, and the next job
starts from a fresh checkout. The service stops meanwhile. A work folder that
existed before setup is never cleaned.
```

```text
ghrunner runner clean NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would be deleted and kept, without changing anything
      --force[=true|false]     Clean even if a job is running or its state is unknown; a running job is cancelled
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
  -y, --yes[=true|false]       Clean without asking
```

## ghrunner runner clean-schedule

Clean a runner's work folder by itself every so many days (0: no longer)

```text
Deletes what jobs left in the work folder every DAYS days, like runner clean,
also when nobody is signed in. While a job runs it waits and looks again an
hour later. The computer starts a protected copy of this program every hour
for it; 0 days turns it off. The audit trail shows each cleaning. The copies
of a runner get the same schedule.
```

```text
ghrunner runner clean-schedule NAME DAYS
```

Examples:

```sh
ghrunner runner clean-schedule web 7
ghrunner runner clean-schedule web 0
```

## ghrunner runner clone

Set up a new runner with the settings of a managed one

```text
Copies target, labels, group, profile, folders, Docker, outbound and service
settings. A user created for SOURCE alone is replaced by a new one for the
clone (--user picks another); a shared user stays shared. The clone gets its
own workspace and its own registration.
```

```text
ghrunner runner clone SOURCE [flags]
```

Flags:

```text
      --dry-run[=true|false]                    Show every change without requesting a token or changing anything
      --name string                             Name of the new runner (required)
      --registration-token-stdin[=true|false]   Read the registration token from standard input instead of using an account
      --user string                             Run the clone as this user instead
  -y, --yes[=true|false]                        Apply without asking
```

## ghrunner runner delete-remote

Remove a runner from GitHub, e.g. when its computer is gone

```text
ghrunner runner delete-remote SCOPE TARGET RUNNER_ID [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner runner deps

Install libraries the runner needs from the system's package sources

```text
ghrunner runner deps [flags]
```

Flags:

```text
      --dry-run[=true|false]   List the missing libraries without installing anything
```

## ghrunner runner disable

Do not start the runner when the computer starts

```text
ghrunner runner disable NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would change, and whether a job is running, without changing anything
```

## ghrunner runner edit-user

Change what a user of runners may do, for all its runners at once

```text
Runners that share a user share its profile, Docker access and outbound limit,
so these change for all of them together. Only the flags given change.
```

```text
ghrunner runner edit-user USER [flags]
```

Examples:

```sh
ghrunner runner edit-user ghr-build --profile standard --docker-rootful --dry-run
```

Flags:

```text
      --docker[=true|false]           Docker access (--docker=false removes it)
      --docker-rootful[=true|false]   Use the computer's own Docker through the docker group, docker-users on Windows (administrator-equivalent; needs the standard profile); --docker-rootful=false: rootless
      --dry-run[=true|false]          Show what would change, without changing anything
      --force[=true|false]            Go ahead even if a job is running or its state is unknown; running jobs are cancelled
      --outbound string               any, web (only DNS, HTTP and HTTPS ports, to any host; Linux, Windows), or sites:NAME,NAME (only GitHub and these websites, such as registry.npmjs.org or *.example.com; Linux) (default "any")
      --profile string                restricted: no login, SSH or sudo, sandboxed service, rootless Docker only; standard: none of these limits (default "restricted")
  -y, --yes[=true|false]              Change without asking
```

## ghrunner runner enable

Start the runner when the computer starts

```text
ghrunner runner enable NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would change, and whether a job is running, without changing anything
```

## ghrunner runner inspect

Read a runner's status and labels from GitHub

```text
ghrunner runner inspect SCOPE TARGET RUNNER_ID
```

## ghrunner runner jit

Run a JIT runner: a new single-use registration for each job

```text
For each job, registers a single-use runner on GitHub with the account,
places its registration in the managed install, starts the sandboxed service
and waits until GitHub removes the runner after its one job. Runs until
--jobs jobs finished or it is interrupted; interrupting stops the service and
removes a runner that has not taken a job. Needs one administrator
authorization for the whole run. The account token stays in the helper's
memory; an App installation token lasts an hour, so App accounts run at most
that long. Run it under a process manager to keep it going.
```

```text
ghrunner runner jit NAME [flags]
```

Flags:

```text
      --force[=true|false]   Start even if a job is running or its state is unknown; a running job is cancelled
      --jobs int             Stop after this many jobs (0: until interrupted)
```

## ghrunner runner jobs

Show recent jobs a runner ran in a repository, or in the most recently changed ones of an organization

```text
ghrunner runner jobs OWNER/REPO|ORG RUNNER_NAME [flags]
```

Flags:

```text
      --runs int   How many recent workflow runs to scan (at most 100) (default 10)
```

## ghrunner runner labels

Replace a runner's custom labels on GitHub; built-in labels stay

```text
ghrunner runner labels SCOPE TARGET RUNNER_ID [LABEL...] [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner runner list

List runners set up on this computer with service and GitHub state

```text
ghrunner runner list [flags]
```

Flags:

```text
      --github[=true|false]   Also read online, offline and busy state from GitHub with an account
```

## ghrunner runner logs

Show recent service and runner diagnostics with secrets removed

```text
ghrunner runner logs NAME [flags]
```

Flags:

```text
      --lines int   Lines per log (at most 2000) (default 200)
```

## ghrunner runner package

Work with official GitHub Actions runner packages

## ghrunner runner package download

Download and verify the pinned runner archive for this platform

```text
ghrunner runner package download DIRECTORY
```

## ghrunner runner package stage

Prepare a private directory from the verified runner archive

```text
ghrunner runner package stage DIRECTORY
```

## ghrunner runner reconfigure

Change any setting of a runner that is set up

```text
Only the flags given change, for the runner and its copies NAME-2, NAME-3 and
so on; a copy keeps its name and work folder. --read and --write replace the folder list;
--no-folders removes them all. --env replaces the variables; --no-env removes
them all. Access and Docker the runner no longer asks for
are undone as removal would undo them. Labels and group are changed on GitHub
with an account. --url, --ephemeral, --disable-update and --jit=false register
the runner again under its name: with an account, or with a token from the
settings page through --registration-token-stdin. A new work folder or user
starts empty, and the old one goes if setup made it. Runners that share a user
change their profile, outbound limit and rootful Docker together: use edit-user,
unless they are a runner and its copies.
```

```text
ghrunner runner reconfigure NAME [flags]
```

Examples:

```sh
ghrunner runner reconfigure build --profile standard --docker-rootful --dry-run
ghrunner runner reconfigure build --url https://github.com/OWNER/OTHER --ephemeral
```

Flags:

```text
      --cpus float                              Most processors the runner and its jobs may use together, such as 1.5 (Linux and Windows; 0: no limit)
      --create-user string                      Run jobs as this new non-admin user
      --disable-update[=true|false]             Turn off the runner's automatic updates (--disable-update=false: on)
      --docker[=true|false]                     Docker access (--docker=false removes it); on Windows through the docker-users group, which is administrator-equivalent
      --docker-rootful[=true|false]             Use the computer's own Docker through the docker group, docker-users on Windows (administrator-equivalent; needs the standard profile); --docker-rootful=false: rootless
      --dry-run[=true|false]                    Show the current and new settings without changing anything
      --env stringArray                         Variable for every job, as NAME=VALUE, such as HTTPS_PROXY=http://proxy:3128 (repeatable; replaces the list). Kept in plain text: put secrets in GitHub's secrets
      --ephemeral[=true|false]                  Take one job, then unregister (--ephemeral=false: stay)
      --existing-user string                    Run jobs as this existing non-admin user
      --force[=true|false]                      Reconfigure even if a job is running; a running job is cancelled
      --group string                            Runner group (organization runners only)
      --jit[=true|false]                        Register a single-use runner for each job (--jit=false: register it for good)
      --labels string                           Extra labels, comma separated (replaces the current ones)
      --memory int                              Most memory they may use together, in MB (Linux and Windows; 0: no limit)
      --no-env[=true|false]                     Remove every variable
      --no-folders[=true|false]                 Remove every extra folder
      --outbound string                         any, web (only DNS, HTTP and HTTPS ports, to any host; Linux, Windows), or sites:NAME,NAME (only GitHub and these websites, such as registry.npmjs.org or *.example.com; Linux) (default "any")
      --profile string                          restricted: no login, SSH or sudo, sandboxed service, rootless Docker only; standard: none of these limits (default "restricted")
      --read stringArray                        Folder with read access (repeatable; replaces the list)
      --registration-token-stdin[=true|false]   Read the registration token this change needs from standard input instead of using an account
      --start-at-boot[=true|false]              Start the service when the computer starts (default true)
      --url string                              Move it to this repository or organization on github.com
      --wait[=true|false]                       If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
      --workspace string                        Work folder outside any home folder (empty: the default)
      --write stringArray                       Folder with read and write access (repeatable; replaces the list)
```

## ghrunner runner register

Register a runner again that GitHub no longer has

```text
GitHub deletes a runner that stays offline for long, and a repository or
organization administrator can delete one at any time. This registers the
runner again under its name and starts it. Its files, work folder, user,
access and settings stay.
```

```text
ghrunner runner register NAME [flags]
```

Examples:

```sh
ghrunner runner register build --dry-run
ghrunner runner register build --yes
```

Flags:

```text
      --dry-run[=true|false]        Show what would change, without changing anything or requesting a token
      --force[=true|false]          Go ahead even if a job is running or its state is unknown; a running job is cancelled
      --tokens-stdin[=true|false]   Read the registration token from standard input instead of using an account
  -y, --yes[=true|false]            Register without asking
```

## ghrunner runner remove

Uninstall the service and files; optionally unregister, delete the workspace or the user

```text
Remove a runner from this computer. Each choice is separate:
  (default)           stop and uninstall the service, revoke folder and Docker access, delete runner files
  --unregister        also remove it from GitHub (removal token or account)
  --delete-workspace  also delete the work folder, if setup created it
  --delete-user       also delete the runner user, if setup created it
--force cancels a running job and goes on when a step fails, for example when
GitHub, the user or the runner's record is gone. What it could not undo is
listed as left behind.
To only stop or keep it from starting at boot, use stop or disable.
To remove a runner from GitHub when this computer is gone, use delete-remote.
```

```text
ghrunner runner remove NAME [flags]
```

Flags:

```text
      --delete-user[=true|false]           Also delete the runner user if setup created it
      --delete-workspace[=true|false]      Also delete the work folder if setup created it
      --dry-run[=true|false]               Show what would be removed or kept, without changing anything or requesting a token
      --force[=true|false]                 Remove even if a job is running (it is cancelled) or a step fails
      --removal-token-stdin[=true|false]   Read the removal token from standard input instead of using an account
      --unregister[=true|false]            Also remove the runner from GitHub
  -y, --yes[=true|false]                   Remove without asking
```

## ghrunner runner rename

Give a runner a new name, here and on GitHub

```text
GitHub cannot rename a runner, so this registers it again under the new name
and removes the old one. Its files, work folder, user, folder and Docker
access and toolchains stay. Its service restarts, so a running job is
protected: wait for it, or pass --force to cancel it. --force also goes on
when GitHub does not remove the old registration.
```

```text
ghrunner runner rename NAME NEW [flags]
```

Examples:

```sh
ghrunner runner rename build web-build --dry-run
ghrunner runner rename build web-build --yes
```

Flags:

```text
      --dry-run[=true|false]        Show what would change, without changing anything or requesting a token
      --force[=true|false]          Rename even if a job is running (it is cancelled) or GitHub does not remove the old name
      --tokens-stdin[=true|false]   Read the tokens this needs from standard input instead of using an account: one per line, a registration token (to add or rename) before a removal token (to remove or rename)
  -y, --yes[=true|false]            Rename without asking
```

## ghrunner runner repair

Reinstall the service and reapply folder, Docker, login and outbound settings

```text
ghrunner runner repair NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would be reapplied without changing anything
      --force[=true|false]     Repair even if a job is running or its state is unknown; a running job is cancelled
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
```

## ghrunner runner restart

Restart the runner service

```text
ghrunner runner restart NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would change, and whether a job is running, without changing anything
      --force[=true|false]     Act even if a job is running or its state is unknown; a running job is cancelled
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
```

## ghrunner runner rollback

Switch back to the runner version the last update replaced

```text
ghrunner runner rollback NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the switch without changing anything
      --force[=true|false]     Roll back even if a job is running or its state is unknown; a running job is cancelled
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
```

## ghrunner runner scale

Set how many jobs a runner takes at the same time, by adding or removing copies

```text
A GitHub runner takes one job at a time, so more jobs need more runners. This
adds copies of NAME with the same settings and user, each with its own work folder, or
removes the highest-numbered copies with their work folders and the users
setup created for them. The copies are NAME-2, NAME-3 and so on, and NAME
itself becomes NAME-1; --keep-name leaves it as it is. A copy that is running a
job is not removed unless you pass --force, which cancels the job.
```

```text
ghrunner runner scale NAME JOBS [flags]
```

Examples:

```sh
ghrunner runner scale build 4 --dry-run   # build-1, build-2, build-3, build-4
ghrunner runner scale build-1 2 --yes
```

Flags:

```text
      --dry-run[=true|false]        Show the runners it would add, remove and rename, without changing anything
      --force[=true|false]          Cancel running jobs, and remove copies even when a step fails
      --keep-name[=true|false]      Leave the runner's own name as it is instead of adding -1
      --tokens-stdin[=true|false]   Read the tokens this needs from standard input instead of using an account: one per line, a registration token (to add or rename) before a removal token (to remove or rename)
  -y, --yes[=true|false]            Apply without asking
```

## ghrunner runner start

Start the runner service

```text
ghrunner runner start NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would change, and whether a job is running, without changing anything
```

## ghrunner runner stop

Stop the runner service

```text
ghrunner runner stop NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show what would change, and whether a job is running, without changing anything
      --force[=true|false]     Act even if a job is running or its state is unknown; a running job is cancelled
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
```

## ghrunner runner update

Install another official runner version beside the current one and switch to it

```text
Download and verify an official actions/runner release, stop the service, switch
bin and externals to it and start again. The replaced version is kept for
rollback. --version takes an exact version, "latest", or nothing for the
version this app pins. Versions other than the pinned one are verified
against the SHA-256 published in their release notes.
```

```text
ghrunner runner update NAME [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the versions, verification and effects without changing anything
      --force[=true|false]     Update even if a job is running or its state is unknown; a running job is cancelled
      --version string         Exact version such as 2.338.2, or "latest"; default: the pinned version
      --wait[=true|false]      If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting
```

## ghrunner runner usage

Show the processor, memory and disk a runner and its job use now

```text
ghrunner runner usage NAME
```

## ghrunner runners

List repository or organization runners

```text
ghrunner runners SCOPE TARGET
```

## ghrunner setup

Check encrypted local storage and guide the first account connection

```text
ghrunner setup
```

Examples:

```sh
ghrunner setup
ghrunner account connect-gh octocat
```

## ghrunner toolchain

Install verified Node.js, Python, Go, Java and .NET builds for runners

```text
Toolchains come from their publishers (nodejs.org, actions/python-versions,
go.dev, Eclipse Temurin, Microsoft) and are checked against the SHA-256 or
SHA-512 each publisher gives. One read-only copy is kept in a shared store;
each runner gets a link to it in its own tool cache, or a writable copy with
--copy, so actions/setup-node, setup-python, setup-go, setup-java find the
version without downloading. Changes to a runner's tool cache are made as the
runner user, and each install is proven by running the tool as that user.
Several versions live side by side; update installs the newest version the
pin allows beside the current one and rollback removes it again.
VERSION is exact (22.11.0), a prefix (22, 22.11), latest, or lts (Node, Java).
```

## ghrunner toolchain install

Download, verify and add a version to runners

```text
ghrunner toolchain install TOOL VERSION [flags]
```

Flags:

```text
      --all[=true|false]       Every managed runner (administrators)
      --copy[=true|false]      Give each runner a writable copy instead of a link to the shared read-only copy
      --dry-run[=true|false]   Show what would be downloaded and changed, without changing anything
      --runner stringArray     Managed runner to change (repeatable)
```

## ghrunner toolchain list

Show stored versions, what each runner has, pins and history

```text
ghrunner toolchain list
```

## ghrunner toolchain pin

Limit update to a version or prefix ("" removes the pin)

```text
ghrunner toolchain pin TOOL VERSION [flags]
```

Flags:

```text
      --all[=true|false]       Every managed runner (administrators)
      --dry-run[=true|false]   Show what would be downloaded and changed, without changing anything
      --runner stringArray     Managed runner to change (repeatable)
```

## ghrunner toolchain remove

Remove a version from runners

```text
ghrunner toolchain remove TOOL VERSION [flags]
```

Flags:

```text
      --all[=true|false]       Every managed runner (administrators)
      --dry-run[=true|false]   Show what would be downloaded and changed, without changing anything
      --purge[=true|false]     Also delete the shared copy when no runner links to it
      --runner stringArray     Managed runner to change (repeatable)
```

## ghrunner toolchain repair

Download and verify a version again and re-add it where it is used

```text
ghrunner toolchain repair TOOL VERSION [flags]
```

Flags:

```text
      --all[=true|false]       Every managed runner (administrators)
      --dry-run[=true|false]   Show what would be downloaded and changed, without changing anything
      --runner stringArray     Managed runner to change (repeatable)
```

## ghrunner toolchain rollback

Remove the version the last update added

```text
ghrunner toolchain rollback TOOL [flags]
```

Flags:

```text
      --all[=true|false]       Every managed runner (administrators)
      --dry-run[=true|false]   Show what would be downloaded and changed, without changing anything
      --runner stringArray     Managed runner to change (repeatable)
```

## ghrunner toolchain update

Install the newest version the pin allows beside the current one

```text
ghrunner toolchain update TOOL [flags]
```

Flags:

```text
      --all[=true|false]       Every managed runner (administrators)
      --dry-run[=true|false]   Show what would be downloaded and changed, without changing anything
      --runner stringArray     Managed runner to change (repeatable)
      --version string         Use this version or prefix instead of the pin
```

## ghrunner toolchain versions

List the versions the publisher offers for this computer

```text
ghrunner toolchain versions TOOL
```

## ghrunner update

Check, verify and install GitHub Runner Manager application updates

Flags:

```text
      --channel string   Override the configured stable or beta channel
```

## ghrunner update check

Check for a newer authenticated application release

```text
ghrunner update check
```

## ghrunner update download

Download and verify the compatible CLI package

```text
ghrunner update download DIRECTORY
```

## ghrunner update install

Download, verify and install the newest release over this one

```text
ghrunner update install
```

## ghrunner update preferences

Show update preferences

```text
ghrunner update preferences
```

## ghrunner update preferences set

Save a release channel and desktop check interval

```text
ghrunner update preferences set CHANNEL HOURS
```

## ghrunner update verify

Verify a local file against its signed release

```text
ghrunner update verify FILE
```

## ghrunner version

Print the application version

```text
ghrunner version
```

## ghrunner workflow

List, dispatch, cancel and re-run workflow runs

## ghrunner workflow cancel

Cancel a queued or running workflow run

```text
ghrunner workflow cancel OWNER/REPO RUN_ID [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
```

## ghrunner workflow dispatch

Start a workflow that has a workflow_dispatch trigger

```text
ghrunner workflow dispatch OWNER/REPO WORKFLOW [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
      --input stringArray      Workflow input NAME=VALUE (repeatable)
      --ref string             Branch or tag (default "main")
```

## ghrunner workflow rerun

Run a finished workflow run again

```text
ghrunner workflow rerun OWNER/REPO RUN_ID [flags]
```

Flags:

```text
      --dry-run[=true|false]   Show the change this would make, without making or sending it
      --failed[=true|false]    Only the failed jobs
```

## ghrunner workflow runs

List recent workflow runs

```text
ghrunner workflow runs OWNER/REPO [flags]
```

Flags:

```text
      --limit int       How many runs (at most 100) (default 20)
      --status string   queued, in_progress, completed, failure, …
```
