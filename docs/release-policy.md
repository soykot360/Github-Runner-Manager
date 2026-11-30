# Release policy

Changes enter `production` through pull requests with required CI and CodeQL checks.
Use Conventional Commits and squash merges. A fix normally changes the patch
version, a feature the minor version, and a breaking change the major version.
Documentation, test, and CI changes ordinarily leave the product version alone.

`production` is the default development and integration branch. A stable release
requires verified native registration, job execution, removal, upgrade and
uninstall on supported platforms, along with security review and signed native
installers. The exact production commit and artifacts must be verified. For
stable releases include SHA-256 checksums, SBOMs, provenance, signatures,
compatibility details, and release notes.

CI preview artifacts use isolated GitHub-hosted jobs and have limited
retention. Production signing credentials belong in the protected `production`
environment. The repository's versioned release tags and published releases
are protected against modification.

GitHub automatically expires CI bundles after seven days. Repository log and
artifact retention defaults to 30 days. Archive useful failure diagnostics
before deleting obsolete runs. The maintainer reviews stale issues and pull
requests before closing them.
