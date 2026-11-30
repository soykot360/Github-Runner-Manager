# Release policy

Changes enter `main` through pull requests with required CI and CodeQL checks.
Use Conventional Commits and squash merges. A fix normally changes the patch
version, a feature the minor version, and a breaking change the major version.
Documentation, test, and CI changes ordinarily leave the product version alone.

`production` is reserved for maintainer-approved promotion. A stable release
requires verified native registration, job execution, removal, upgrade and
uninstall on supported platforms, along with security review and signed native
installers. The exact production commit and artifacts must be verified. For
stable releases include SHA-256 checksums, SBOMs, provenance, signatures,
compatibility details, and release notes.

CI preview artifacts use isolated GitHub-hosted jobs and have limited
retention. Production signing credentials belong in the protected release
environment. The repository's versioned release tags and published releases
are protected against modification.
