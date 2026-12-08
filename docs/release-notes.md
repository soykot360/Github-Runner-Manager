## GitHub Runner Manager 0.1.0-beta.5

This is the first beta that sets up and removes self-hosted runners. Desktop
and CLI register repository and organization runners on github.com with a
pasted registration token or a saved account, run each one as a dedicated
restricted user, and manage, repair, update and remove it again.

Desktop fixes and additions in this beta:

- **Add runner** is on both Runners and Runners on GitHub. *Add runner with a
  token* opens token mode even when accounts are saved, and saved-account
  setup starts with the account chosen in the top bar.
- Add runner can create a just-in-time runner with a saved account; start at
  boot and ephemeral are turned off for it, and a JIT runner can't continue
  with a pasted token.
- Operations › Runners edits extra read-only and read/write folders in place,
  and turning Docker off also drops rootful mode.
- Recent jobs is off for organization runners, and an unfinished runner on a
  host this version no longer manages can't be resumed; it can still be
  removed from this computer.
- Removal is easy to find and confirmed first: Runners → Actions → Remove…
  separates removing from this computer from unregistering on GitHub, and
  Runners on GitHub → runner → Delete on GitHub… names the runner ID and the
  repository or organization it is deleted from.
- Clone works without a saved account: the review asks for a registration
  token, used once and never saved, and can run the clone as another user.
  Clone and adopt now open their review (before, the review never appeared).
- Adopt offers the existing user, profile and rootless Docker choices of
  `ghrunner runner adopt`, and a busy runner needs explicit consent to cancel
  its job.
- Operations › Health › *Runner libraries* lists the missing runtime packages
  and installs them only after confirmation and OS authorization.

New in the CLI: **`ghrunner manager`**, a keyboard-driven terminal interface
for accounts, adding runners (with a saved account or a registration token),
runners on this computer and on GitHub, and operations. It runs the same
commands as the CLI, shows each change's review first, reads tokens without
echo, works over `ssh -t` and never runs elevated: each change asks for
administrator approval on its own. `ghrunner runner deps --dry-run` lists the
missing runner libraries. Existing commands, flags, JSON output and exit codes
are unchanged.

**Changed since beta.4:** the application now manages repository and
organization runners on github.com only. Enterprise-level runners, GitHub Enterprise Server and
GHE.com are no longer supported: the host field, `--host`, `GHRUNNER_HOST`,
the `enterprise` scope and Enterprise runner groups are gone. Profiles,
runners, fleet files and backups from older versions are kept under their
original host and flagged; nothing contacts that host or is sent to github.com
in its place. See [migration](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/migration.md#from-versions-that-managed-github-enterprise)
for export and safe cleanup.

The Desktop is reorganised around where a change lands: **This computer**
(Runners, Operations), **GitHub** (Runners on GitHub, Repositories,
Organizations, Runner groups) and **Settings** (Accounts, Runner packages,
Application updates). The current GitHub account is always visible in the top
bar and used by every GitHub action. Each local runner has a details view
with access and security controls, toolchains and lifecycle. Stop, Restart,
Don't start at boot and Repair show what they change first and need consent to
cancel a running job. Connecting an account explains each sign-in method and
the permissions it needs; a failed check offers the matching way to sign in
again. The Add runner wizard separates the operating-system user and work
folder from folders, Docker and network, and labels the outbound limit as a
port filter, separate from the inbound SSH and SFTP denial. Dialogs are named
by their heading for screen readers, and tables keep their actions inside the
smallest window.

Stable releases no longer have an Enterprise acceptance job; every remaining
acceptance job must pass for the exact commit.

Rootless Docker keeps working after Ubuntu's latest dbus update, which
installs dbus-broker: the runner user's session bus, like its Docker daemon,
now always uses that user's own runtime folder, even on hosts that set XDG
folders for every user (as GitHub's hosted images do). Run `ghrunner runner
repair NAME` for a rootless Docker runner set up with an earlier version.

Dependency updates: `golang.org/x/crypto` 0.60.0 and
`github.com/sigstore/rekor-tiles/v2` 2.4.9 (with refreshed `genproto`
modules), and the compatible Go module updates of #34.

Packages: Ubuntu 26.04 Desktop and CLI DEBs and tarballs (x64, ARM64);
Fedora 45 Desktop and CLI RPMs (x64, ARM64); macOS 26 Desktop DMGs and CLI
tarballs (Apple Silicon, Intel); a Windows x64 Desktop installer that
includes the CLI, and portable Windows x64 and ARM64 archives. Each release
has SHA-256 checksums, CycloneDX SBOMs per platform, a signed manifest and
keyless build provenance; see
[installation and verification](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md).

Native trust limits: macOS bundles are ad-hoc signed and not notarized, and
Windows packages have no publicly trusted Authenticode signature. Verify the
download with the published SHA-256 checksums and `gh attestation verify`,
then approve the app once as described in [installation](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md).
Keep Gatekeeper and SmartScreen on. This is a prerelease.
