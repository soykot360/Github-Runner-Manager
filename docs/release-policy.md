# Release policy

Production branch is reserved for verified release candidates. No stable releases
until the acceptance gates in architecture.md are satisfied. CI failures, skipped
checks, or scanner crashes are blockers, not warnings. The public repository uses
GitHub-hosted runners for untrusted PRs. No privileged self-hosted runners or
production credentials in PR workflows.

Use Conventional Commits and semantic versioning for stable releases; feat = minor,
fix = patch, breaking change = major. Preview artifacts are not stable releases.
Only the owner may merge human contributions; dependency bot PRs require checks
and maintainer approval. CODEOWNERS alone is not a branch protection rule.

Configure rulesets for main and production, require CI passed and CodeQL,
disable force pushes/deletion, restrict write access, enable Dependabot alerts
and security updates, secret scanning, push protection and private vulnerability
reporting. No stable release until native installer signing and E2E are verified.
