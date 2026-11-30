# Install the Ubuntu development preview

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

Native installer instructions and signing details for Windows and macOS will
accompany verified packages for those platforms. See the [release policy](release-policy.md)
for supply-chain verification requirements.
