# Application updates

Desktop **Application updates** and **About → Check for Updates** use the
public GitHub Releases feed. On macOS the native **Help** menu also opens a
check. The stable channel accepts stable releases. The beta channel accepts
stable, alpha, beta, and release candidates. Choose manual checks or automatic
checks every six or 24 hours while Desktop is running, also with its window closed. Checks require internet
access and use no account credentials.

1. Check for an update and review its platform, size, signatures and notes.
2. Choose **Install update**. The app downloads the package, verifies it,
   replaces the installed version and restarts. Local state and credential
   vault entries stay in place.

| Installed copy | What happens |
| --- | --- |
| macOS Desktop | Replaces the bundle in Applications or your personal Applications folder. Run the app from one of those folders, with permission to write to it. |
| macOS CLI | Replaces the running executable in place. |
| Ubuntu DEB | APT installs the verified package built for this Ubuntu release (26.04 or 24.04). Ubuntu asks for administrator approval. |
| Ubuntu portable | Replaces the running executable in place. |
| Windows installer | Runs the verified installer silently for your user. The CLI in that folder updates Desktop with it. |
| Windows portable | Replaces the executables and DLLs together. |

A failed replacement restores the previous version, except on the Ubuntu DEB
path where APT manages the package state. Windows keeps replaced files in
`.ghrunner-previous` beside the application until the next update.

Automatic checks only report an available release. Installation starts when you
choose it because it restarts the app and can require administrator approval.

**Download only** saves the verified package to a directory you select. Choose a
local filesystem with hard link support. If the file already exists, choose
another directory or use **Verify downloaded package** to authenticate it against
its own immutable release. A newer release does not affect this check. To
install a saved package yourself, see [Installation](installation.md).

## Other computers

**Computers** shows the app version of every computer you manage over SSH and checks
once, when you open it, whether an update is available. **Update…** updates one of
them and **Update all…** all of them.
Each computer finds the newest release on the channel chosen here, verifies it
itself and installs it, together with the desktop app if a Linux computer has
both. If the app there is too old for that, this computer verifies the version you
use here and installs it there over SSH (Ubuntu 24.04 and 26.04). It needs root or `sudo` without a password there. See
[other computers](guide/4-operate.md#other-computers).

## Command line

```sh
ghrunner version
ghrunner update preferences
ghrunner update preferences set beta 24
ghrunner update check --channel beta
ghrunner update install --channel beta
ghrunner update download ~/Downloads --channel beta
ghrunner update verify ~/Downloads/PACKAGE --channel beta
```

The CLI offers the CLI package and prints JSON. Desktop offers the Desktop
package. When GitHub rate-limits its release API, the app can check the public release
feed and verify the immutable tag, advertised digests, signatures, and build
provenance. If that fallback cannot establish the release, try again when the
API limit resets or use the GitHub Releases installation instructions.
A missing or invalid release proof blocks package selection, download and installation.
The app checks the immutable release and annotated tag, Fulcio identities
for the release and native-build workflows, repository and source commit,
the Cosign signature, build attestation, package type, and digest. It also
checks the signed size and verifies the downloaded bytes before publishing
the local file. Older versions and conflicting previously verified revisions
are rejected. The operating system's own security controls still apply.
