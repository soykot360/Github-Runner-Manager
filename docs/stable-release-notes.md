## GitHub Runner Manager 1.4.3

The same app as 1.4.2, built again after the repository started with a clean history. Releases before
1.4.3 are no longer available.

New in 1.4.2:

- **Security update** of `zbus`, the library for notifications, the keyring and the tray icon on
  Linux (RUSTSEC-2026-0740). Another program on the same bus could cut the app off from it or make
  it use up memory. Windows and macOS are not affected.
- An account no longer keeps showing "Sign-in failed" after you replaced its token or App key.

New in 1.4.1:

- The sidebar no longer calls a stable version a "Development preview". It shows the version.
- **Security update:** the tray icon on Linux also uses the fixed `zbus` (RUSTSEC-2026-0724), so
  another program of the same user can no longer stop it. No data was exposed.

New in 1.4.0:

- **Copies follow their runner.** When a runner takes several jobs at the same time, a change of
  its settings, user, labels or cleaning schedule now reaches its copies `NAME-2`, `NAME-3` and so
  on too.
- **No more waiting for other computers.** After sleep or a change of network, a dead SSH
  connection is noticed within seconds and replaced, and lists show changes sooner.
- **Security update** of `zbus`, the library for notifications and the keyring on Linux
  (RUSTSEC-2026-0724). Another program of the same user could cut the app off from them until it
  was restarted. No data was exposed.
  Windows and macOS are not affected.

Install it on every computer you manage: a version before 1.4 refuses to change a runner that has
copies from here.

New in 1.3.0:

- **Change everything later.** Whatever you chose when you added a runner can be changed under
  its **Settings**, in any combination: repository, labels, user, work folder, profile, no,
  rootless or rootful Docker, folders, network, limits, and one job or many. Bigger changes
  show a review first.
- **Actions for users.** Edit the profile, Docker and network of all runners of a user
  together, or move one of them to another user.
- **All computers at the top.** Choose it to see the runners of every computer at once.
- **Edit a computer.** Its address can be changed as well as its name.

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
- **Variables and limits.** Give every job variables, such as a proxy, and on Linux and
  Windows limit a runner's processor and memory.
- **Hear about problems.** The app stays in the menu bar or tray and tells you when a
  runner stops or disk space or memory runs low.
- **Other computers.** Manage the runners of Linux, macOS and Windows computers over your
  own SSH, and update their apps and runners in one step. On Ubuntu and Windows the app can
  also be installed there from here.
- **Your accounts stay with you.** GitHub accounts are kept in an encrypted
  database on your computer; another computer gets at most a one-hour token.
- **Verified updates.** Every update is checked against the signed release before
  it is installed. On Ubuntu one update covers the desktop app and the command.

**Coming from a beta:** the whole app is written in Rust since 1.0.0-beta.2 and works as
before. Install 1.4.3 under **Application updates**; your runners,
accounts and settings stay. The beta channel also offers stable releases. Choose
**Stable only** there if you don't want later betas.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

**How it was tested:** every package is installed, started and removed on its
platform in CI. A runner with a real job was set up, restarted and removed on Ubuntu
26.04 (x64), Ubuntu 24.04 (x64, ARM64), macOS 26 (Apple Silicon, Intel), Windows Server
2025 (x64) and Windows 11 (ARM64). That included the website limit on Ubuntu 24.04, the memory
limit on Windows, and Docker on Windows Server. Fedora had no real job since the rewrite in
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
