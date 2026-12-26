## GitHub Runner Manager 1.0.0-beta.2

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

Compare: [v0.1.1-beta.12...v1.0.0-beta.2](https://github.com/soykot360/Github-Runner-Manager/compare/v0.1.1-beta.12...v1.0.0-beta.2).
