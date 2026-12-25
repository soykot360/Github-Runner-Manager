## GitHub Runner Manager 1.0.0-beta.1

**The whole app is now written in Rust.** The Desktop and the `ghrunner` command look and
work as before, and your runners, accounts and settings stay. This prerelease is the last
step before 1.0.0, so please report anything that behaves differently.

- **Update as usual:** under **Application updates**, or with `ghrunner update install`.
  Running jobs go on, and runners are not touched.
- **Fewer things to install.** The packages bring their own SQLCipher and OpenSSL, so the
  command needs no extra library. The Desktop on Linux uses GTK 3 and WebKitGTK 4.1, which
  the package manager installs with it.
- **Fixed on the way:** links to an organization's runner settings, a review that said "No
  change" when a list became empty, a token that could show when pasted very early, and an
  error in a long dialog that could stay out of view.

Computers you manage from the Desktop can be updated one after another: this version and
0.1.1-beta.12 work together. **Computers → Update all…** updates them.

**How it was tested:** updates from 0.1.1-beta.12 and runners with real jobs on Ubuntu 26.04
(x64). On every other platform the packages are installed, started and removed in CI, but no
real jobs ran there; try it with one runner first.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.12...v1.0.0-beta.1](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.12...v1.0.0-beta.1).

## GitHub Runner Manager 0.1.1-beta.12

**Important fix for Linux computers that also run containers.** In all earlier versions,
removing a runner together with its user could kill database containers on the same
computer: the user could get the same ID (often 999) as the user inside PostgreSQL,
MariaDB or Redis images. Update before you remove a runner. `id -u ghr-NAME` shows a
runner user's ID and `ps -u ID` what runs under it; if containers are listed, jobs of that
runner share their ID, so remove the runner with this version and add it again. [#111](https://github.com/soykot360/Github-Runner-Manager/pull/111)

**Also new since 0.1.1-beta.11:**

- **Results show by themselves.** After every action the section you are in refreshes and
  shows the result, also when the action failed partway. [#111](https://github.com/soykot360/Github-Runner-Manager/pull/111)
- **Rename shows the current name,** so you can see and edit it. The field used to be
  empty. [#111](https://github.com/soykot360/Github-Runner-Manager/pull/111)

Like 0.1.1-beta.11, this prerelease lets you rename runners, wait for a job instead of cancelling it, bring
back a runner GitHub deleted, and hear about problems while the window is closed.

- **Rename a runner.** Choose **Rename…** in its menu, or `ghrunner runner rename`. GitHub
  can't rename a runner, so it is registered again; its files, user and access stay. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- **Wait for the job.** Restart, update, repair and other changes can start when the
  running job finishes; you approve them now. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Notifications.** The app tells you when a runner stops or disk space runs low, also
  with its window closed, and can start when you sign in. Not tested on Windows ARM64,
  where the test machine shows no notifications. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Register again.** A runner GitHub deleted comes back with its files, user and
  settings. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Clean work folder.** Free the disk space jobs left behind. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Proxy, variables and limits.** Give every job variables such as a proxy, and limit
  the runner's processors and memory on Linux. [#107](https://github.com/soykot360/Github-Runner-Manager/pull/107)
- **Force removal.** Removal can go on when a step fails, and lists what it left
  behind. A runner with a damaged record can be removed too. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- **Removed means removed.** A runner whose work folder or user you kept says
  **Removed**, and removing it again clears it from the list. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- **Numbered copies.** With several jobs at the same time, the runner itself becomes
  `NAME-1`, next to `NAME-2`, `NAME-3` and so on. You can keep its name. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- **Force elsewhere.** Saving settings and lowering the number of jobs can cancel a
  running job when you choose it. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)
- **CLI:** `runner scale`, `runner bulk remove`, `runner add --replace` and
  `runner jit --force`; `runner register`, `runner clean`, `--wait`, `--env`, `--cpus` and
  `--memory`. [#106](https://github.com/soykot360/Github-Runner-Manager/pull/106)

Install this version on every computer you manage from the Desktop: different versions
no longer work together, so that no setting is lost. **Computers → Update all…** does it.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.9...v0.1.1-beta.12](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.9...v0.1.1-beta.12).

## GitHub Runner Manager 0.1.1-beta.8

This prerelease brings everyday work to the front: see versions and problems in the
lists, and act on one or many at once.

- **Computers** shows each computer's app version, runners and available updates.
  **Update…** and **Update all…** update the apps and runners together. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- **Runners** shows versions and labels. **Update all…** updates every outdated
  runner; start, stop, restart, labels and removal work on several at once. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- **Accounts** checks every sign-in with **Check sign-ins**. **Runners on GitHub**
  shows versions and changes or deletes several runners, and recent jobs show their
  branch, duration and a link. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- **Plain reasons.** A runner whose status on GitHub is unknown says why. [#104](https://github.com/soykot360/Github-Runner-Manager/pull/104)
- **Old computers.** One whose app is too old to be managed over SSH can be updated
  from **Computers**. [#103](https://github.com/soykot360/Github-Runner-Manager/pull/103)

Opening **Computers** now connects to every saved computer over SSH to read its
versions. Updating a runner restarts it; one that runs a job is left alone unless you
choose to cancel the job.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.7...v0.1.1-beta.8](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.7...v0.1.1-beta.8).

## GitHub Runner Manager 0.1.1-beta.7

This small prerelease updates the desktop framework and fixes a keyboard problem.

- **Wails 3.2.0.** The framework that draws the Desktop window is updated. On
  macOS 26 it fixes windows that could stay blank or show old content. [#100](https://github.com/soykot360/Github-Runner-Manager/pull/100)
- **Keyboard.** **Check again** in **Add runner** keeps the focus in the dialog.
  [#101](https://github.com/soykot360/Github-Runner-Manager/pull/101)

On Ubuntu, updating from beta.6 updates the desktop app and the `ghrunner`
command together when both are installed. If **Application updates** finds nothing
in beta.5 or earlier, choose **Beta and other prereleases** there.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.6...v0.1.1-beta.7](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.6...v0.1.1-beta.7).

## GitHub Runner Manager 0.1.1-beta.6

This prerelease fixes problems with changing and adding runners.

- **More jobs at the same time, and Clone.** Both work for a runner whose user
  has a name of your own; they failed with "user already exists". The new
  runners share that user, so their jobs can read each other's files. [#97](https://github.com/soykot360/Github-Runner-Manager/pull/97)
- **Runners your account can't see.** A runner added with a registration token
  shows as running, with the reason, instead of an HTTP 404 message. Adding
  jobs to it or cloning it asks for a registration token. [#97](https://github.com/soykot360/Github-Runner-Manager/pull/97)
- **Add runner.** Clearing the repository or organization really clears it, and
  a runner group is not kept for another organization. Text boxes turn off the
  system's suggestions and corrections. [#97](https://github.com/soykot360/Github-Runner-Manager/pull/97)
- **App updates.** A beta now looks for the next beta by default; it looked for
  stable releases, found none and said nothing was new. On Ubuntu one update now
  covers the desktop app and the `ghrunner` command. [#99](https://github.com/soykot360/Github-Runner-Manager/pull/99)

If **Application updates** finds nothing in an earlier beta, choose **Beta and
other prereleases** there. This one update still covers only the app you update
from: on Ubuntu, also run `ghrunner update install --channel beta`. To use these
fixes for another computer, update GitHub Runner Manager there too.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.5...v0.1.1-beta.6](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.5...v0.1.1-beta.6).

## GitHub Runner Manager 0.1.1-beta.5

This prerelease redesigns the Desktop to be easier to use and understand.

- **One status, one next step.** Each runner shows one status, such as Ready,
  Running a job or Stopped, and the next action as a button. Everything else is
  on the runner's page: Overview, Jobs, Logs and Settings. [#96](https://github.com/soykot360/Github-Runner-Manager/pull/96)
- **Add a runner in two steps.** Choose where it runs jobs, check what setup
  will do, and set it up. Labels, user, folders, Docker and network are optional
  pages. [#96](https://github.com/soykot360/Github-Runner-Manager/pull/96)
- **Jobs at the same time.** Choose in a runner's **Settings** how many jobs it
  takes at once; the app adds or removes copies of it. [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)
- **Runner updates.** Runners older than the version this app installs show
  **Update available** and an **Update runner…** button. [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)
- **Computers.** Adding one opens a dialog with the SSH address and a name.
  [#95](https://github.com/soykot360/Github-Runner-Manager/pull/95)

**Operations** is now called **Health and backup**. Start at boot, the runner
version, recent jobs and logs moved from the list's menu to the runner's page.

See the [user guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.4...v0.1.1-beta.5](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.4...v0.1.1-beta.5).

## GitHub Runner Manager 0.1.1-beta.4

This prerelease makes it easier to add your other computers.

- **Install over SSH.** When a computer you add does not have GitHub Runner
  Manager, the Desktop offers to install it there, as the command-line tool or
  the desktop app. The package is verified on your computer, sent over SSH and
  checked again before APT installs it. This works on Ubuntu 24.04 and 26.04,
  as root or with `sudo` without a password. [#93](https://github.com/soykot360/Github-Runner-Manager/pull/93)
- **Names.** **Rename…** gives a computer a name of your choice. [#93](https://github.com/soykot360/Github-Runner-Manager/pull/93)
- **Import.** Add computers from your SSH configuration (`~/.ssh/config`)
  without typing their addresses. Your keys are never read. [#93](https://github.com/soykot360/Github-Runner-Manager/pull/93)

See [other computers](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/4-operate.md#other-computers).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.3...v0.1.1-beta.4](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.3...v0.1.1-beta.4).

## GitHub Runner Manager 0.1.1-beta.3

This prerelease manages the runners of your other computers over SSH and
reduces the Desktop to everyday work.

- **Other computers.** Add a Linux or macOS computer under **Computers** by its
  SSH address and choose it in the bar at the top. Runners and Operations then
  act on it: add, start, stop, update, repair and remove runners, logs, health
  and backups. **Update app…** updates GitHub Runner Manager there. It uses your
  own `ssh`, and your GitHub accounts stay on the computer you use. [#89](https://github.com/soykot360/Github-Runner-Manager/pull/89)
- **Simpler Desktop.** Toolchains, fleet files, workflow runs, roles, the audit
  trail, just-in-time serving, runner packages, database key tools, the runner
  groups page and the repository and organization lists are now in the
  `ghrunner` command only. [#89](https://github.com/soykot360/Github-Runner-Manager/pull/89)

Install this version on the other computer too, once; later versions can be
installed from here. Changing runners there needs root or `sudo` without a
password. See [other computers](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/4-operate.md#other-computers).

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.2...v0.1.1-beta.3](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.2...v0.1.1-beta.3).

## GitHub Runner Manager 0.1.1-beta.2

This prerelease gives each runner its own page and keeps the runner list live.

- **Runner pages.** Open a runner to see its jobs, logs, access, toolchains,
  settings and lifecycle in one place. Reconfigure, clone and just-in-time
  serving move there from Operations. [#82](https://github.com/soykot360/Github-Runner-Manager/pull/82)
- **Live list and bulk actions.** The runner list refreshes by itself, and you
  can start, stop or restart several selected runners at once. Each runner
  shows its own result. [#81](https://github.com/soykot360/Github-Runner-Manager/pull/81)
- **Windows toolchains.** Adding and removing toolchains no longer waits 20
  seconds or more per step on computers with many PowerShell modules. [#83](https://github.com/soykot360/Github-Runner-Manager/pull/83)
- **Dependencies.** Update Go and frontend dependencies.

Known limit: leaving a runner's page during a reconfigure or clone hides its
result message; the operation continues.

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.1-beta.1...v0.1.1-beta.2](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.1...v0.1.1-beta.2).

## GitHub Runner Manager 0.1.1-beta.1

This prerelease improves the Desktop layout and runner and account workflows.

- **Zoom and narrow windows.** The Desktop header and navigation reflow instead
  of overlapping, and the runner and account flows are clearer. [#75](https://github.com/soykot360/Github-Runner-Manager/pull/75)
- **Runner packages.** The package page no longer repeats its verification
  detail. [#77](https://github.com/soykot360/Github-Runner-Manager/pull/77)
- **Dependencies.** Update Go and frontend dependencies.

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.

Compare: [v0.1.0-beta.8...v0.1.1-beta.1](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.0-beta.8...v0.1.1-beta.1).

## GitHub Runner Manager 0.1.0-beta.8

This beta comes with a complete user guide and clearer command help.

- **User guide.** [docs/guide](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/README.md)
  walks through installing, connecting GitHub, adding a runner and using it
  in a workflow, daily operation, a health checkup with diagnostics,
  maintenance and removal, for the Desktop app and the CLI side by side.
- **CLI reference.** Every command and flag, generated from the program
  itself so it always matches what `--help` prints:
  [CLI reference](https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/guide/cli-reference.md).
- **Clearer help.** `ghrunner version`, `doctor`, `repos` and `orgs` now
  describe themselves in `ghrunner --help`, and the `ghrunner setup` example
  uses the right form, `ghrunner account connect-gh LOGIN`.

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.
## GitHub Runner Manager 0.1.0-beta.7

This beta keeps headless Linux servers free of desktop packages.

- **The CLI package no longer pulls in GNOME Keyring.** `ghrunner-cli` is
  also the headless server package, and its `Recommends: gnome-keyring` made
  a plain `apt install` or `dnf install` on a server add a desktop stack
  (more than 100 packages on Ubuntu) and a `pam_gnome_keyring` rule. The CLI
  DEB and RPM now only suggest the keyring; the Desktop packages still
  recommend it. A server that needs account commands can add just the
  keyring with `sudo apt install --no-install-recommends gnome-keyring`.

Dependency update: `github.com/go-openapi/runtime` 0.33.6.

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.
## GitHub Runner Manager 0.1.0-beta.6

This beta fixes setting a runner up again, asks less when adding one, saves
disk space on Linux hosts with several runners, and adds Ubuntu 24.04 LTS
packages.

- **Adding a removed runner again works.** Removing a runner but keeping its
  work folder (or its user) left a record that made the next `runner add` of
  the same runner report success without installing or registering anything.
  It is now set up again from the start, and a removal that did not finish is
  refused with a hint to run `remove` again.
- **No work-folder question for the default setup.** A new dedicated runner
  user with the restricted profile always gets
  `/opt/github-runner-manager/work/NAME`, so `ghrunner runner add`,
  `ghrunner manager` and the Desktop no longer ask; they show where it goes.
  Pass `--workspace`, or type a folder in the Desktop, to choose another.
- **One copy of each runner version on Linux.** Runners on the same host now
  share GitHub's runner files (about 650 MB per runner) as hard links to one
  copy per version in `/opt/github-runner-manager/packages`. Root owns the
  shared copy and nobody can change it, so one runner's jobs cannot touch
  another runner's software, and GitHub's self-update keeps working. A version
  is removed when no runner uses it. Existing runners switch at their next
  `ghrunner runner update`.
- **Ubuntu 24.04 LTS packages** next to the 26.04 ones, as
  `ghrunner-*_VERSION_ubuntu2404_ARCH`; the updater picks the package for the
  Ubuntu release it runs on. Ubuntu 22.04 stays unsupported (SQLCipher 3).

Dependency updates: `golang.org/x/sys` 0.51.0, `github.com/go-openapi/loads`
0.25.5 and `github.com/go-openapi/validate` 1.0.4.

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
Keep Gatekeeper and SmartScreen on. This is a prerelease.
