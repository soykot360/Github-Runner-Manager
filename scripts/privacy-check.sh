#!/usr/bin/env bash
# Keeps AI-tool files and Graphify data out of git, whatever .gitignore says (git add -f, an edited or
# overruled ignore file, nested projects). Paths only: file contents are never read or printed.
#
#   privacy-check.sh staged             what this commit adds (pre-commit)
#   privacy-check.sh outgoing [REMOTE]  what this push adds; reads pre-push's stdin
#   privacy-check.sh tracked            everything tracked (CI)
#   privacy-check.sh history            every path any local or fetched commit ever added
#   privacy-check.sh exposed            local files the next "git add ." would take
#   privacy-check.sh paths              NUL-separated paths on stdin (an image, a package, an archive)
#   privacy-check.sh filter | local     print (NUL-separated): those of stdin's paths on the list | local files on it
#   privacy-check.sh untrack            stop tracking them; the local files stay
#   privacy-check.sh patterns           the list below, for ignore files
#
# Exits 1 when something is found. Untracking does not remove a file from git history.
set -euo pipefail

patterns() { cat <<'LIST'
# --- AI assistant files (never committed) --------------------
CLAUDE.md
CLAUDE.local.md
.claude
.claudeignore
.claude-plugin
AGENTS.md
AGENTS.override.md
.agents
.agent
CODEX.md
.codex
GEMINI.md
.gemini
.geminiignore
.aiexclude
.aiignore
.qodo
.tabnine
.zencoder
.claude.json
.antigravity
QWEN.md
.qwen
WARP.md
CRUSH.md
.crush
.crush.json
crush.json
.cursor
.cursorrules
.cursorignore
.cursorindexingignore
.windsurf
.windsurfrules
.codeium
.codeiumignore
.opencode
opencode.json
opencode.jsonc
.aider*
.continue
.continuerules
.copilot
**/.github/copilot-instructions.md
**/.github/instructions
**/.github/prompts
**/.github/agents
**/.github/skills
**/.github/chatmodes
.clinerules
.cline
.roo
.roomodes
.roorules
.kilocode
.kiro
.amazonq
.junie
.trae
.augment
.augment-guidelines
.goosehints
.goose
.openhands
.factory
.devin
.codebuddy
.hermes
.specstory
.mcp.json
.cursor-mcp.json
**/.vscode/mcp.json
SKILL.md
.skills
.ponytail
.ponytail.json
.local-development
*.psbackup
*.psbackup.age
*.psbackup.gpg
PROJECT-CONTEXT-REPORT.md
# --- Graphify (local knowledge graph) ------------------------
graphify-out
.graphify
.graphify_*
.graphifyrc
.graphifyignore
LIST
}

cd "$(git rev-parse --show-toplevel)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
patterns > "$T/patterns"

# match — NUL-separated paths in, the forbidden ones out. check-ignore runs in an empty repository,
# so the project's own ignore rules can neither add to the list nor overrule it. Case doesn't matter:
# on macOS claude.md and CLAUDE.md are the same file.
match() {
  (
    # shellcheck disable=SC2046 # one variable name per word
    unset $(git rev-parse --local-env-vars)
    git init -q --template= "$T/empty"
    git -C "$T/empty" -c core.excludesFile="$T/patterns" -c core.ignorecase=true check-ignore --no-index -z --stdin || [ $? = 1 ]
  )
}
tracked() { git ls-files -z | match; }

mode="${1:-}"
case "$mode" in
  patterns) patterns; exit 0 ;;
  filter) match; exit 0 ;;
  local) git ls-files -o -z | match; exit 0 ;;
  staged) git diff --cached --name-only --no-renames --diff-filter=ACMT -z | match > "$T/found" ;;
  tracked) tracked > "$T/found" ;;
  # What packages bundle in their own folders is theirs; apps live in /app, /usr/src, /var/www, /opt, /srv
  paths) tr '\0' '\n' | sed -e 's#^\./##; s#^/*##; s#/$##' | { grep -vE '(^$|(^|/)(node_modules|vendor|site-packages|dist-packages)/|^usr/(lib|lib64|share|include|local/(lib|lib64|share|include))/|^(proc|sys)/)' || true; } | tr '\n' '\0' | match > "$T/found" ;;
  exposed) git ls-files -o --exclude-standard -z | match > "$T/found" ;;
  history) git log --all --format= --name-only --no-renames --diff-filter=A -c -z | match > "$T/found" ;;
  outgoing)
    zero=0000000000000000000000000000000000000000
    : > "$T/out"
    while read -r _ local_sha _ remote_sha; do
      case "$local_sha" in ''|"$zero") continue ;; esac
      known=(--remotes="${2:-origin}")
      git cat-file -e "$remote_sha^{commit}" 2>/dev/null && known+=("$remote_sha")
      git log --format= --name-only --no-renames --diff-filter=ACMT -c -z "$local_sha" --not "${known[@]}" >> "$T/out"
    done
    match < "$T/out" > "$T/found" ;;
  untrack)
    tracked > "$T/found"
    [ -s "$T/found" ] || { echo "nothing to untrack"; exit 0; }
    xargs -0 git rm -q --cached -- < "$T/found"
    tr '\0' '\n' < "$T/found" | sed 's/^/  untracked (still on disk): /'
    echo "Commit this. The files remain in git history: rotate anything secret in them."
    exit 0 ;;
  *) sed -n '2,/^set -euo/{/^#/p;}' "$0"; exit 2 ;;
esac

[ -s "$T/found" ] || exit 0
{
  echo "✗ AI-tool or Graphify files must not be in git ($mode):"
  tr '\0' '\n' < "$T/found" | sort -u | sed 's/^/    /'
  case "$mode" in
    staged) echo "  Unstage them (git restore --staged PATH); the local files stay." ;;
    tracked) echo "  Stop tracking them, keeping the local files: privacy-check.sh untrack" ;;
    outgoing) echo "  Remove them from the unpushed commits before pushing (git rebase -i, git commit --amend)." ;;
    paths) echo "  Exclude them where this is packed (.dockerignore, .npmignore, \"files\" in package.json)." ;;
    exposed) echo "  Your own ignore rules re-include them; fix the rule, or rerun project-setup." ;;
    history) echo "  Untracking does not change history: see \"Files that were already published\" in the README." ;;
  esac
} >&2
exit 1
