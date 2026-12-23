# Changelog

## Unreleased

- Install verified updates from Desktop and with `ghrunner update install`,
  without a manual installation step. Replacements that fail are rolled back,
  except for DEB packages managed by APT.
- Select the portable package for Windows x64 folders that were not installed
  by the installer.
- Add and remove toolchains on Windows without the delay of 20 seconds or more
  per step seen on computers with many PowerShell modules.

## [0.1.1-beta.1] - 2026-12-22

### Fixed

- Keep the desktop shell usable at high zoom and narrow window widths, and
  clarify runner and account flows. [#75](https://github.com/soykot360/Github-Runner-Manager/pull/75)
- Remove repeated runner-package verification copy while keeping the detail
  in the page subtitle. [#77](https://github.com/soykot360/Github-Runner-Manager/pull/77)

### Changed

- Update Go and frontend dependencies.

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
