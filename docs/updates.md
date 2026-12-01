# Application updates

Desktop **Application updates** and **About → Check for Updates** use the
public GitHub Releases feed. On macOS the native **Help** menu also opens a
check. The stable channel accepts stable releases. The beta channel accepts
stable, alpha, beta, and release candidates. Choose manual checks or automatic
checks every six or 24 hours while Desktop is open. Checks require internet
access and use no account credentials.

1. Check for an update and review its platform, size, signatures and notes.
2. Choose **Download update** and select a directory. The app saves the file
   only after verification succeeds. Choose a local filesystem with hard link
   support. If the file already exists, choose another directory or use
   **Verify downloaded package** to select and authenticate it against its
   own immutable release. A newer release does not affect this check.
3. Install the verified package manually using the native instructions.
   On Mac, quit the current app before copying its replacement. On Windows,
   run the x64 installer or replace the ARM64 portable files as a set. On
   Ubuntu, install the verified DEB with APT. Preserve your local state and
   credential vault entries. [Installation](installation.md)

## Command line

```sh
ghrunner version
ghrunner update preferences
ghrunner update preferences set beta 24
ghrunner update check --channel beta
ghrunner update download ~/Downloads --channel beta
ghrunner update verify ~/Downloads/PACKAGE --channel beta
```

The CLI offers the CLI package and prints JSON. Desktop offers the Desktop
package. When GitHub rate-limits its release API, the app can check the public release
feed and verify the immutable tag, advertised digests, signatures, and build
provenance. If that fallback cannot establish the release, try again when the
API limit resets or use the GitHub Releases installation instructions.
A missing or invalid release proof blocks package selection and download.
The app checks the immutable release and annotated tag, Fulcio identities
for the release and native-build workflows, repository and source commit,
the Cosign signature, build attestation, package type, and digest. It also
checks the signed size and verifies the downloaded bytes before publishing
the local file. Older versions and conflicting previously verified revisions
are rejected. The operating system's own security controls still apply.
