#!/usr/bin/env bash
# Keeps AI-tool files and Graphify data out of git, whatever .gitignore says (git add -f, an edited or
# overruled ignore file, nested projects), and in a public repository personal details too: private email addresses of
# commits and tags, and email addresses at personal providers, home folders and phone numbers in files and commit
# messages. It names the place, never the detail: anyone can read a public repository's CI log.
#
#   privacy-check.sh staged             what this commit adds (pre-commit)
#   privacy-check.sh outgoing [REMOTE]  what this push adds; reads pre-push's stdin
#   privacy-check.sh tracked            everything tracked (CI)
#   privacy-check.sh history            every path any local or fetched commit ever added
#   privacy-check.sh personal           personal details in files, commits and tags (part of staged, outgoing, tracked)
#   privacy-check.sh allow TEXT...      an email address, name or number that files may show everyone (.privacy-allow)
#   privacy-check.sh exposed            local files the next "git add ." would take
#   privacy-check.sh paths              NUL-separated paths on stdin (an image, a package, an archive)
#   privacy-check.sh filter | local     print (NUL-separated): those of stdin's paths on the list | local files on it
#   privacy-check.sh untrack            stop tracking them; the local files stay
#   privacy-check.sh patterns           the list below, for ignore files
#
# Public: REPO_VISIBILITY, else what .project-setup.json recorded. An email address a page needs stays: one in a mailto:
# link passes by itself, any other with "allow". Commits and tags always need GitHub's private address.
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
patterns > "$T/patterns"; : > "$T/found"; : > "$T/personal"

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

public() {
  local v="${REPO_VISIBILITY:-}"
  if [ -z "$v" ] && [ -f .project-setup.json ]; then v="$(sed -n 's/^  "visibility": "\([a-z]*\)".*/\1/p' .project-setup.json)"; fi
  [ "$v" = public ]
}
MAIL='(mailto:)?[[:alnum:]._%+-]+@(gmail|googlemail|yahoo|ymail|rocketmail|hotmail|outlook|live|msn|icloud|me|aol|proton|protonmail|gmx|yandex)[.][a-z][a-z.]*'
HOMES='(^|[^[:alnum:]_.@}/-])[\/]+(home|Users)[\/]+[[:alnum:]._-]+'   # where a path starts: no web address, no folder of the project
PHONE='(^|[^[:alnum:]_.+-])([+][1-9][0-9]{9,13}|01[3-9][0-9]{8})($|[^[:alnum:]_.-])'   # international, or Bangladeshi
# shellcheck disable=SC2016 # awk's own variables
AWK='BEGIN { while ((getline l < ".privacy-allow") > 0) { gsub(/^[ \t]+|[ \t\r]+$/, "", l); if (l != "" && l !~ /^#/) ok[tolower(l)] = 1 } }
  function private(e) { e = tolower(e); gsub(/[<>]|^mailto:|[.]+$/, "", e); return e != "" && e !~ /[@.](github[.]com|example[.](com|org|net)|example|invalid|test|localhost)$/ }'
# files --cached|COMMIT — places in its files, without lockfiles, licences and other people's code. An address some page
# links with mailto: is a contact address: it may stand anywhere in the files
files() {
  { LC_ALL=C git -c core.quotePath=false grep -nIoiE -e "$MAIL" -e "$HOMES" -e "$PHONE" "$1" -- || [ $? = 1 ]; } | awk -v rev="$1:" "$AWK"'
    { if (index($0, rev) == 1) $0 = substr($0, length(rev) + 1)
      if (!match($0, /:[0-9]+:/)) next
      path = substr($0, 1, RSTART - 1); at = substr($0, 1, RSTART + RLENGTH - 2); m = tolower(substr($0, RSTART + RLENGTH)) }
    path ~ /(^|\/)(node_modules|vendor|third_party)\/|(^|\/)([^\/]*[.-]lock([.](json|ya?ml))?|package-lock[.]json|go[.]sum|npm-shrinkwrap[.]json)$|[.]min[.](js|css)$|(^|\/)(LICEN[CS]E|NOTICE|COPYING|THIRD[-_]PARTY|AUTHORS)[^\/]*$/ { next }
    m ~ /@/ { link = sub(/^mailto:/, "", m); sub(/[.]+$/, "", m); if (link) ok[m] = 1; else if (private(m)) mail[at] = mail[at] " " m; next }
    m ~ /home|users/ { n = m; sub(/.*[\/\\]/, "", n); sub(/[._-]+$/, "", n)
      if (!(n in ok) && n !~ /^(user(name)?|you(r.*)?|me|name|runner(admin)?|github-runner|ubuntu|debian|root|admin|app|node|dev|vscode|test.*|example|someone|shared|public|default|linuxbrew|alice|bob|sam|somebody.*|bin|ci|ghr-.*|.?.?)$/) print at ": a home folder with a name"; next }
    { gsub(/[^0-9+]/, "", m); if (!(m in ok)) print at ": a phone number" }
    END { for (at in mail) { n = split(mail[at], a, " "); for (i = 1; i <= n; i++) if (!(a[i] in ok)) { print at ": a personal email address"; break } } }' | sort -u
}
# commits RANGE... — commits that carry a private address
commits() {
  git log --format='%x01%h %ae %ce%n%B' "$@" -- | awk -v mail="$MAIL" "$AWK"'
    /^\001/ { h = substr($1, 2); if (private($2)) print "commit " h ": private author address"; if (private($3)) print "commit " h ": private committer address"; next }
    { l = tolower($0); while (match(l, mail)) { if (private(substr(l, RSTART, RLENGTH))) print "commit " h ": a personal email address in its message"; l = substr(l, RSTART + RLENGTH) } }' | sort -u
}
tags() { git for-each-ref --format='%(refname:short) %(taggeremail)' "$@" | awk "$AWK"' $2 != "" && private($2) { print "tag " $1 ": private tagger address" }'; }

mode="${1:-}"
case "$mode" in
  patterns) patterns; exit 0 ;;
  filter) match; exit 0 ;;
  allow)
    shift; [ $# -gt 0 ] || { echo "allow what? privacy-check.sh allow hello@example.com" >&2; exit 2; }
    for x in "$@"; do grep -qxF -- "$x" .privacy-allow 2>/dev/null || printf '%s\n' "$x" >> .privacy-allow; done
    echo "✓ .privacy-allow: commit it with your change"; exit 0 ;;
  local) git ls-files -o -z | match; exit 0 ;;
  staged)
    git diff --cached --name-only --no-renames --diff-filter=ACMT -z | match > "$T/found"
    if public; then
      { files --cached
        for who in AUTHOR COMMITTER; do git var "GIT_${who}_IDENT" | sed 's/.*<\(.*\)>.*/\1/' | awk "$AWK"' private($0) { print "this commit: private address of its author or committer" }'; done; } | sort -u > "$T/personal"
    fi ;;
  tracked) tracked > "$T/found"; if public; then { files --cached; commits HEAD; tags refs/tags; } > "$T/personal"; fi ;;
  personal) { files --cached; commits --all; tags refs/tags; } > "$T/personal" ;;
  # What packages bundle in their own folders is theirs; apps live in /app, /usr/src, /var/www, /opt, /srv
  paths) tr '\0' '\n' | sed -e 's#^\./##; s#^/*##; s#/$##' | { grep -vE '(^$|(^|/)(node_modules|vendor|site-packages|dist-packages)/|^usr/(lib|lib64|share|include|local/(lib|lib64|share|include))/|^(proc|sys)/)' || true; } | tr '\n' '\0' | match > "$T/found" ;;
  exposed) git ls-files -o --exclude-standard -z | match > "$T/found" ;;
  history) git log --all --format= --name-only --no-renames --diff-filter=A -c -z | match > "$T/found" ;;
  outgoing)
    zero=0000000000000000000000000000000000000000
    : > "$T/out"
    public && open=yes || open=no
    while read -r local_ref local_sha _ remote_sha; do
      case "$local_sha" in ''|"$zero") continue ;; esac
      known=(--remotes="${2:-origin}")
      git cat-file -e "$remote_sha^{commit}" 2>/dev/null && known+=("$remote_sha")
      git log --format= --name-only --no-renames --diff-filter=ACMT -c -z "$local_sha" --not "${known[@]}" >> "$T/out"
      [ "$open" = no ] || { files "$local_sha"; commits "$local_sha" --not "${known[@]}"; case "$local_ref" in refs/tags/*) tags "$local_ref" ;; esac; } >> "$T/personal"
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

if [ -s "$T/personal" ]; then
  {
    echo "✗ Everyone could see personal details here ($mode); the details themselves are not shown:"
    head -40 "$T/personal" | sed 's/^/    /'
    echo "  In files: does the page need it, as a contact address? Keep it: ${0##*/} allow ADDRESS (one in a mailto: link passes by itself)."
    echo "  Otherwise remove it, or use @example.com and a home folder called user."
    echo "  In commits and tags: use GitHub's private address, then make the commit again (git commit --amend --reset-author)."
    # shellcheck disable=SC2016 # a command to copy
    echo '    git config user.email "$(gh api user --jq '"'"'"\(.id)+\(.login)@users.noreply.github.com"'"'"')"'
  } >&2
  [ -s "$T/found" ] || exit 1
fi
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
