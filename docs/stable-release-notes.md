## GitHub Runner Manager 1.0.0

The first stable release. It sets up and manages GitHub Actions self-hosted
runners on Linux, macOS and Windows, from a desktop app or the `ghrunner` command.

- **Add a runner in two steps.** Choose the repository or organization, check
  what setup will do, and set it up. The runner runs as a service, by default
  under its own user.
- **See and control them.** Each runner shows one status and the next step, with
  its jobs, logs and settings on its page. Start, stop, rename, update, repair, clone
  and remove runners, and choose how many jobs run at the same time.
- **Other computers.** Manage the runners of Linux and macOS computers over your
  own SSH. On Ubuntu the app is installed or updated there from here.
- **Your accounts stay with you.** GitHub accounts are kept in an encrypted
  database on your computer; another computer gets at most a one-hour token.
- **Verified updates.** Every update is checked against the signed release before
  it is installed. On Ubuntu one update covers the desktop app and the command.

**Coming from a beta:** install it under **Application updates**; your runners,
accounts and settings stay. The beta channel also offers stable releases. Choose
**Stable only** there if you don't want later betas.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

**How it was tested:** every package is installed, started and removed on its
platform in CI. Runners with real jobs were last tested on Fedora, macOS, Windows
and ARM64 Linux with 0.1.1-beta.2; later versions ran them on Ubuntu 26.04 (x64)
only. On the other platforms, try it with one runner first.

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
