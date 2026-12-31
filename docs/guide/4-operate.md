# 4. Operate runners

[User guide](README.md) › Operate runners

Everything here works on runners this app set up (or [adopted](3-add-runner.md#more-ways-to-add-runners)).
Changes ask for administrator approval. People who are not administrators
manage only the runners they set up, unless an administrator gives them a
[role](6-maintain.md#roles).

## See your runners

**Desktop:** **Runners** lists every runner on the chosen computer with:

| Column | Shows |
| --- | --- |
| **Service** | **Running**, **Running a job**, **Stopped** or **Not installed**, and whether it starts at boot |
| **GitHub** | **Online**, **Busy** (running a job), **Offline** or **Not registered**, as GitHub reports it. Without a chosen account it says **Choose an account** |

**Users** below the list shows every operating-system user that runs jobs here and the
runners under it. Numbered copies of one runner are one entry, such as
`build-1 to build-4 (4)`.

The list refreshes by itself: after every change, and otherwise at least every 30
seconds with a few runners and less often with many. **Refresh** reads it at once.

A runner whose setup did not finish says **Setup did not finish. Retry or
remove it** under its name: choose **Finish setup…**, or remove it.

**CLI:**

```sh
ghrunner runner list                    # every runner: settings, setup steps and service state, as JSON
ghrunner runner list --github           # also GitHub's online and busy state (needs an account)
ghrunner monitor --format csv           # one line per runner: service running, GitHub status, busy, problem
```

The `service` part of each runner in `runner list` reads like
`{"installed": true, "running": true, "start_at_boot": true, "busy": false}`.

## Other computers

The Desktop can manage the runners of your other Linux, macOS and Windows
computers over SSH, such as a laptop or a server without a screen.

1. Make sure `ssh ADDRESS` from this computer signs in with a key and asks
   nothing. Ports, keys and jump hosts come from your SSH configuration.
2. In the Desktop open **Computers** and choose **Add computer**. Enter the
   address (`laptop`, `user@host` or `ssh://user@host:2222`) and, if you like, a
   name, then choose **Add**. Or choose **Import from SSH configuration…** and pick from the computers named
   in `~/.ssh/config`. Only their names are read, never your keys.
3. If the computer does not have GitHub Runner Manager yet, the Desktop offers
   to install it: the command-line tool for a server, or the desktop app. This
   works on Ubuntu 24.04 and 26.04, as root or with `sudo` without a password.
   The release is verified on this computer, sent over SSH, checked again there
   and installed with APT, in the same version as here. On Windows the installer puts both
   in the programs of the user who signs in. On Fedora and macOS,
   install it there yourself first; the CLI is enough. After an import, choose
   **Install…** in the list.
4. Choose **Use**, or choose it in the bar at the top. **Runners** and **Health
   and backup** now act on it: add, start, stop, update, repair, remove, logs, health and backups.
   **All computers** in the same bar shows the runners of every computer at once under
   **Runners**; choose a name to open that runner on its computer.

![All computers: the runners of every computer in one list](images/runners-all.png)

**Actions → Edit…** changes the name and the address of a computer later.

![Computers: add, import, and choose the computer to manage](images/computers.png)

The list shows for every computer the app version and whether an update is
available, how many runners it has and what they are doing, and how many of them
can be updated. Opening **Computers** connects to each computer in the list once
to read this; **Refresh** reads it again.

**Update…** in a row, or **Update all…** above the list, opens one dialog with every
app and runner that can be updated. Clear what you want to leave as it is, then
choose **Update selected**. Computers are updated side by side, one failure doesn't
stop the others, and a runner that is running a job is left unchanged unless you
choose to cancel running jobs. The app on
this computer restarts to update, so that stays under **Application updates**.

The name is optional, and **Actions → Rename…** changes it. It is shown only
in this app; the connection keeps using the address.

Changing runners there needs root, or an account that can run `sudo` without a
password; otherwise you can only look. To allow only what this app
needs once it is installed, add this on the other computer with `sudo visudo -f
/etc/sudoers.d/ghrunner-remote`:

```text
USER ALL=(root) NOPASSWD: /usr/bin/ghrunner helper --socket *, /usr/bin/ghrunner --system-update *, /usr/bin/ghrunner-desktop --runner-helper --socket *, /usr/bin/ghrunner-desktop --system-update *
```

Your GitHub accounts stay on this computer. Adding or removing a runner sends
the other computer one registration or removal token, valid for an hour.

To update the app there, open **Computers** and choose **Actions → Update app…**: it
finds the newest release on the channel you chose here, verifies it on that computer
and installs it, together with the desktop app if a Linux computer has both.

| Message | What to do |
| --- | --- |
| **is not a known SSH host yet** | Run `ssh ADDRESS` once in a terminal and accept its key |
| **refused the SSH sign-in** | Set up key-based sign-in for that address |
| **does not have GitHub Runner Manager** | Choose **Check connection** under **Computers** and install it |
| **is too old** | Choose **Check connection** under **Computers** and install the update (Ubuntu 24.04 and 26.04; elsewhere update it there once) |
| **needs administrator rights on that computer** | Connect as root or allow `sudo` as above |

## Runner status

Each runner in **Runners** has one status, from its service and from GitHub:

| Status | Meaning | What to do |
| --- | --- | --- |
| **Ready** | Connected and waiting for jobs | Nothing |
| **Running a job** | Busy | Stopping, restarting or repairing it now cancels the job, so the app asks first |
| **Running** | The service runs, but GitHub's side is unknown | Choose an account that can manage its repository or organization |
| **Stopped** | Takes no jobs | **Start…** |
| **Not connected** | The service runs, but GitHub reports it offline | See [diagnostics](5-diagnostics.md) |
| **Just in time** | Gets a new registration for each job | Serve jobs with `ghrunner runner jit NAME` |
| **Not on GitHub** | GitHub no longer has it: it deletes a runner that stays offline for long, and an administrator can delete one | [**Register again…**](#register-again) |
| **Service missing** | Registered, but its service is gone | **Repair…** |
| **Not set up** | Setup did not finish | **Finish setup…**, or remove it |
| **Removed** | Removed, but its work folder or user was kept | [Remove it again](7-remove.md#remove-a-runner) to delete them or clear the entry, or set it up again |
| **Record damaged** | The app can't read what it saved about this runner | [Remove it](7-remove.md#when-removal-fails) and set it up again |
| **Needs attention** | Something else is wrong; the reason is below the status | Follow the reason shown |

To find runners in a long list, search by name, repository or organization, user, label or
status, and choose a status or **Update available** beside the search. Runners you selected
stay selected when a filter hides them; the bar above the list counts those. The box in the
heading selects every runner the search and filter leave, also those on other pages. Choose a
column heading to sort by it. Search, filter and order stay until the app closes.

Ctrl (⌘ on a Mac) with 1 to 6 opens a page of the menu, and with F goes to its search.

## Runner details

Select a runner's name (Desktop) to open its page. **Stop…** (or **Start…**),
**Restart…** and **Edit labels** are at the top; the rest is in tabs:

| Tab | Shows |
| --- | --- |
| **Overview** | **Registration and service**: target, service, GitHub status and ID, labels, runner version. **User and files**: the runner's user, the other runners of that user, its folders. **Access and limits**: profile, Docker, the outbound limit, variables and limits. **Usage**: **Measure usage** reads the processor, memory and disk the runner and its job use now, without Docker containers (`ghrunner runner usage NAME`). **Security controls**: each control as checked on its computer |
| **Jobs** | Jobs it ran recently in its repository, or in the 10 most recently changed repositories of its organization; search them or choose a result. **Look further back** reads up to 100 workflow runs |
| **Logs** | Recent service and runner logs, secrets removed; reading them needs administrator approval. **Show lines with** keeps the lines with your words, up to 2,000 lines are read, and **Save to a file…** keeps them |
| **Settings** | [Jobs at the same time](#run-several-jobs-at-the-same-time), [labels, access, variables and limits](#change-settings-in-place), clone; **Maintenance**: start at boot, [rename](#rename-a-runner), [change user](#change-the-user-of-a-runner), [register again](#register-again), [clean work folder](#free-disk-space), repair, runner version and the last setup step by step; removal |

![Runner details: overview](images/runner-details.png)

CLI equivalents:

```sh
ghrunner runner logs NAME               # service log and the runner's own diagnostics (--lines 500 for more)
ghrunner runner jobs OWNER/REPO NAME    # recent jobs it ran (--runs 50 to scan more workflow runs)
ghrunner runner inspect repo OWNER/REPO RUNNER_ID   # GitHub's view; the ID is in `runner list --github`
```

## Start, stop and restart

Desktop: the button or the **Actions** menu in the runner's row, or the runner's page.

![A runner's Actions menu](images/runners-menu.png)

| Desktop | CLI | What happens |
| --- | --- | --- |
| **Start…** | `ghrunner runner start NAME` | Starts the service; the runner goes online |
| **Stop…** | `ghrunner runner stop NAME` | Stops the service; GitHub shows it offline. Nothing is removed |
| **Restart…** | `ghrunner runner restart NAME` | Stop and start |
| **Don't start at boot…** / **Start at boot…** | `ghrunner runner disable NAME` / `ghrunner runner enable NAME` | Whether the service starts with the computer |

Each Desktop action shows what it changes before it runs.

**A running job is protected.** Stop, restart, repair, update and removal
refuse while the runner is running a job, or when the app can't tell. The
Desktop then lets you choose:

- **Wait until the job finishes, then go ahead** (`--wait`): you approve now, and
  the change follows as soon as the runner is free. **Stop waiting** (Ctrl-C in
  the CLI) leaves everything as it is.
- **Cancel the running job and continue** (`--force`).

Labels and the runner group change on GitHub at once, also when the rest of the settings waits.
Removing, renaming and registering again can't wait, because their tokens
expire after an hour. `--dry-run` shows whether a job is running without changing
anything:

```sh
ghrunner runner stop NAME --dry-run
ghrunner runner restart NAME --wait
```

![Stop: what it changes, and the running job](images/runner-stop.png)

## Labels

Labels decide which jobs a runner takes. The built-in labels
(`self-hosted`, OS, architecture) always stay.

```sh
ghrunner runner reconfigure NAME --labels linux-build,gpu    # replaces the custom labels
```

In the Desktop: **Edit labels** in the runner's menu or details. Both need a
saved account, and both change the runner's [copies](#run-several-jobs-at-the-same-time) too.

## Change settings in place

Everything you chose when you added a runner can change later. `reconfigure`
changes only what you pass; the runner keeps its name. Its
[copies](#run-several-jobs-at-the-same-time) get the same settings.

```sh
ghrunner runner reconfigure NAME --dry-run                   # current and new settings, and what the change does
ghrunner runner reconfigure NAME --docker                    # add rootless Docker (--docker=false removes it)
ghrunner runner reconfigure NAME --read /srv/data --write /srv/out   # replaces the folder list
ghrunner runner reconfigure NAME --no-folders                # removes every extra folder
ghrunner runner reconfigure NAME --outbound web              # only DNS, HTTP and HTTPS out
ghrunner runner reconfigure NAME --outbound sites:registry.npmjs.org,*.example.com   # only GitHub and these websites
ghrunner runner reconfigure NAME --start-at-boot=false
ghrunner runner reconfigure NAME --group builders            # organization runners
ghrunner runner reconfigure NAME --env HTTPS_PROXY=http://proxy:3128 --env NO_PROXY=localhost   # replaces the variables
ghrunner runner reconfigure NAME --no-env                    # removes every variable
ghrunner runner reconfigure NAME --cpus 2 --memory 4096      # at most 2 processors and 4 GiB; 0 is no limit
ghrunner runner reconfigure NAME --profile standard --docker-rootful      # the computer's own Docker
ghrunner runner reconfigure NAME --profile restricted --docker-rootful=false   # back to rootless Docker
ghrunner runner reconfigure NAME --workspace /data/work      # another work folder
ghrunner runner reconfigure NAME --url https://github.com/OWNER/OTHER     # another repository or organization
ghrunner runner reconfigure NAME --ephemeral                 # one job, then unregister
```

Desktop: open the runner, then **Settings**. It has the same choices as **Add runner**.
Saving restarts the service, so while a job runs you choose whether to wait for it or cancel
it. Bigger changes show a review first: **Review changes**, then **Apply**.

- **Repository, one job or many, automatic updates**, and leaving just-in-time mode register
  the runner again under its name, with your account or with a token from the settings page.
  In another repository or organization it gets a new runner ID, and its name must be free
  there. If GitHub refuses, the runner keeps its old registration
  and works on. Such a change can't wait for a job, because the token lasts one hour.
- **Work folder** and **user**: the new one starts empty, and the old one is deleted if setup
  made it.
- **Profile, rootful Docker and outbound network** belong to the user, so runners that share a
  user change them together: see [below](#edit-what-a-user-may-do). Leaving rootless Docker
  deletes its containers, images and volumes.

- **Variables** are given to every job. The runner itself also uses `HTTPS_PROXY`,
  `HTTP_PROXY` and `NO_PROXY`, so this is how a runner works behind a proxy; you
  can set them when you add it, too. Every job can read them and they are saved in
  plain text: put secrets in GitHub's secrets.
- **Outbound network** can be limited to web ports, or on Linux to the websites you
  list. GitHub's own are always open: `github.com`, `*.github.com`,
  `*.githubusercontent.com`, `ghcr.io`, `*.ghcr.io` and `*.blob.core.windows.net`, where it
  keeps logs, caches and artifacts (others can use that one too). The runner's user then
  reaches nothing but this computer; a small proxy, a service of its own, passes on what
  goes to a listed website. Jobs get the proxy variables, so programs that ignore them,
  SSH and name lookups don't work. It needs the Restricted profile and doesn't go together
  with Docker. A refused website is
  answered with a 403 that names it, and noted in
  `journalctl -u io.github.soykot360.runner-websites`: add it to the list there if a job
  needs it.
- **Limits** are for the runner and its jobs together, on Linux and Windows. A job that
  needs more memory is ended; on Windows it gets an error. Containers of the runner's own
  (rootless) Docker count too. Those of the computer's own Docker run outside the service
  and aren't limited. Runners that share a user share the sum of their limits for
  containers. macOS has no limit for a service as a whole.

Only the name has [its own command](#rename-a-runner).

### Edit what a user may do

Runners under one user share its profile, Docker access and outbound network. In the Desktop:
**Runners → Users on this computer → Actions → Edit access…**. It changes them for every runner
of that user together, after a review. **Move NAME to another user…** is in the same menu.

![Edit access: the profile, Docker and network of every runner of a user](images/user-access.png)

```sh
ghrunner runner edit-user ghr-build --profile standard --docker-rootful --dry-run
ghrunner runner edit-user ghr-build --profile standard --docker-rootful --yes
```

## Rename a runner

GitHub can't rename a runner, so the app registers it again under the new name
and removes the old one. Its files, work folder, user, folder and Docker access and
toolchains stay. GitHub gives it a new runner ID, and earlier jobs keep the old name.

Desktop: **Rename…** in the runner's **Actions** menu, or on its page under
**Settings → Maintenance**. Change the name, choose **Review**, then **Rename runner**.

```sh
ghrunner runner rename NAME NEW --dry-run
ghrunner runner rename NAME NEW --yes
```

- The service restarts, so a running job is protected. **Force** (`--force`) cancels
  it, and goes on if GitHub doesn't remove the old name.
- Without a saved account you paste two one-hour tokens from GitHub: a registration
  token and a removal token.
- The runner's user keeps its name, for example `ghr-NAME`.
- The label that is the runner's own name changes with it, and the review says so. Workflows
  that ask for the old label have to change too; those that use other labels don't notice.

## Change the user of a runner

A runner can move to another operating-system user, for example so that several runners
work under one. Its registration, labels, settings and toolchains stay, and GitHub needs no
token.

Desktop: **Change user…** in the runner's **Actions** menu, or on its page. Choose a user
that already runs other runners, a new one, or any other existing user, then **Next** to see
what changes, and **Move runner**.

![Change user: users that already run runners, or a new one](images/runner-user.png)

```sh
ghrunner runner change-user NAME USER --dry-run
ghrunner runner change-user NAME USER --yes            # an existing user
ghrunner runner change-user NAME USER --create --yes   # a new dedicated user
```

- Runners of one user share its folder access, Docker access and login and outbound rules. So
  the profile, the outbound limit and rootful Docker must be the same; otherwise the move is
  refused before anything changes.
- The work folder is made again, empty. A runner whose work folder existed before setup can't
  move.
- A user that setup created is deleted with its home folder when its last runner leaves.
- The service restarts, so a running job is protected: wait for it, or cancel it with `--force`.
- The [copies](#run-several-jobs-at-the-same-time) of a runner move with it; a copy can also move
  alone.
- If the move stops halfway, **Repair…** (`ghrunner runner repair NAME`) finishes it.

## Register again

GitHub deletes a runner that has been offline for long, and an administrator can
delete one there. The runner then says **Not on GitHub**. Registering it again
keeps its name, files, work folder, user, access and settings. If GitHub refuses, for
example because of a mistyped token, the runner stays as it was.

Desktop: **Register again…** in the list or on the runner's page. Without an account you
paste a registration token.

```sh
ghrunner runner register NAME --dry-run
ghrunner runner register NAME --yes
```

## Free disk space

Jobs leave checkouts, downloaded actions and temporary files in the work folder.
Cleaning deletes them and keeps the tool cache, the registration and all settings;
the next job makes a fresh checkout. The service stops meanwhile.

Desktop: **Clean work folder…** in the runner's **Actions** menu, or under **More** for
several runners.

```sh
ghrunner runner clean NAME --dry-run     # what it deletes and keeps
ghrunner runner clean NAME --yes --wait  # after the running job
```

To clean by itself, set **Scheduled cleaning** under **Settings**, or:

```sh
ghrunner runner clean-schedule NAME 7   # every 7 days; 0 ends it
```

The computer then starts a protected copy of the program every hour, also when nobody is signed
in. While a job runs it looks again an hour later. The audit trail shows each cleaning.

A work folder that existed before setup, or that another runner uses too, is never cleaned;
on Windows only the default work folder is.

## Run several jobs at the same time

A GitHub runner takes one job at a time. To run more, the computer needs more
runners with the same labels; GitHub gives each waiting job to a free one.

Desktop: open the runner, then **Settings → Jobs at the same time**. Enter a
number from 1 to 16 and choose **Review change**. The app adds copies named
`NAME-2`, `NAME-3` and so on, each with its own work folder, and
[renames](#rename-a-runner) the runner itself to `NAME-1`. Clear that choice to
keep its name. A lower number removes the highest-numbered copies, with their work
folders, and unregisters them. A copy that is running a job is not
removed unless you choose **Force**, which cancels the job and goes on if a step fails.

- The copies run as the same user as the runner, so they can read each other's
  files. To separate one, [change its user](#change-the-user-of-a-runner).
- The copies share the computer's processor, memory and disk, so raise the
  number in small steps.
- Without a saved account, adding asks for a registration token, removing for a
  removal token, and renaming for both.
- Copies follow the runner: a change under its **Settings**, a move to another user, new
  labels or a new cleaning schedule reaches all of them. The review lists what each copy
  gets. A copy keeps its name, its work folder and a user of its own.
- The copies change first and the runner itself last. If one fails, the rest stay as they were;
  make the same change again to go on.
- A change you make on a copy stays on that copy until you change the runner itself.
- Copies are found by their name, target, group and labels. Start, stop and update each of
  them, or select several in the list. A fleet file lists every runner by itself.
- Adding, removing and renaming may ask for administrator approval for each runner; a change of
  settings asks once.

```sh
ghrunner runner scale NAME 4 --dry-run   # NAME-1 to NAME-4: what it adds and renames
ghrunner runner scale NAME 4 --yes       # --keep-name leaves NAME as it is
ghrunner runner scale NAME-1 2 --yes     # removes NAME-4 and NAME-3
```

### Follow the waiting jobs

The number can also follow the jobs. **Settings → Follow the waiting jobs** adds copies while
jobs wait for this runner's labels, up to **The most runners**, and removes copies that are idle
after fewer were enough for a while. It looks about every half minute at the runner's
repository, or every minute at the 10 most recently changed repositories of its organization.

```sh
ghrunner runner autoscale NAME --min 1 --max 4 --idle 10
```

It works as long as the app or this command runs, and asks for administrator approval once.
Stopping it leaves the copies as they are. It needs a saved account; with a GitHub App it ends
after an hour, because the App's token does.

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

Desktop: a runner older than the version this app installs says **Update
available** in the list and on its page. Choose **Update…** there, or **Update all…**
above the list for every one of them. **Computers → Update all…** does it for
the runners of all your computers. A runner can also
update itself; without a chosen account the app can't see that, so check its
version on GitHub first: the offered version could then be the older one. To pick another version, use
**Change runner version…** in the runner's **Settings**; **Roll back to …**
appears there after an update.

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
ghrunner runner bulk restart --all              # start, stop, restart, enable, disable, repair, update, clean or remove
ghrunner runner bulk update build-01 build-02 --version latest
```

One administrator approval covers them all; each runner is changed and
recorded on its own, and one failure does not stop the others. Desktop:
select the runners in **Runners**, then choose **Start…**, **Stop…**, **Restart…** or
**Update runner…** above the list. **More** has start at boot, repair, clean work folder, labels
and **Remove…**. **Runners on GitHub** has labels and **Delete on GitHub…** for several
runners. A running job is only cancelled when you choose that in the
dialog; you can also wait for the jobs, one runner after the other.

Next: [health check and diagnostics](5-diagnostics.md).
