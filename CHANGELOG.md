# Changelog

## [Unreleased]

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

[1.0.1]: https://github.com/soykot360/Github-Runner-Manager/releases/tag/v1.0.1
