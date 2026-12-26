## GitHub Runner Manager 1.0.1

Two small text fixes since 1.0.0: `repos`, `orgs` and other commands that need an account
no longer suggest a registration token, and `ghrunner toolchain list` shows an empty list
as `null` again. Nothing else in the app changed.

GitHub Runner Manager sets up and manages GitHub Actions self-hosted
runners on Linux, macOS and Windows, from a desktop app or the `ghrunner` command.

- **Add a runner in two steps.** Choose the repository or organization, check
  what setup will do, and set it up. The runner runs as a service, by default
  under its own user.
- **See and control them.** Each runner shows one status and the next step, with
  its jobs, logs and settings on its page. Start, stop, rename, update, repair, clone
  and remove runners, one or several at once, and choose how many jobs run at the same
  time.
- **Jobs come first.** A change can wait until the running job finishes. Bring back a
  runner that GitHub deleted, clean what jobs left behind, and force a removal that fails.
- **Variables and limits.** Give every job variables, such as a proxy, and on Linux limit
  a runner's processor and memory.
- **Hear about problems.** The app stays in the menu bar or tray and tells you when a
  runner stops or disk space or memory runs low.
- **Other computers.** Manage the runners of Linux and macOS computers over your
  own SSH, and update their apps and runners in one step. On Ubuntu the app can also be
  installed there from here.
- **Your accounts stay with you.** GitHub accounts are kept in an encrypted
  database on your computer; another computer gets at most a one-hour token.
- **Verified updates.** Every update is checked against the signed release before
  it is installed. On Ubuntu one update covers the desktop app and the command.

**Coming from a beta:** the whole app is written in Rust since 1.0.0-beta.2 and works as
before. Install 1.0.1 under **Application updates**; your runners,
accounts and settings stay. The beta channel also offers stable releases. Choose
**Stable only** there if you don't want later betas.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

**How it was tested:** every package is installed, started and removed on its
platform in CI. Runners with real jobs were tested on Ubuntu 26.04 (x64) only. On Fedora,
macOS, Windows and ARM64 Linux they last ran with 0.1.1-beta.2, before the rewrite in
Rust; try it there with one runner first.

Packages: Ubuntu 26.04 and 24.04 LTS Desktop and CLI DEBs and tarballs (x64,
ARM64);
Fedora 45 Desktop and CLI RPMs (x64, ARM64); macOS 26 Desktop DMGs and CLI
tarballs (Apple Silicon, Intel); Windows Desktop installers (x64,
ARM64) that include the CLI, and portable Windows x64 and ARM64 archives. Each release
has SHA-256 checksums, CycloneDX SBOMs per platform, a signed manifest and
keyless build provenance; see
[installation and verification](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md).

Native trust limits: macOS bundles are ad-hoc signed and not notarized, and
Windows packages have no publicly trusted Authenticode signature. Verify the
download with the published SHA-256 checksums and `gh attestation verify`,
then approve the app once as described in [installation](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md).
Keep Gatekeeper and SmartScreen on.
