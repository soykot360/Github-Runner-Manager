#!/usr/bin/env bash
# Per-clone setup: turns on the repository's git hooks (.githooks/) and, when
# gitleaks isn't already installed, fetches the pinned, checksum-verified
# build they use (get-tool.sh). Idempotent.
set -euo pipefail

ROOT="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
HERE="$(cd "$(dirname "$0")" && pwd)"
bin="$(command -v gitleaks || "$HERE/get-tool.sh" gitleaks)"

# Another hook manager's path is the project's choice: say so instead of replacing it
current="$(git -C "$ROOT" config core.hooksPath || true)"
case "$current" in
  ''|.githooks) git -C "$ROOT" config core.hooksPath .githooks ;;
  *) echo "core.hooksPath is already $current: not changed. Call .githooks/pre-commit and .githooks/pre-push from there." >&2; exit 1 ;;
esac
echo "✓ git hooks on (.githooks): secrets and AI files before commit; branch guard and AI files before push (checks run on GitHub)"
echo "  gitleaks at $bin"
