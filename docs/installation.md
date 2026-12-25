# Install the preview

Download standalone packages from [GitHub Releases](https://github.com/soykot360/Github-Runner-Manager/releases).
The preview manages repository and organization runners on github.com:
discovery, setup with a registration token or a saved account, restricted
service users, operation and removal, here and on your other computers over
SSH. See the
[capability matrix](runner-capabilities.md) for each platform.

For an installed version, see [application updates](updates.md). To install the
app on another Ubuntu computer from the Desktop, see
[other computers](guide/4-operate.md#other-computers).

## Verify downloads

Use the release's `release-manifest.json`, `manifest.cosign.bundle.json`,
`release-signatures.sigstore.json`, `build-provenance.sigstore.json`, and
`SHA256SUMS`. The manifest records the source commit and every packaged
payload's size and SHA-256 digest.

```sh
repo=soykot360/Github-Runner-Manager
tag=v0.1.1-beta.12    # the release you chose
gh release verify "$tag" --repo "$repo"
cosign verify-blob --bundle manifest.cosign.bundle.json \
  --certificate-identity "https://github.com/$repo/.github/workflows/release.yml@refs/heads/production" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com release-manifest.json
commit=$(gh api "repos/$repo/commits/$tag" --jq .sha)
gh attestation verify release-manifest.json --repo "$repo" \
  --bundle release-signatures.sigstore.json \
  --signer-workflow "$repo/.github/workflows/release.yml" \
  --source-ref refs/heads/production --source-digest "$commit" --deny-self-hosted-runners
gh release verify-asset "$tag" /path/to/downloaded-package --repo "$repo"
```

Compare the chosen file's SHA-256 against the authenticated manifest.
Use `shasum -a 256 FILE` on macOS, `sha256sum FILE` on Linux, or
`Get-FileHash -Algorithm SHA256 FILE` in PowerShell. If you download
every file listed in `SHA256SUMS`, run `sha256sum -c SHA256SUMS` on Linux
or `shasum -a 256 -c SHA256SUMS` on macOS.

## macOS 26

Use the `macos_arm64.dmg` on Apple Silicon, including M4, or
`macos_amd64.dmg` on Intel. Open the DMG, drag **GitHub Runner Manager**
onto the **Applications** shortcut next to it, then eject the image. The Finder window also contains installation instructions. The app is ad-hoc signed and
has no Apple notarization. Check
`codesign --verify --deep --strict "/Applications/GitHub Runner Manager.app"`
after copying. If macOS blocks first launch, verify the release first and use
the per-app **Open Anyway** control under **System Settings → Privacy & Security**.

For the CLI, extract the matching `ghrunner-cli_*.tar.gz`, run
`codesign --verify --strict ghrunner-cli/ghrunner`, and check
`./ghrunner-cli/ghrunner version`. Copy the executable to a directory on your
user PATH if desired. To uninstall, remove the app and the CLI copy.

![The mounted macOS beta DMG in Finder showing the app, Applications shortcut and drag-and-drop instructions](images/macos-dmg-finder.png)

## Ubuntu 26.04 and 24.04 LTS

Choose both DEBs for your Ubuntu release and architecture, `amd64` or `arm64`:
`ghrunner-*_VERSION_ARCH.deb` on Ubuntu 26.04, and
`ghrunner-*_VERSION_ubuntu2404_ARCH.deb` on Ubuntu 24.04. Each links that
release's own SQLCipher 4, GTK 4 and WebKitGTK 6.0. Install the
Desktop and CLI separately or together.

```sh
sudo apt install ./ghrunner-cli_*.deb ./ghrunner-desktop_*.deb   # the files for your release only
ghrunner version
ghrunner doctor
sudo apt remove ghrunner-desktop ghrunner-cli
```

On Ubuntu 24.04 the Desktop DEB also installs an AppArmor profile,
`/etc/apparmor.d/ghrunner-desktop`. It only allows the user namespace WebKit's
sandbox needs, which Ubuntu 24.04 restricts by default; without it the app
stops at launch. The portable 24.04 Desktop tarball has no profile, so use
the DEB there. The CLI needs no profile.

The CLI DEB also works as the standalone headless package. It only suggests
`gnome-keyring`, so a server gets no desktop packages or PAM changes with it;
the Desktop DEB recommends it. Account access requires Secret Service in the
user's session; on a server, add runners with registration tokens instead, or
see [the account vault on servers](guide/1-install.md#linux-the-account-vault). Portable Linux
archives use the matching Ubuntu system libraries. Ubuntu 22.04 is not supported: it ships
SQLCipher 3, and the encrypted state requires SQLCipher 4. Other Debian-based distributions
require separate native validation.

## Fedora 45

Choose both RPMs for your architecture, `amd64` or `arm64`. They are built on
Fedora 45 against its own GTK, WebKitGTK and SQLCipher packages, and CI
installs, starts, reinstalls and removes them on Fedora 45.

```sh
sudo dnf install ./ghrunner-cli_*_fedora45_*.rpm ./ghrunner-desktop_*_fedora45_*.rpm
ghrunner version
ghrunner doctor
sudo dnf remove ghrunner-desktop ghrunner-cli
```

Update with `dnf` from a newer release: the in-app updater supports the
Ubuntu, macOS and Windows packages only and reports Fedora as unsupported.
Other RPM distributions require separate native validation.

## Windows

Open the verified Desktop EXE installer for your architecture, `amd64` or
`arm64`. It installs for your user and includes the CLI. On ARM64 the
installer itself runs under x64 emulation; it installs native ARM64 programs. Start the application from the Start menu. In PowerShell,
run `& "$env:LOCALAPPDATA\Programs\GitHub Runner Manager\ghrunner.exe" version`.
Remove it through **Settings → Apps → Installed apps**.

The portable desktop ZIP and the CLI ZIP need no installation; keep the DLLs
beside the executable. The desktop requires Microsoft Edge
WebView2. Windows builds have no trusted Authenticode signature. Verify the
download before any per-file approval and keep system security controls enabled.

Uninstallation preserves account data and operating system credentials.
Use the app or CLI account removal command to remove a stored profile and
revoke its token in GitHub as appropriate.
