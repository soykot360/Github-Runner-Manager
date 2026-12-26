# Dependency maintenance

The developer build tracks Rust 1.100.1 and Node.js 26.15.1 LTS, which bundles
npm 11.21.3. CI reads the Rust version from `Cargo.toml` and uses the exact Node.js
version in its workflows. `Cargo.lock` pins every Rust package with its checksum;
build with `--locked`. Use `npm ci --ignore-scripts` in `desktop/ui` to install the
locked frontend dependencies. Follow the [developer guide](development.md) for the
native prerequisites.

Dependabot checks the Rust packages, the frontend npm lockfile, macOS Python packaging
requirements and GitHub Actions daily on
`production`. `@playwright/test` is coupled with the pinned Playwright container
digest, so it is excluded from standalone Dependabot version bumps. Instead, the
daily **Toolchain version review** workflow compares build selections against
official upstream releases and proposes a verified single-commit `ci/toolchain-*`
pull request whenever safe compatible updates exist for Rust, Node.js LTS,
Playwright and its container, the official GitHub Actions runner, Cosign, or the
Ubuntu and Fedora container digests pinned in `.github/scripts/ci.sh`. SQLCipher
and OpenSSL come as source with their Rust packages (`sqlcipher-src`,
`openssl-src`) and are updated with them.

CI checks `Cargo.lock` against known vulnerabilities with OSV-Scanner. Accepted
notices, with a reason and an end date, are in `osv-scanner.toml`. In the same way
`.github/scripts/rust_inventory.py` refuses a package whose licence is not
approved, before it collects the notices and writes the SBOMs.

## Automated rebase and squash policy

The **Dependency maintenance** workflow reviews same-repository PRs from
GitHub's verified `dependabot[bot]` and `github-actions[bot]` (`ci/toolchain-*`)
identities whenever CI or CodeQL succeeds for them or for `production`, and on
a 30-minute schedule, which GitHub often delays by hours. It requires a single GitHub-signed bot commit,
verifies every modified file as data against strict structural and line-level
allowlists, cross-checks upstream release tags, tarballs, OCI container indexes
and SHA-256 digests, enforces approved SPDX licenses, and rejects npm lifecycle
scripts, changed `Cargo.lock` checksums, packages from outside crates.io, or executable workflow
edits.

When an eligible PR falls behind `production`, a scheduled run rebases at most
one PR onto the current `production` tip and dispatches CI, CodeQL and Privacy
so macOS runners do not contend. Once both `CI passed` and `CodeQL` succeed for
the exact PR head and `production` itself is green, the workflow squash-merges
the PR through the protected GitHub merge API, dispatches validation on the
new `production` commit and deletes the merged branch. Automatic merges wait while
the release notes in `docs` name a version that is not published yet and while
**Package release** runs, because a release publishes only from the tip it was
built from. Major upgrades, new direct Rust dependencies, unapproved
licenses, and any unverified or out-of-policy changes stay open for maintainer
review. Application releases follow the separate [release policy](release-policy.md).

Use `fix(deps)` for shipped runtime and security fixes that warrant a patch
release. Use `ci` or `chore` for build and development tooling updates that
do not change the product version. Record user-visible changes in
[Unreleased](../CHANGELOG.md#unreleased) and apply the release acceptance
criteria before publishing.
