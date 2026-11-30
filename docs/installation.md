# Install the development preview

## Ubuntu 26.04

The Ubuntu packages install the Desktop and CLI separately. Find a successful
`production` push run with **Attest preview artifacts** in the
[CI workflow](https://github.com/soykot360/Github-Runner-Manager/actions/workflows/ci.yml).
The bundles expire after seven days. Choose `preview-binaries-ubuntu-26.04`
for Ubuntu 26.04 x64 or `preview-binaries-ubuntu-26.04-arm` for Ubuntu 26.04 ARM64
when the matching bundle includes the packages.

Download into a new empty directory with GitHub CLI. Set `RUN_ID` to that
verified production run and `PLATFORM` to its matching bundle label.

```bash
repo=soykot360/Github-Runner-Manager
gh run download "$RUN_ID" --repo "$repo" --name "preview-binaries-$PLATFORM"
sha=$(gh run view "$RUN_ID" --repo "$repo" --json headSha --jq .headSha)
sha256sum --check SHA256SUMS
for package in ./*.deb; do
    gh attestation verify "$package" --repo "$repo" \
        --signer-workflow "$repo/.github/workflows/ci.yml" \
        --source-ref refs/heads/production --source-digest "$sha" \
        --deny-self-hosted-runners
done
```

Continue after all checks pass. Install the package or packages you need, using
the appropriate command in the download directory.

```bash
sudo apt install ./ghrunner-cli_*.deb
sudo apt install ./ghrunner-desktop_*.deb
```

Run `ghrunner version` and `ghrunner doctor` for a CLI smoke test. Start
**GitHub Runner Manager** from your application launcher as your normal user.
Use [the Desktop and CLI guide](usage.md) to connect a GitHub profile.
Profile operations require an unlocked Secret Service in the user session.

The portable Linux archives use the same Ubuntu runtime libraries. Verify
their attestations with the same options and follow the dependencies listed
in the extracted `INSTALL.txt`.

To replace a preview build, download and verify its successor, then run the
same install commands with the newer packages. Package removal preserves
local profiles and vault data.

```bash
sudo apt remove ghrunner-cli ghrunner-desktop
```

## macOS 26

Use `preview-binaries-macos-26` for Apple Silicon or
`preview-binaries-macos-26-intel` for Intel when the matching CI bundle
contains a DMG and CLI archive. Verify the DMG and archive with the GitHub
attestation command above and use `shasum -a 256 -c SHA256SUMS` for checksums.
Open the verified DMG and move **GitHub Runner Manager.app** to Applications.
The app and CLI carry ad-hoc signatures. The preview is neither
Developer ID signed nor Apple-notarized. If macOS blocks the app after
verification, follow Apple's per-app approval instructions where allowed by
your device's policy. [Apple's safe app-opening guide](https://support.apple.com/en-us/102445)

Extract the verified CLI archive into a user-owned directory.
Run `./ghrunner-cli/ghrunner version`
from the parent directory. A verified update can replace the app bundle or
the whole CLI directory. Removing those files preserves your local profiles
and Keychain entries.

## Windows x64

Use the `preview-binaries-windows-2025` CI bundle when it contains the x64
installer and portable archive. Verify the installer or archive with the
GitHub attestation command above. In PowerShell use
`Get-FileHash -Algorithm SHA256 -LiteralPath <file>` to compare its digest
with `SHA256SUMS`.

The preview installer uses the current Windows user's Programs folder and
adds a Start menu shortcut. The portable archive contains both executables
and their runtime libraries. Keep the DLLs beside the executables. If the
Desktop runtime is missing, install Microsoft Edge WebView2 from Microsoft's
distribution site. Open PowerShell in the application directory and run
`.\ghrunner.exe version` to check the CLI.

The installer and executables ship without a trusted Authenticode signature.
SmartScreen and Smart App Control may warn or block them. Keep Windows
protections enabled and follow your device's software policy.
[Microsoft SmartScreen documentation](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)

Close the Desktop application before installing a newly verified build over
the current one. To uninstall, use Windows Installed Apps or remove the
extracted portable directory. Profiles remain in local app data and
Credential Manager. Windows ARM64 packages require separate verification.
