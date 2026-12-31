# Changelog

## [Unreleased]

## [1.4.3] - 2026-12-31

### Changed

- The repository starts again with a clean history. The app itself is the same as 1.4.2.

## [1.4.2] - 2026-12-31

### Fixed

- An account could keep showing "Sign-in failed" after its token or App key was replaced.

### Security

- Linux: `zbus` 6.10.0 (RUSTSEC-2026-0740). Another program on the same bus could cut the app off
  from D-Bus or make it use up memory. Windows and macOS are not affected.

## [1.4.1] - 2026-12-28

### Fixed

- The sidebar called every version a "Development preview", also the stable ones. It now shows
  the version. The command's help and the package descriptions said it too.

### Security

- On Linux the tray icon also uses the fixed `zbus` now (RUSTSEC-2026-0724), so another program of
  the same user can no longer stop it.

## [1.4.0] - 2026-12-28

### Added

- The copies of a runner that takes several jobs follow it: a change of its settings, user, labels
  or cleaning schedule reaches `NAME-2`, `NAME-3` and so on too, with one review and one
  administrator approval. This includes the profile, Docker and network they share.
  `ghrunner runner reconfigure`, `change-user` and `clean-schedule` do the same.

### Changed

- Another computer needs 1.4.0 too before a runner with copies can be changed there.

### Fixed

- After sleep or a change of network, a call to another computer could hang for up to 45 seconds.
  A dead connection is now noticed within 5 seconds and replaced, and reading has a time limit.
- The list of runners asked GitHub about one runner after another before it showed anything. It
  asks about several at once.
- A computer that answers slowly could keep its list old while changes were made.
- On Windows, a change could stop with "Access is denied" when the app read the runner's record at
  the same moment.

### Security

- On Linux, another program of the same user could cut the app off from desktop notifications and
  the keyring until it was restarted (RUSTSEC-2026-0724 in `zbus`). No data was exposed. The tray
  icon still uses an older `zbus`, for which there is no fix yet; there, only the icon can stop
  responding.

## [1.3.0] - 2026-12-27

### Added

- Everything chosen when a runner is added can be changed later under its **Settings**, in any
  combination: repository or organization, labels, one job or many, just in time, automatic
  updates, user, work folder, profile, no, rootless or rootful Docker, folders, network, variables
  and limits. A change that does more than restart the service is reviewed first.
  `ghrunner runner reconfigure` and the terminal manager do the same.
- **Actions** for each user under **Users on this computer**: edit the profile, Docker access and
  outbound network of all its runners together, or move one of them to another user.
  `ghrunner runner edit-user USER` does it from the command line.
- **All computers** in the bar at the top shows the runners of every computer at once under
  **Runners**.
- **Edit…** under **Computers** changes the address of a computer as well as its name.

### Changed

- The list with the runners of all computers moved from **Computers** to **Runners**.
- A fleet file can also change the repository, user, work folder, profile and registration settings
  of a runner. These were conflicts before.

### Fixed

- A work folder directly on a drive, such as `D:\work`, was refused.

## [1.2.0] - 2026-12-27

### Added

- Filters beside the search: runners by status or available update, runners on GitHub by
  status, computers by what they need, and recent jobs by result.
- A search for users, computers and the runners on them, recent jobs, the lines of a log, and
  a long list of computers to import from the SSH configuration.
- The runners list sorts by every column, and its search, filter and order are kept until the
  app closes.
- **Jobs** can look further back, up to 100 workflow runs, and also shows the jobs of an
  organization's runner, from its 10 most recently changed repositories. So does
  `ghrunner runner jobs ORG NAME`.
- **Logs** reads up to 2,000 lines and saves them to a file.
- **Browse…** beside every folder field for this computer.
- **Workflow runs** lists the runs of a repository, and starts, cancels and repeats them.
- **Tools and access** has what only the command line could do before: tools for jobs, roles,
  the audit trail, and all runners of a computer in one fleet file.
- Ctrl or ⌘ with 1 to 8 opens a page, and with F goes to its search.
- The Desktop can also watch the runners of your other computers, every five minutes over SSH,
  and tells when one can't be reached.
- **Alerts elsewhere** sends problems to a webhook (Slack, Microsoft Teams, Discord or any
  service that takes JSON) and by e-mail.
- **Computers** also manages Windows computers through their OpenSSH server, and installs the app
  there.
- **Computers** lists the runners of all computers in one table with its own search, filter and
  order.
- **Usage** on a runner's page, and `ghrunner runner usage NAME`: the processor, memory and disk
  the runner and its job use now.
- **Scheduled cleaning** of a runner's work folder (`ghrunner runner clean-schedule NAME DAYS`)
  and **Scheduled backup** of the runner state (`ghrunner backup schedule FOLDER`). Both work when
  nobody is signed in.
- **Language** at the top of the window: English, or Bangla in Latin letters. What the app's core
  and GitHub write (reviews, steps, errors, logs) and the command line stay English.
- Steps of a runner on Windows can use Docker (`--docker-rootful`, Standard
  profile). GitHub runs container jobs on Linux only.
- A runner on Linux can be limited to GitHub and the websites you list
  (`--outbound sites:registry.npmjs.org,*.example.com`).
- Processor and memory limits also work on Windows, and on Linux they include the containers of
  a runner's own (rootless) Docker.
- **Follow the waiting jobs** adds copies of a runner while jobs wait for its labels and removes
  them when they are idle, between a least and a most number, while the app or
  `ghrunner runner autoscale NAME` runs. The Desktop also serves just-in-time jobs.

### Changed

- Calls to one computer share an SSH connection for a minute, so pages of other computers open
  several times faster. OpenSSH on Windows doesn't support this.
- **Search runners** also finds a runner by its user, labels and status, and every search takes
  several words in any order. Selected runners that a filter hides are counted beside the
  actions, which still apply to them.
- **Select all** in the runners list selects every runner the search and filter leave, not only
  those on the page, as **Runners on GitHub** already did.
- Renaming a runner also changes the label that is its own name. The review says so first,
  because workflows that ask for the old label have to change too.

### Fixed

- On Windows the audit trail was never written, and every change to a runner ended with an
  error after it had worked.
- On Windows the suggested user name could be longer than the 20 characters Windows takes, so
  setting up a runner whose name has more than 16 characters failed.
- Opening the saved accounts sometimes failed with *SQL logic error* when the app did two things
  at once right after it started.
- Setting up a restricted runner on Ubuntu failed with *Missing privilege separation directory*
  when nobody had signed in over SSH since the computer started.

## [1.1.0] - 2026-12-27

### Added

- **Change user…** (`ghrunner runner change-user`) moves a runner to another user: one that
  already runs other runners with the same profile, outbound limit and rootful Docker, any
  other existing user, or a new one. The registration, labels and settings stay, and it needs
  no token from GitHub.
- **Runners** shows every user and the runners under it, with numbered copies as one entry.
- **Add runner**, **Clone** and **Adopt** list the users that already run runners, so another
  runner can join one of them. A user with a different setup can't be chosen, and says why.

### Changed

- A runner added in the Desktop or in `ghrunner manager` starts with its own name as an extra
  label, which you can change or remove.
- The copies of a runner that takes several jobs at the same time always run as the user of
  that runner. Copies set up earlier keep their own users; **Change user…** moves them.
- The page of a runner is arranged in parts: registration and service, user and files, access
  and limits, and security controls.

### Fixed

- **Labels and startup**, **User and work folder** and **Folders, Docker, network and limits**
  in **Add runner**, and every way to connect an account, had no way back.
- In a low window, the first or last actions of a long menu were outside the window.

## [1.0.1] - 2026-12-26

### Fixed

- Without an account, `repos`, `orgs` and other commands that need one no longer suggest a
  registration token, which can't help there.
- `ghrunner toolchain list` shows an empty list as `null` again, as before 1.0.0.

## 1.0.0 - 2026-12-26

The first stable release: 1.0.0-beta.2 with updated dependencies. A stable version looks for
updates on the stable channel unless you chose one.

## 1.0.0-beta.2 - 2026-12-26

There is no 1.0.0-beta.1 release: its Fedora packages came with a leftover folder, and the
release check refused them.

### Changed

- The whole application is rewritten in Rust: the command line, the Desktop and its
  interface. It looks and works the same, with the same commands, files, accounts and
  services, and takes over from an installed version as an ordinary update.
- The packages bring their own SQLCipher and OpenSSL. The CLI needs no extra library any
  more, and the Desktop on Linux uses GTK 3 and WebKitGTK 4.1.

### Fixed

- Links to the runner settings of an organization led to pages that don't exist.
- The terminal manager's review said "No change" when a list, such as labels or folders,
  became empty.
- A token pasted right when the terminal asked for it could be shown.
- After an account was removed, the keyboard focus could get lost.
- Changed settings, such as variables, folders or limits, reached a running runner on Linux and
  Windows only after its next restart. Saving or repairing now restarts it.
- Turning off **Start at boot** in a runner's settings had no effect on Linux. Changed from the
  runner's menu or with `ghrunner runner enable` and `disable`, it was not saved, so a later
  repair or update could undo it.
- `ghrunner fleet apply` took a runner whose setup had stopped partway for finished.
- A removed runner no longer keeps shared toolchains in use or passes them on to a new runner
  of the same name, and a toolchain rollback that failed can be tried again.
- People with a role other than `admin` ask an administrator to add runners, to share more folders
  and to give a runner the computer's Docker. Steps with administrator rights in folders that belong
  to somebody else got stricter checks.
- `ghrunner toolchain remove` said it was done when no such version was installed; it now names the
  installed ones. Java versions can be installed, repaired and removed by their full name.
- On Windows a removed runner's service could still be there for a moment, so adding the same
  runner again at once could fail. Removal now waits until it is gone.
- A just-in-time runner waited for ever once GitHub stopped accepting its credential.
- Failures that went unreported: restoring folder access on macOS, reading a runner's variables
  and handing over a new password on Windows, and looking up a user for the outbound limit.
- An error in a long Desktop dialog, such as **Removal didn’t finish**, is now scrolled into
  view. Before, it could sit below the visible part of the dialog.

[1.4.1]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.4.1
[1.4.0]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.4.0
[1.3.0]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.3.0
[1.2.0]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.2.0
[1.1.0]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.1.0
[1.0.1]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.0.1
