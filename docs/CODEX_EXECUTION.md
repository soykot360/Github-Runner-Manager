# Codex execution instructions

Read docs/IMPLEMENTATION_PLAN.md, docs/architecture.md, docs/release-policy.md, SECURITY.md and current repository files. Treat IMPLEMENTATION_PLAN.md as the expanded product contract. Existing code is a read-only preview; passing initial CI is not application acceptance.

Work directly on the repository in a scoped feature branch. Inspect current status, open PRs, Actions logs and rulesets before modifying. Implement in coherent, testable increments, using the available terminal and native CI. Preserve existing successful checks and user data. Do not replace real implementation with mockups, TODO placeholders, empty packages or documentation-only commits. Do not request secrets in chat or commit credentials.

For each increment: verify current official stable dependency/API support; implement actual feature and security boundaries; write unit, integration and negative tests; format/lint/build/test locally; push commit; inspect GitHub Actions on exact SHA; diagnose actual failed logs and fix root cause; never bypass required checks. Keep a living docs/IMPLEMENTATION_STATUS.md with feature, implementation path, tests, supported platforms, CI evidence and blockers. Mark done only when verified.

Prioritize encrypted state/vault + privilege model, multi-account API, native lifecycle and permissions, dependency manager, then GUI/CLI parity and packaging. Follow the complete specification. Use IBM Carbon, not generic AI dashboard styling. Native desktop builds and runner lifecycle tests must actually run on supported platforms.

Keep development and production separate. Main may contain explicitly labeled preview code; production and stable release require all acceptance gates. Configure repository security/rulesets and cleanup using authorized tools only; preserve successful builds and active data. If settings cannot be changed, provide exact admin steps. Only @soykot360 human maintainer; dependency bots permitted subject to required checks. Automatic semantic versioning and signed native release artifacts required; if signing credentials or authorized E2E target are absent, stop stable publication and report the blocker. Do not fabricate CI status or claim production readiness.

At task completion report: commit/PR links, implemented features, actual tests and results, remaining blockers, GitHub release links if actually published, and install commands for verified packages only.
