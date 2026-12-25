# Dependency maintenance

The developer build tracks Go 1.27.5 and Node.js 26.15.1 LTS, which bundles
npm 11.21.3. CI reads the Go version from `go.mod` and uses the exact Node.js
version in its workflows. Run `go mod verify`, then use `npm ci --ignore-scripts`
in `desktop/ui` to install the locked frontend dependencies. Follow the
[developer guide](development.md) for the native SQLCipher and WebView prerequisites.

Dependabot checks the Go module, frontend npm lockfile, macOS Python packaging
requirements and GitHub Actions daily on
`production`. Coupled dependencies (`@playwright/test` with the pinned
Playwright container digest, and `github.com/wailsapp/wails/v3` with
`@wailsio/runtime`) are excluded from standalone Dependabot version bumps so
they never desynchronize. Instead, the daily **Toolchain version review**
workflow compares build selections against official upstream releases and
proposes a verified single-commit `ci/toolchain-*` pull request whenever safe
compatible updates exist for Go, Node.js LTS, Playwright and its container,
Wails, the official GitHub Actions runner, macOS and MSYS2 SQLCipher, Go
security and SBOM tools, Cosign, or the Ubuntu and Fedora container digests
pinned in `.github/scripts/ci.sh`. Windows CI
pins SQLCipher 4.20.0-1 on x64 and ARM64 and verifies its package checksum
and distribution signature before installation.

## Automated rebase and squash policy

The **Dependency maintenance** workflow reviews same-repository PRs from
GitHub's verified `dependabot[bot]` and `github-actions[bot]` (`ci/toolchain-*`)
identities whenever CI or CodeQL succeeds for them or for `production`, and on
a 30-minute schedule, which GitHub often delays by hours. It requires a single GitHub-signed bot commit,
verifies every modified file as data against strict structural and line-level
allowlists, cross-checks upstream release tags, tarballs, OCI container indexes
and SHA-256 digests, enforces approved SPDX licenses, and rejects npm lifecycle
scripts, tampered `go.sum` hashes, `replace` directives, or executable workflow
edits.

When an eligible PR falls behind `production`, a scheduled run rebases at most
one PR onto the current `production` tip and dispatches CI, CodeQL and Privacy
so macOS runners do not contend. Once both `CI passed` and `CodeQL` succeed for
the exact PR head and `production` itself is green, the workflow squash-merges
the PR through the protected GitHub merge API, dispatches validation on the
new `production` commit and deletes the merged branch. Automatic merges wait while
`docs/release-notes.md` names a version that is not published yet and while
**Package release** runs, because a release publishes only from the tip it was
built from. Major upgrades, new direct Go dependencies, unapproved
licenses, and any unverified or out-of-policy changes stay open for maintainer
review. Application releases follow the separate [release policy](release-policy.md).

Use `fix(deps)` for shipped runtime and security fixes that warrant a patch
release. Use `ci` or `chore` for build and development tooling updates that
do not change the product version. Record user-visible changes in
[Unreleased](../CHANGELOG.md#unreleased) and apply the release acceptance
criteria before publishing.
