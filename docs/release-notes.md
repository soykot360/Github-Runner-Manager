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
