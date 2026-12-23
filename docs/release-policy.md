# Release policy

Changes enter `production` through pull requests with required CI and CodeQL checks.
A pull request without platform-specific changes is tested on Linux only. Every
platform is tested after the merge, and a release requires all of them to pass.
Use Conventional Commits and squash merges. A fix normally changes the patch
version, a feature the minor version, and a breaking change the major version.
Documentation, test, and CI changes ordinarily leave the product version alone.

`production` is the default development and integration branch. A stable release
requires complete application acceptance, including native privilege isolation,
runner registration, job execution, removal, dependency management, permissions,
installation, upgrade and uninstall on each supported platform. The exact
production commit and packages must pass the required CI and security checks.
A prerelease also requires tested packages and the supply-chain protections
below.

Publish SHA-256 checksums, SBOMs, compatibility details and release notes.
Use Sigstore keyless signatures and GitHub build provenance backed by GitHub
Actions OIDC. Authenticate the release manifest and verify the repository,
workflow identity, source ref and artifact digest before installing an update.
The update process must check version and platform compatibility and reject
downgrades and substituted artifacts.

Windows packages may ship without publicly trusted Authenticode signatures.
macOS bundles may ship with verified ad-hoc signatures and without Apple
notarization. Disclose those native trust limitations per asset and document
the supported per-application approval procedures. Purchasing a signing
certificate or developer membership is optional. Operating-system security
controls stay enabled.

CI preview artifacts use isolated GitHub-hosted jobs and have limited
retention. Publication requires the protected `production` environment and
maintainer approval. Store any optional native signing credentials in that
environment. The repository's versioned release tags and published releases are
protected against modification.

GitHub automatically expires CI bundles after seven days. Repository log and
artifact retention defaults to 30 days. Archive useful failure diagnostics
before deleting obsolete runs. The maintainer reviews stale issues and pull
requests before closing them.

## Build and publish a release candidate

Dispatch **CI** on `production` with an exact `release_version` such as
`0.1.0-alpha.1`. Wait for all native packaging, smoke and security jobs and
CodeQL on that same commit. A stable version also needs successful independent
stable acceptance on the exact commit. Stable publication remains gated
until that acceptance workflow and stable release notes are available.

Before approving publication, the maintainer verifies immutable releases are
enabled in repository settings and creates an annotated protected version tag
on the verified commit. Dispatch **Package release** with the version, native
build run ID, CodeQL run ID and, for stable releases, the acceptance run ID.
The workflow verifies native build provenance, signs the release manifest
with Cosign, and attaches GitHub keyless signature and provenance bundles.
The protected environment gates creation and publication of the GitHub draft.
The publication job downloads and checks every asset before and after
publishing.
