# Dependency maintenance

The developer build tracks Go 1.27.5 and Node.js 26.13.1 LTS, which bundles
npm 11.20.0. CI reads the Go version from `go.mod` and uses the exact Node.js
version in its workflows. Run `go mod verify`, then use `npm ci --ignore-scripts`
in `desktop/ui` to install the locked frontend dependencies. Follow the
[developer guide](development.md) for the native SQLCipher and WebView prerequisites.

Dependabot checks the Go module, frontend npm lockfile and GitHub Actions daily
on `production`. It separates major upgrades, native and credential-related
updates, and security updates. Dependency alerts and security updates also
cover supported transitive dependency graphs. The scheduled toolchain report
compares the build selections with official releases for Go, Node.js, npm,
SQLCipher, OpenSSL, NSIS, runner images, CI actions and scanners. Native
platform packages come from the signed distribution repositories. Windows CI
pins SQLCipher 4.20.0-1 on x64 and ARM64 and verifies its package checksum
and distribution signature before installation. CI records
their resulting versions and tests the platform packages.

## Automated squash policy

The **Dependency maintenance** workflow reviews same-repository PRs from
GitHub's verified Dependabot identity. It requires a single signed bot commit
based on the current `production` tip, successful CI and CodeQL runs for the
exact PR head, and a clean merge status. It checks the actual file changes and
verifies action pins against their official upstream release tags. It checks
existing dependency versions, lockfile integrity, registry locations and
license metadata. The normal PR CI performs vulnerability review and builds
and tests every supported preview platform.

Routine stable patch and compatible minor updates are eligible. Changes to
major versions, pre-1.0 compatibility lines, cryptography, credential and
native interfaces, installers, signing, new package graph entries, new
license terms, or executable workflow logic require maintainer review. A
security PR follows the same gates. Keep blocked PRs open until the exact
reason is resolved in a reviewed change.

Run the workflow manually with **apply** left clear for a read-only report.
Scheduled runs recheck and squash at most one eligible PR using the temporary
repository token and the protected GitHub merge API. The workflow executes
code from `production` and treats PR files as data. It never checks out the
PR in a write-permission job. It dispatches production CI and CodeQL because
merges with the temporary token can suppress push-triggered workflows. A
later scheduled run recovers missing validation and refuses another merge
until that production commit is green. Production dispatches use the same
native and provenance gates as production pushes. Application releases follow
the separate [release policy](release-policy.md).

For manual upgrades, review upstream release notes, inspect lockfile and
license changes, and verify all required check results before using the
protected squash merge. The scheduled report identifies toolchain changes
that need a pull request and native review.

Use `fix(deps)` for shipped runtime and security fixes that warrant a patch
release. Use `ci` or `chore` for build and development tooling updates that
do not change the product version. Record user-visible changes in
[Unreleased](../CHANGELOG.md#unreleased) and apply the release acceptance
criteria before publishing.
