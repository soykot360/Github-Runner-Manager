# 6. Maintain

[User guide](README.md) › Maintain

## App updates

Releases are signed; the app checks the signature, the build provenance and
the checksum before it installs anything, and refuses older versions.

**Channels:** **stable** takes stable releases only; **beta** also takes
beta, alpha and release-candidate versions. Until you choose one, a beta uses
the beta channel and a stable version the stable channel.

**Desktop:** **Application updates** (or **About → Check for updates**).
Choose the channel and how often to check, then **Install update**: the app
downloads, verifies, replaces itself and restarts. **Download only** saves
the verified package instead; **Verify downloaded package** checks a file
you already have.

![Application updates](images/updates.png)

**CLI:** the same from a terminal.

```sh
ghrunner update preferences set stable 24    # channel, and hours between Desktop checks: 0 (manual), 6 or 24
ghrunner update check                         # "status": "up_to_date" or "available"
ghrunner update install                       # Ubuntu asks for administrator approval
ghrunner update install --channel beta        # one-off, without changing the preference
```

On Ubuntu the update goes through APT; on Fedora install the newer RPMs with
`dnf`. Updating the app never touches your runners, accounts or settings.
On Ubuntu, updating the Desktop or the CLI updates the other one too when both
are installed as packages; elsewhere, update both to the same release. To update another computer
from here, use **Computers → Update…**, or **Update all…** for all of them ([other computers](4-operate.md#other-computers)).

## Toolchains

Install Node.js, Python, Go, Java and .NET once and give them to runners, so
`actions/setup-node`, `setup-python`, `setup-go` and `setup-java` find them
without downloading on every job. Each download is
checked against the checksum its publisher gives, and each install is proven
by running the tool as the runner user.

Desktop: **Tools and access → Tools for jobs**, or:

```sh
ghrunner toolchain versions node                     # what the publisher offers
ghrunner toolchain install node 22 --runner build-01 # 22 = newest 22.x; also lts, latest or an exact version
ghrunner toolchain install python 3.13 --all         # every runner (administrators)
ghrunner toolchain list                              # what each runner has, pins and history
ghrunner toolchain pin node 22 --runner build-01     # updates stay on 22.x ("" removes the pin)
ghrunner toolchain update node --runner build-01     # newest the pin allows, beside the current one
ghrunner toolchain rollback node --runner build-01   # removes what the last update added
ghrunner toolchain remove node 20.18.0 --runner build-01 --purge
ghrunner toolchain repair node 22.11.0 --runner build-01
```

`TOOL` is `node`, `python`, `go`, `java` or `dotnet`. Toolchains are
managed with the CLI or `ghrunner manager`.

## Backups

There are two backups, both encrypted with a passphrase you choose (keep it
somewhere safe: without it the file can't be opened).

| Backup | Holds | Desktop | CLI |
| --- | --- | --- | --- |
| **Profiles** | Your saved accounts' names and logins, never their tokens | **Accounts → Back up profiles** | `ghrunner backup create profiles.grmbackup` |
| **Runner state** (administrator) | Each runner's setup record, roles, and the folder permissions setup changed; never registration credentials | **Health and backup → Backup → Back up runner state** | `ghrunner backup runners state.grmstate` |

To back up the runner state by itself, fill in **Scheduled backup** on the same page, or:

```sh
ghrunner backup schedule /mnt/backups --every 1 --keep 14   # asks for the passphrase
ghrunner backup schedule                                    # shows it; --off ends it
```

It makes the first backup at once, works when nobody is signed in, and deletes only its own
oldest files. The passphrase stays on this computer in a file only administrators can read. Keep
a copy of it elsewhere: nobody can open the backups without it. **Health** reports a backup that
failed.

Restore:

```sh
ghrunner backup restore profiles.grmbackup        # adds missing accounts; then reconnect each with `account rotate ID`
ghrunner backup restore-runners state.grmstate --dry-run
ghrunner backup restore-runners state.grmstate    # brings back lost records of runners still installed here
```

The passphrase is asked with hidden input; in scripts pipe one line with
`--passphrase-stdin`. Restoring never replaces what is already here. A
runner lost together with its computer is not in any backup: set it up again
on the new computer.

**Rotate the database key** (`ghrunner backup rotate-key`) re-encrypts your saved-accounts database with a
new key; tokens and existing backups are unaffected.

## Roles

Without a role, people manage only the runners they set up themselves.
Administrators of the computer give roles to OS users or groups:

| Role | May |
| --- | --- |
| `admin` | Every operation on every runner, roles and the audit trail |
| `operator` | Start, stop, restart, repair, clean, change settings, update, roll back, logs and libraries, on every runner |
| `auditor` | Logs of every runner and the audit trail |
| `viewer` | Listing only (needs no role; recorded for your records) |

Only administrators and the `admin` role add runners for people who hold a
role, share more folders with a runner, or give it the computer's own Docker:
each of these can reach further than the runner itself.

Desktop: **Tools and access → Roles**, or:

```sh
ghrunner access grant operator --user alice
ghrunner access grant auditor --group security
ghrunner access list
ghrunner access revoke operator --user alice
```

On Linux and macOS a role lets a non-administrator approve only this app's
helper, with their own password. On Windows only administrators can approve
it.

## Audit trail

Every change the app makes as administrator is recorded: who asked, when,
what, and the result. The entries form a hash chain, so an edited, missing or
reordered entry shows up.

Desktop: **Tools and access → Audit trail**, or:

```sh
ghrunner audit list --limit 50
ghrunner audit verify               # "ok": true; note the "head" hash somewhere else
ghrunner audit export trail.jsonl   # the entries exactly as recorded
```

## Fleet files

Describe a computer's runners in one JSON or YAML file and let the app make
them match. `defaults` applies to every runner; each entry overrides it.

```yaml
defaults:
  url: https://github.com/ORG
  labels: [build]
  docker: true
runners:
  - name: build-01
  - name: build-02
    labels: [build, gpu]
    folders:
      - {path: /srv/data, access: read}     # access: read or write
prune: false        # true removes managed runners the file does not list
```

Desktop: **Tools and access → Fleet file** opens or writes the file, compares and applies it. Or:

```sh
ghrunner fleet export > fleet.json   # start from the runners you have (JSON; YAML files work too)
ghrunner fleet plan fleet.json       # what apply would add, change, remove or leave
ghrunner fleet apply fleet.json      # asks first; --yes to skip the question
```

What a runner can't change, such as the folder it was adopted from, is a **conflict**,
and the plan says why: `apply` changes nothing until you resolve it. `apply`
uses the saved account for registration tokens, labels and groups.

## Runner groups

For organization runners: a group decides which repositories may use its
runners.

```sh
ghrunner groups list org ORG                                     # group IDs
ghrunner groups add-runner org ORG GROUP_ID RUNNER_ID
ghrunner groups remove-runner org ORG GROUP_ID RUNNER_ID         # back to the default group
ghrunner groups allow-repo ORG GROUP_ID OWNER/REPO
ghrunner groups deny-repo ORG GROUP_ID OWNER/REPO
```

The Desktop can put a new runner in a group, and move one between groups under
**Runners on GitHub**: select the runner, then **Move to runner group**.

## Workflow runs

Desktop: **Workflow runs**, or:

```sh
ghrunner workflow runs OWNER/REPO --status failure
ghrunner workflow dispatch OWNER/REPO build.yml --ref main --input target=staging
ghrunner workflow rerun OWNER/REPO RUN_ID --failed
ghrunner workflow cancel OWNER/REPO RUN_ID
```

Needs a saved account with **Actions** access.

## Runner libraries and packages

Setup installs the system libraries a runner needs. To check or install them
on their own: `ghrunner runner deps --dry-run`, then `ghrunner runner deps`
(Desktop: **Health and backup → Health → Runner libraries**). `ghrunner runner
package download DIRECTORY` fetches and verifies GitHub's official runner archive, for inspection or offline use.

Next: [remove and uninstall](7-remove.md).
