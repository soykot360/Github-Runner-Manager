# Changelog

## Unreleased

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
