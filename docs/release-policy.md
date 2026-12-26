# Release policy

Changes enter `production` through pull requests with required CI and CodeQL checks.
Use Conventional Commits and squash merges. A fix normally changes the patch
version, a feature the minor version, and a breaking change the major version.
Documentation, test, and CI changes ordinarily leave the product version alone.

`production` is the default development and integration branch. The exact
production commit and packages of every release must pass the required CI and
security checks, including installing, starting and removing the packages on each
platform. CI does not register a runner with GitHub or run a job on it. Before a
stable release the maintainer therefore uses the last prerelease on their own
computers: update to it, add a runner, run a job, and remove the runner. The
release notes name the platforms where that was not done.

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

GitHub automatically expires CI bundles after seven days and Desktop review
screenshots after 30. Repository log and artifact retention defaults to 30 days. Archive useful failure diagnostics
before deleting obsolete runs. The maintainer reviews stale issues and pull
requests before closing them.

## Build and publish a release candidate

Merge the release notes (`docs/release-notes.md`, a new file for the first
prerelease) and the changelog entry first.
Then dispatch **CI** on `production` with an exact `release_version` such as
`1.1.0-beta.1`. Wait for all native packaging, smoke and security jobs and
CodeQL on that same commit. A stable version such as `1.0.1` takes its notes from
`docs/stable-release-notes.md`. The release script refuses a version when the
first line of its notes names another one.

Dispatch **Package release** with the version, native build run ID and CodeQL
run ID. Before approving publication, the maintainer verifies immutable releases
are enabled in repository settings and, only after the `prepare` job has passed,
creates an annotated protected version tag on the verified commit. A pushed tag
can't be moved or reused, so a version whose files fail that job would be lost.
The workflow verifies native build provenance, signs the release manifest
with Cosign, and attaches GitHub keyless signature and provenance bundles.
The protected environment gates creation and publication of the GitHub draft.
The publication job downloads and checks every asset before and after
publishing.
