## GitHub Runner Manager: github.com runners only, redesigned Desktop

**Changed:** the application now manages repository and organization runners
on github.com only. Enterprise-level runners, GitHub Enterprise Server and
GHE.com are no longer supported: the host field, `--host`, `GHRUNNER_HOST`,
the `enterprise` scope and Enterprise runner groups are gone. Profiles,
runners, fleet files and backups from older versions are kept under their
original host and flagged; nothing contacts that host or is sent to github.com
in its place. See [migration](migration.md#from-versions-that-managed-github-enterprise)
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

## GitHub Runner Manager beta

The desktop interface now fills the whole window in light and dark themes,
including around dialogs and menus. Theme can follow the system or stay light
or dark. Repository and organization pickers stay inside the window, search by
owner or name and show visibility. Large tables page and filter, dialogs fit
small windows and keep keyboard focus, and long names wrap instead of
overflowing.

Application updates can now use GitHub’s public release feed when its
anonymous API quota is exhausted. Update checks still verify the immutable
release, annotated tag, package digests and signatures. This preview also
includes the reviewed Go dependency upgrades from Dependabot.

Connect an existing GitHub CLI session or validate a personal access token
without supplying a repository first. Profiles support local names and a
default account. Runner inventory can search repositories and organizations
visible to the selected account. Browser device authorization is available
to deployments with a configured GitHub OAuth App.

The macOS DMG includes an Applications shortcut, a Finder layout and
installation instructions. Desktop includes a fine-grained and classic PAT
permission guide, resource-specific read-only access validation, and signed
application update checks. The CLI provides equivalent access probes and
verified update checks, downloads and file verification. Desktop **Install
update** and `ghrunner update install` verify and install a release without a
manual installation step. Versions before this one need one manual upgrade.

Use the desktop or CLI to manage GitHub Cloud profiles, discover repositories,
organizations and runners, check the encrypted local database, back up profile
metadata, and stage verified official GitHub runner packages.

Install the package for your operating system and CPU. See the
[installation and verification instructions](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md).
Ubuntu 26.04 has Desktop and CLI DEBs for x64 and ARM64. macOS 26 has
Desktop DMGs and CLI tarballs for Apple Silicon and Intel. Windows x64 has
a Desktop installer that includes the CLI and separate portable downloads.
Windows ARM64 currently has portable desktop and CLI archives.

macOS bundles are ad-hoc signed and lack Apple notarization. Windows
application binaries and installers lack trusted Authenticode signatures.
Verify the keyless release signatures and checksums before installing.
Windows bundles include the OpenSSL runtime identified in their native SBOMs.
Review the official [OpenSSL advisories](https://openssl-library.org/news/vulnerabilities/)
for that component.

Runner registration, running GitHub jobs, runner removal, native services,
and privilege isolation are outside the preview's verified capabilities.
The preview supports staging official runner packages for inspection.
