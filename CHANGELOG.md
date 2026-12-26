# Changelog

## [Unreleased]

## [1.0.1] - 2026-12-26

### Fixed

- Without an account, `repos`, `orgs` and other commands that need one no longer suggest a
  registration token, which can't help there.
- `ghrunner toolchain list` shows an empty list as `null` again, as before 1.0.0.

## [1.0.0] - 2026-12-26

The first stable release: 1.0.0-beta.2 with updated dependencies. A stable version looks for
updates on the stable channel unless you chose one.

## [1.0.0-beta.2] - 2026-12-26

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

## [0.1.1-beta.12] - 2026-12-25

### Changed

- After every action the Desktop refreshes the section you are in by itself and shows the
  result, also when the action failed partway, and again while the service and GitHub catch
  up. This covers the runner list and page with recent jobs, **Runners on GitHub**,
  **Computers** and **Health**. [#111](https://github.com/soykot360/Github-Runner-Manager/pull/111)

### Fixed

- **Linux:** deleting a runner's user could kill processes in containers. Setup gave the
  user the first free system ID, often 999, which database images such as PostgreSQL,
  MariaDB and Redis use too, and the removal ended every process with that ID. It now ends
  only processes outside containers, and new users get an ID from 500 to 899 that nothing
  uses. All earlier versions are affected. [#111](https://github.com/soykot360/Github-Runner-Manager/pull/111)
- **Rename…** starts with the runner's current name instead of an empty field, and the
  terminal manager shows it. Renaming an account shows the GitHub login an empty name
  stands for. [#111](https://github.com/soykot360/Github-Runner-Manager/pull/111)

## [0.1.1-beta.11] - 2026-12-25

There is no 0.1.1-beta.10 release: `production` moved on before it was published.

### Added

- **Rename…** gives a runner a new name here and on GitHub, in the Desktop, the terminal
  manager and with `ghrunner runner rename`. Its files, work folder, user, access and
  toolchains stay. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- Removal can be forced: it cancels a running job, goes on when a step fails and lists
  what it left behind. The Desktop offers it after a failure, also for several runners at
  once. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- A runner whose saved record is damaged can be removed. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- `ghrunner runner scale NAME JOBS` sets the number of jobs at the same time, and
  `ghrunner runner bulk remove` removes several runners. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- Adding a runner can replace one that already has its name on GitHub (**Replace a runner
  that already has this name on GitHub**, `--replace`). [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- Stop, restart, repair, update, roll back, clean and saving settings can wait for the
  running job and then go ahead (**Wait until the job finishes**, `--wait`). [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Register again…** brings back a runner that GitHub deleted, with its files, user and
  settings (`ghrunner runner register`). Such a runner says **Not on GitHub**. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Clean work folder…** deletes what jobs left to free disk space, also for several runners
  (`ghrunner runner clean`). [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- Variables for every job, such as a proxy, and processor and memory limits (Linux), when
  adding a runner and later (`--env`, `--cpus`, `--memory`). [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- The Desktop notifies you when a runner stops or disk space or memory runs low, shows
  problems in its menu bar or tray icon, and can start when you sign in. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Copy logs** in the Desktop. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- Saving settings in the Desktop, lowering the number of jobs and `runner jit` can cancel a
  running job when you choose it. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)

### Changed

- A dialog for a runner with a job waits for the job unless you choose to cancel it. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- With several jobs at the same time the runner itself is renamed to `NAME-1`, next to its
  copies `NAME-2`, `NAME-3` and so on. Clear the choice, or pass `--keep-name`, to keep its
  name. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- Lowering the number of jobs works without an account, with a removal token. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)

### Fixed

- A removed runner whose work folder or user was kept says **Removed** instead of **Not set
  up**, and removing it again clears its entry. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- Changing the version of a runner that had updated itself keeps the version **Roll back**
  needs. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- Screen readers read the results of a change to several runners as a list. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)

## [0.1.1-beta.9] - 2026-12-25

### Added

- The Desktop has an icon in the menu bar (macOS), notification area (Windows) or top bar
  (Linux). Closing the window keeps the app running there; **Quit** in the icon's menu ends
  it. Linux desktops that show no such icons still quit when the window closes. [#105](https://github.com/soykot360/Github-Runner-Manager/pull/105)

### Changed

- Opening the Desktop again on Windows and Linux shows the running window instead of
  starting a second copy. [#105](https://github.com/soykot360/Github-Runner-Manager/pull/105)
- The window can be as small as 600 × 400, starts no larger than the screen, and tables use
  the whole width of large monitors. [#105](https://github.com/soykot360/Github-Runner-Manager/pull/105)

### Fixed

- On Windows no console window opens beside the Desktop; closing it ended the app. [#105](https://github.com/soykot360/Github-Runner-Manager/pull/105)
- Long errors, labels and names no longer stretch table rows: they show two lines and
  **Show all**. [#105](https://github.com/soykot360/Github-Runner-Manager/pull/105)

## [0.1.1-beta.8] - 2026-12-25

### Added

- **Computers** shows the app version, available updates and runners of every
  computer. **Update…** and **Update all…** update the apps and runners of one or all
  of them in one step. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- The runner list shows each runner's version and labels, and **Update all…** updates
  every outdated runner. Start, stop, restart and update for the selected runners are
  buttons above the list, and **Stop…** is in each row. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- Change labels of, or remove, several runners at once, also in **Runners on GitHub**.
  Logs, recent jobs, start at boot, version change and rollback open from a runner's
  menu in the list. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- **Check sign-ins** in **Accounts** tests every account and offers **Sign in again…**
  where one fails. **Runners on GitHub** shows runner versions, and recent jobs show
  their branch, duration and a link to GitHub. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)

### Fixed

- The runner list says in plain words why a runner's status on GitHub is unknown, such as
  an account that isn't an admin, an expired sign-in or no connection. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- A computer whose GitHub Runner Manager is too old to be managed over SSH can be
  updated from the Desktop: **Check connection** and **Update app…** under
  **Computers** offer it. It had to be updated there by hand. [#103](https://github.com/soykot360/Github-Runner-Manager/pull/103)

## [0.1.1-beta.7] - 2026-12-24

### Changed

- Update Wails, which draws the Desktop window, to 3.2.0. On macOS 26 it fixes
  windows that could stay blank or show old content. [#100](https://github.com/soykot360/Github-Runner-Manager/pull/100)

### Fixed

- Checking a runner setup again from the keyboard keeps the focus in the Add runner
  dialog. [#101](https://github.com/soykot360/Github-Runner-Manager/pull/101)

## [0.1.1-beta.6] - 2026-12-24

### Fixed

- Raise the **jobs at the same time** of, or clone, a runner whose user was
  created under a name of its own: the new runners share that user instead of
  failing with "user already exists". [#97](https://github.com/soykot360/Github-Runner-Manager/pull/97)
- Show a runner that the chosen account can't see, such as one added with a
  registration token, as running instead of needing attention with an HTTP 404
  message; adding jobs to it or cloning it asks for a registration token. [#97](https://github.com/soykot360/Github-Runner-Manager/pull/97)
- In **Add runner**, clearing the repository or organization no longer leaves the
  earlier one in the URL or brings it back, and a runner group chosen for one
  organization is not kept for another. Text boxes no longer offer the system's
  own suggestions and corrections. [#97](https://github.com/soykot360/Github-Runner-Manager/pull/97)
- A beta looks for updates on the beta channel until you choose one; it used the
  stable channel, which has no releases yet, and found nothing. [#99](https://github.com/soykot360/Github-Runner-Manager/pull/99)
- On Ubuntu, updating the Desktop or the CLI updates both when both are
  installed, in one step. [#99](https://github.com/soykot360/Github-Runner-Manager/pull/99)

## [0.1.1-beta.5] - 2026-12-24

### Added

- Show **Update available** on runners older than the version this app installs,
  with an **Update runner…** button in the list and on the runner's page. [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)
- Choose how many **jobs at the same time** a runner takes in its **Settings**:
  the app adds or removes copies of it. [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)
- Give another computer a name while adding it by its SSH address. [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)

### Changed

- Redesign the desktop app to be easier to use. [#96](https://github.com/soykot360/Github-Runner-Manager/pull/96)
  - **Runners** shows one status per runner (Ready, Running a job, Stopped,
    Needs attention…) and the next action as a button.
  - **Add runner** takes two steps, with the recommended settings filled in;
    labels, user, folders, Docker and network are optional pages.
  - A runner's page has four tabs: Overview, Jobs, Logs and Settings.
  - **Computers** starts with the list; adding one opens a dialog.
  - **Operations** is now **Health and backup**, and the look is lighter.
- Bring the documentation and its pictures up to date. [#94](https://github.com/soykot360/Github-Runner-Manager/pull/94)

### Fixed

- Copies of a runner with a long name get a user each instead of the same
  shortened one. [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)

## [0.1.1-beta.4] - 2026-12-24

### Added

- Install GitHub Runner Manager on another Ubuntu 24.04 or 26.04 computer from
  **Computers**, as the command-line tool or the desktop app, when it is not
  there yet. [#93](https://github.com/soykot360/Github-Runner-Manager/pull/93)
- Give another computer a name of your choice with **Rename…**. [#93](https://github.com/soykot360/Github-Runner-Manager/pull/93)
- Import computers from your SSH configuration (`~/.ssh/config`). [#93](https://github.com/soykot360/Github-Runner-Manager/pull/93)

## [0.1.1-beta.3] - 2026-12-24

### Added

- Manage the runners of other Linux and macOS computers from the Desktop, over
  your own SSH connection. Add one under **Computers**, then choose it in the
  bar at the top to add, control, update and remove its runners. **Update app…**
  updates GitHub Runner Manager itself there. GitHub accounts stay on the
  computer you use. [#89](https://github.com/soykot360/Github-Runner-Manager/pull/89)

### Changed

- Simplify the Desktop: toolchains, fleet files, workflow runs, roles, the
  audit trail, just-in-time serving, runner packages, database key tools, the
  runner groups page and the repository and organization lists are now in the
  `ghrunner` command only. [#89](https://github.com/soykot360/Github-Runner-Manager/pull/89)

## [0.1.1-beta.2] - 2026-12-23

### Added

- Open each runner on its own page, with its jobs, logs, access, toolchains,
  settings and lifecycle. Reconfigure, clone and just-in-time serving move
  there from Operations. [#82](https://github.com/soykot360/Github-Runner-Manager/pull/82)
- Keep the runner list up to date by itself, and start, stop or restart
  several selected runners from it. [#81](https://github.com/soykot360/Github-Runner-Manager/pull/81)

### Fixed

- Add and remove toolchains on Windows without the delay of 20 seconds or more
  per step seen on computers with many PowerShell modules. [#83](https://github.com/soykot360/Github-Runner-Manager/pull/83)
- Show each runner's own result when a bulk action fails for some of them.
  [#81](https://github.com/soykot360/Github-Runner-Manager/pull/81)

### Changed

- Update Go and frontend dependencies.

## [0.1.1-beta.1] - 2026-12-22

### Fixed

- Keep the desktop shell usable at high zoom and narrow window widths, and
  clarify runner and account flows. [#75](https://github.com/soykot360/Github-Runner-Manager/pull/75)
- Remove repeated runner-package verification copy while keeping the detail
  in the page subtitle. [#77](https://github.com/soykot360/Github-Runner-Manager/pull/77)

### Changed

- Update Go and frontend dependencies.

## 0.1.0-beta.5 to 0.1.0-beta.8 - 2026-12-09 to 2026-12-11

See the [GitHub releases](https://github.com/soykot360/Github-Runner-Manager/releases).

## 0.1.0-beta.4 - 2026-12-04

- Install verified updates from Desktop and with `ghrunner update install`,
  without a manual installation step. Replacements that fail are rolled back,
  except for DEB packages managed by APT.
- Select the portable package for Windows x64 folders that were not installed
  by the installer.

## 0.1.0-beta.3

- Verify updates via public GitHub release metadata when the anonymous REST
  API quota is exhausted.
- Update transitive Go dependencies, including Sigstore, TUF, OpenAPI and
  gRPC Gateway.

## 0.1.0-beta.2

- Connect a named GitHub CLI account and host without persisting a second
  credential. Add opt-in device authorization for configured OAuth Apps.
- Simplify token validation, copy permission recommendations, rename profiles,
  and choose a default account in Desktop or CLI.
- Search visible repositories and organizations when selecting a runner target.

## 0.1.0-beta.1

- Add drag-and-drop macOS installation with a Finder layout.
- Guide GitHub Cloud PAT connection and verify selected scope access.
- Check, download and verify published application updates in Desktop and CLI.

## 0.1.0-alpha.1

- Add original application artwork and native icons, signed release metadata,
  and standalone portable Windows ARM64 Desktop and CLI packages.
- Encrypt and restore portable GitHub profile metadata through the desktop
  Accounts view or the CLI. Reconnect credentials from the OS vault after
  restoring profiles on a different machine.
- Document the preview's capabilities, build prerequisites, and release gates.
- Include secret scanning in pull request CI.
- Update the desktop font to Plex Sans 2.0.0 and update WebSocket and
  native Go runtime dependencies. Use Pflag 1.1.0 for CLI flag parsing.
- Use Node.js 26 LTS for frontend builds and verify pinned SQLCipher
  4.20.0-1 packages for Windows x64 and ARM64.
- Check for dependency updates daily and require both pull-request and
  production validation for automated dependency merges.

[0.1.1-beta.1]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.0-beta.8...v0.1.1-beta.1
[0.1.1-beta.2]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.1...v0.1.1-beta.2
[0.1.1-beta.3]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.2...v0.1.1-beta.3
[0.1.1-beta.4]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.3...v0.1.1-beta.4
[0.1.1-beta.5]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.4...v0.1.1-beta.5
[0.1.1-beta.6]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.5...v0.1.1-beta.6
[0.1.1-beta.7]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.6...v0.1.1-beta.7
[0.1.1-beta.8]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.7...v0.1.1-beta.8
[1.0.1]: https://github.com/soykot360/Github-Runner-Manager/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/soykot360/Github-Runner-Manager/compare/v1.0.0-beta.2...v1.0.0
[1.0.0-beta.2]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.12...v1.0.0-beta.2
[0.1.1-beta.12]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.11...v0.1.1-beta.12
[0.1.1-beta.11]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.9...v0.1.1-beta.11
[0.1.1-beta.9]: https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.8...v0.1.1-beta.9
