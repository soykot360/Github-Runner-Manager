#!/usr/bin/env bash
# Security, code scanning and quality checks for this repository. The checks
# are picked from the tracked files (lockfiles, Dockerfiles, compose files,
# workflows, sources), so the same script fits any stack.
#
#   scripts/local-ci.sh            everything, including image builds + Trivy
#   scripts/local-ci.sh quick      everything except the image builds
#   scripts/local-ci.sh security | codescan | quality | images
#   scripts/local-ci.sh release [TAG]  is this commit ready to be released? Publishes nothing, not part of "all"
#   scripts/local-ci.sh sbom [DIR]   CycloneDX + SPDX of the sources (default DIR: sbom/), not part of "all"
#   scripts/local-ci.sh cleanup    last step of every job in CI mode "normal", also after a failure or a cancel
#
# Needs git and Docker (Semgrep, Trivy and pip-audit run in containers); the language tools
# (node/npm/pnpm, composer/php, go, cargo, kustomize) run when the repository uses them, the
# other scanners come from get-tool.sh. A missing tool that a check needs is skipped on your
# machine with a message, and fails in CI: a check that didn't run is not a passed check.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(git -C "$HERE" rev-parse --show-toplevel)"
cd "$ROOT"
IFS=$'\n'   # lists below are one item per line: paths may hold spaces
MODE="${1:-all}"
# shellcheck source=/dev/null
. "$HERE/tool-versions.env"
# Vendored or generated code is not ours to lint.
EXCLUDE='(^|/)(node_modules|vendor|dist|build|public/build|\.next|target|graphify-out)/|\.min\.js$'
DEFAULT_EXCLUDE="$EXCLUDE"
# Project-specific vendored paths, for lint, syntax, builds and tests (dependency audits and code scanning see them anyway): one regex per line in .local-ci-exclude (# comments allowed).
if [ -f .local-ci-exclude ]; then
  while IFS= read -r re; do
    case "$re" in ''|'#'*) continue ;; esac
    # A rule that matches anything would switch every check off
    rc=0; grep -qE -- "$re" <<< 'zz9/probe.q8' || rc=$?
    [ "$rc" = 1 ] || { echo "✗ .local-ci-exclude: \"$re\" matches everything, or is no valid pattern" >&2; exit 1; }
    EXCLUDE="$EXCLUDE|$re"
  done < .local-ci-exclude
fi

# What this script makes in Docker carries its label, so it goes also when a check failed (on exit) or the job was
# cancelled (cleanup). Pulled images and Trivy's database stay: they are the cache of the next run.
# The repository is part of it: runners of two repositories may share a name and a Docker daemon.
LABEL="local-ci=${RUNNER_NAME:-$$}${GITHUB_REPOSITORY:+@$GITHUB_REPOSITORY}" MADE=""
remove_made() {
  local ids
  command -v docker >/dev/null || return 0
  ids="$(docker ps -aq --filter "label=$LABEL")" || return 1
  # shellcheck disable=SC2086 # ids, one per line
  [ -z "$ids" ] || docker rm -f -v $ids >/dev/null || return 1
  ids="$(docker images -q --filter "label=$LABEL" | sort -u)" || return 1
  # shellcheck disable=SC2086
  [ -z "$ids" ] || docker rmi -f $ids >/dev/null
}
cleanup() {
  local rc=0
  # Never on your machine: it empties the workspace
  [ "${GITHUB_ACTIONS:-}" = true ] && [ "${RUNNER_ENVIRONMENT:-}" = self-hosted ] && [ "$ROOT" -ef "${GITHUB_WORKSPACE:-}" ] || { echo "self-hosted CI runners only: cleanup empties the workspace" >&2; exit 2; }
  remove_made || rc=1
  find "$ROOT" -mindepth 1 -delete || rc=1
  # A warning: what the checks found is the job's result
  if [ "$rc" = 0 ]; then echo "✓ containers, images and the workspace are gone"; else echo "::warning::the runner is not clean"; fi
}

# What ran, how long it took and what failed, for the run's summary page on GitHub
CUR="" AT=0 SUMMARY=""
stepped() { [ -z "$CUR" ] || SUMMARY="$SUMMARY| $(printf '%s' "$CUR" | tr -d '`|<>[]' | head -c 200) | $1 | $((SECONDS - AT)) s |
"; CUR=""; }
step() { stepped passed; CUR="$*" AT=$SECONDS; printf '\n\033[1m▶ %s\033[0m\n' "$*"; }
summary() {
  local rc=$?
  rm -rf "$TMP_DIR" || true
  [ -z "$MADE" ] || remove_made || echo "::warning::containers or images of this run are left" >&2
  stepped "$([ "$rc" = 0 ] && echo passed || echo '**failed**')"
  if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -n "$SUMMARY" ]; then printf '### %s\n\n| Check | Result | Time |\n|---|---|---|\n%s\n' "$MODE" "$SUMMARY" >> "$GITHUB_STEP_SUMMARY" || true; fi
  exit "$rc"
}
# In CI the job's own folder, which the runner empties even when this script was killed
TMP_DIR="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/local-ci.XXXXXX")"
trap summary EXIT
# pull IMAGE — only fetching is tried again: a check that failed has failed
pull() {
  local n
  docker image inspect "$1" >/dev/null 2>&1 && return 0
  for n in 1 2 3; do docker pull -q "$1" >/dev/null && return 0; sleep $((n * 5)); done
  echo "✗ could not fetch $1" >&2; return 1
}
# Folders the plan (ci-plan.py) found untouched by this change: no tests, builds or images there. Nothing else is left out.
UNTOUCHED="$(python3 -I -c 'import json,sys; print(*json.loads(sys.argv[1] or "[]"), sep="\n")' "${SKIP_DIRS:-}")"
skip() { printf '  (skipped: %s)\n' "$*"; }
# missing TOOL — a check that applies here can't run: said on your machine, an error in CI
missing() { if [ "${CI:-}" = true ]; then echo "✗ $1 is needed by this check and not installed" >&2; return 1; fi; skip "$1 not installed"; }
have() { command -v "$1" >/dev/null; }
# Drops vendored paths from a NUL-separated list (BSD grep has no reliable -z; a path with a newline is dropped).
own() { tr '\0' '\n' | { grep -vE "$EXCLUDE" || true; } | tr '\n' '\0'; }
# Tracked files matching the pathspecs, minus vendored code (NUL-separated).
tracked() { git ls-files -z -- "$@" | own; }
# Directories holding a tracked file with this name.
dirs_with() { git -c core.quotePath=false ls-files -- "$1" "*/$1" | { grep -v -E "$EXCLUDE" || true; } | parents | touched; }
touched() { if [ -n "${SKIP:-}" ]; then grep -vxF -- "$SKIP" || true; else cat; fi; }
parents() { sed -e 's#^[^/]*$#./x#' -e 's#/[^/]*$##' | sort -u; }
# accepted SCANNER [PATH] — accepted findings (for that file)
accepted() { python3 -I "$HERE/security-exceptions.py" ids "$@"; }
rel() { if [ "$1" = . ]; then echo "$2"; else echo "$1/$2"; fi; }
any() { [ -n "$(tracked "$@" | head -c1)" ]; }
# *.sh, the hooks, and extensionless tracked files that start with a sh/bash shebang.
shell_files() {
  tracked '*.sh' '.githooks/*'
  local f
  while IFS= read -r -d '' f; do
    if [ -f "$f" ] && grep -qE '^#!.*\b(ba)?sh\b' < <(head -n1 "$f"); then printf '%s\0' "$f"; fi
  done < <(git ls-files -z -- ':(exclude)*.*' ':(exclude).githooks/*' | own)
}
compose_files() { git -c core.quotePath=false ls-files -- '*compose*.yml' '*compose*.yaml' | { grep -v -E "$EXCLUDE" || true; } | grep -E '(^|/)(docker-)?compose[^/]*\.ya?ml$' || true; }

security() {
  local EXCLUDE="$DEFAULT_EXCLUDE"   # accepting a finding takes an entry with a reason and an end date, not an ignored folder
  step "Privacy — no AI-tool or Graphify files in git"
  "$HERE/privacy-check.sh" tracked   # no "&& echo": set -e would not stop at a failure before &&
  step "Policy — exceptions, visibility"
  python3 -I "$HERE/security-exceptions.py" check
  # CI passes the visibility GitHub reports now: what is safe in private must not survive going public
  if [ "${REPO_VISIBILITY:-private}" != private ]; then
    ! grep -lsE 'vars(\.RUNS_ON|\[)|runs-on:.*self-hosted' .github/workflows/*.y*ml || { echo "✗ workflows of a $REPO_VISIBILITY repository must not reach self-hosted runners (above): project-setup visibility reconcile" >&2; return 1; }
    [ ! -e .github/workflows/security-alerts.yml ] || { echo "✗ security-alerts would show findings of a $REPO_VISIBILITY repository to others: project-setup visibility reconcile" >&2; return 1; }
  fi
  # Known to be private (CI says so): repository variables choose every runner
  if [ "${REPO_VISIBILITY:-}" = private ] && grep -nsE '^[[:space:]]*(- )?runs-on:' .github/workflows/*.y*ml /dev/null | grep -vE 'vars(\.RUNS_ON|\[)'; then
    echo "✗ fixed runners (above): write runs-on: \ubuntu-26.04; other systems and deploy servers: docs/security.md of Project-Setup, Runners" >&2; return 1
  fi

  step "Secret scan — this branch's whole history (gitleaks)"
  local gl; gl="$(command -v gitleaks || "$HERE/get-tool.sh" gitleaks)"
  # HEAD's history only: CI's full-depth checkout also fetches every other branch, and each branch
  # (with its own .gitleaksignore) is scanned by its own CI — a template branch must not need another's ignores
  "$gl" git --redact --no-banner --exit-code 1 --log-opts=HEAD .

  local d
  # Advisories accepted on purpose: .github/security-exceptions.json (reason + end date), and the older
  # NPM_AUDIT_DEV_ALLOW in .github/workflows/ci.yml. security-alerts.py reads the same lists.
  local allow="${NPM_AUDIT_DEV_ALLOW:-}" ci=.github/workflows/ci.yml
  if [ -z "$allow" ] && [ -f "$ci" ]; then allow="$(sed -nE 's/^[[:space:]]*NPM_AUDIT_DEV_ALLOW:[[:space:]]*//p' "$ci" | head -1 | tr -d '"')"; fi
  local base="$allow"
  for d in $(dirs_with package-lock.json); do
    allow="$(printf '%s ' "$base" "$(accepted npm "$(rel "$d" package-lock.json)" | tr '\n' ' ')" | sed 's/^ *//; s/ *$//')"
    step "npm audit — $d${allow:+ (allow-listed: $allow)}"
    (cd "$d" && { npm audit --json || true; } | ALLOW="$allow" node -e '
      let r = ""; process.stdin.on("data", (c) => (r += c)).on("end", () => {
        const allow = (process.env.ALLOW || "").split(/\s+/).filter(Boolean);
        const open = new Set();
        const report = JSON.parse(r);
        if (!report.vulnerabilities) { console.error("npm audit gave no result: " + JSON.stringify(report.error || report).slice(0, 300)); process.exit(1); }
        for (const v of Object.values(report.vulnerabilities))
          for (const x of v.via)
            if (typeof x === "object" && x.severity !== "low" && x.severity !== "info" && !allow.includes(String(x.url).split("/").pop()))
              open.add(`${x.severity} ${x.name}: ${x.title} ${x.url}`);
        for (const o of open) console.log(o);
        if (open.size) { console.log(`${open.size} advisory(ies) at moderate or above`); process.exit(1); }
        console.log("no moderate+ advisories outside the allow-list");
      });')
  done
  for d in $(dirs_with pnpm-lock.yaml); do step "pnpm audit — $d"; (cd "$d" && pnpm audit --audit-level moderate); done
  for d in $(dirs_with composer.lock); do step "composer audit — $d"; (cd "$d" && composer audit --locked --no-interaction); done
  for d in $(dirs_with go.mod); do
    step "govulncheck — $d"
    if have go; then (cd "$d" && go run "golang.org/x/vuln/cmd/govulncheck@v$GOVULNCHECK_VERSION" ./...); else missing go; fi
  done
  for d in $(dirs_with Cargo.lock); do
    have cargo-deny || continue   # without it, OSV-Scanner below covers Cargo.lock
    step "cargo deny advisories — $d"
    (cd "$d" && cargo deny --locked check advisories)
  done
  local r ignore id
  while IFS= read -r -d '' r; do
    step "pip-audit — $r"
    ignore=""; for id in $(accepted pip "$r"); do ignore="$ignore --ignore-vuln $id"; done
    pull "$PYTHON_IMAGE"
    docker run --rm --label "$LABEL" -v "$ROOT:/src:ro" -w /src -e PIP_AUDIT_VERSION="$PIP_AUDIT_VERSION" -e REQ="$r" -e IGNORE="$ignore" "$PYTHON_IMAGE" sh -c \
      'pip install -q --disable-pip-version-check "pip-audit==$PIP_AUDIT_VERSION" && pip-audit --progress-spinner off $IGNORE -r "$REQ"'
  done < <(tracked 'requirements*.txt' '*/requirements*.txt')
  osv
  malware
  step "Licences of dependencies"
  python3 -I "$HERE/licenses.py" check
  # Lifecycle risk, not a vulnerability: reported; fails only what .project-setup.json "lifecycle" blocks (block: new)
  step "Support lifecycle of runtimes, images, frameworks, runners"
  local base="${CI_BASE:-}"
  if [ -z "$base" ] && [ "${CI:-}" != true ]; then base="$(git merge-base HEAD origin/HEAD 2>/dev/null || true)"; fi
  python3 -I "$HERE/lifecycle.py" check ${base:+--base "$base"}
}

# Lockfiles no audit above understands. OSV-Scanner sends package names and versions to api.osv.dev.
osv_lockfiles() {
  local a=() x
  for x in $(tr ' ' '\n' <<< "$OSV_LOCKFILES") $(have cargo-deny || echo Cargo.lock); do a+=("$x" "*/$x"); done
  tracked "${a[@]}"
}
osv() {
  local bin f rc conf=() id t any_osv
  any_osv="$(osv_lockfiles | tr '\0' '\n')"
  [ -n "$any_osv" ] || return 0
  bin="$("$HERE/get-tool.sh" osv-scanner)"
  t="$(mktemp -d "$TMP_DIR/XXXXXX")"
  while IFS= read -r f; do
    step "OSV-Scanner — $f"
    : > "$t/osv.toml"; conf=()
    for id in $(accepted osv "$f"); do printf '[[IgnoredVulns]]\nid = "%s"\nreason = ".github/security-exceptions.json"\n' "$id" >> "$t/osv.toml"; done
    [ ! -s "$t/osv.toml" ] || conf=(--config "$t/osv.toml")
    rc=0; "$bin" scan source ${conf[@]+"${conf[@]}"} -L "$f" || rc=$?
    case $rc in 0) ;; 128) echo "no packages in $f" ;; *) [ "$rc" = 1 ] || echo "✗ OSV-Scanner failed on $f (exit $rc)" >&2; rm -rf "$t"; return 1 ;; esac
  done <<< "$any_osv"
  rm -rf "$t"
}
# npm audit knows vulnerable versions, OSV also the packages reported as malicious (OpenSSF's list): only those here
malware() {
  local f bin t rc
  [ -n "$(tracked package-lock.json '*/package-lock.json' | head -c1)" ] || return 0
  step "Malicious npm packages — OSV-Scanner"
  bin="$("$HERE/get-tool.sh" osv-scanner)"; t="$(mktemp "$TMP_DIR/XXXXXX")"
  while IFS= read -r -d '' f; do
    rc=0; "$bin" scan source -L "$f" --format json > "$t" 2>/dev/null || rc=$?
    case $rc in 0|1) ;; 128) continue ;; *) echo "✗ OSV-Scanner failed on $f (exit $rc)" >&2; return 1 ;; esac
    python3 -I - "$t" "$f" <<'PY' || return 1
import json, sys
bad = {f"{p['package']['name']} {p['package'].get('version', '')}: https://osv.dev/vulnerability/{v['id']}"
       for r in json.load(open(sys.argv[1]))["results"] or [] for p in r["packages"] for v in p.get("vulnerabilities") or [] if v["id"].startswith("MAL-")}
print(f"{sys.argv[2]}: " + ("; ".join(sorted(bad)) or "none"))
sys.exit(bool(bad))
PY
  done < <(tracked package-lock.json '*/package-lock.json')
  rm -f "$t"
}

codescan() {
  local EXCLUDE="$DEFAULT_EXCLUDE" rc try flags bad=0 inline
  IFS=" " read -ra flags <<< "$SEMGREP_FLAGS"
  step "Code scanning — Semgrep"
  pull "$SEMGREP_IMAGE"
  inline="$(mktemp -d "$TMP_DIR/XXXXXX")"; python3 -I "$HERE/project-checks.py" inline-scripts "$inline"
  # Its rules come from semgrep.dev: a download that hangs is stopped and tried once more
  for try in 1 2; do
    rc=0; docker run --rm --label "$LABEL" -u "$(id -u):$(id -g)" -e HOME=/tmp -e SEMGREP_RULES="$SEMGREP_RULES" -v "$ROOT:/src" -v "$inline:/inline:ro" -w /src \
      "$SEMGREP_IMAGE" timeout 540 semgrep scan "${flags[@]}" --error --quiet --text . /inline || rc=$?
    case $rc in 124|143) echo "Semgrep took more than 9 minutes (try $try of 2)" >&2 ;; *) break ;; esac
  done
  rm -rf "$inline"
  [ "$rc" = 0 ] || bad=1   # the other scanners still say what they find
  if any '.github/workflows/*' 'action.yml' '*/action.yml'; then
    step "GitHub Actions — zizmor (medium severity and up fails, offline)"
    local z; z="$("$HERE/get-tool.sh" zizmor)"
    env -u GH_TOKEN -u GITHUB_TOKEN "$z" --offline --no-progress --quiet --min-severity medium "$ROOT"
  fi
  if iac; then
    step "Infrastructure as code — Trivy (HIGH/CRITICAL)"
    local ign; ign="$(mktemp "$TMP_DIR/XXXXXX")"; trivy_ignores . > "$ign"
    pull "$TRIVY_IMAGE"
    docker run --rm --label "$LABEL" -v "$ROOT:/src:ro" -v "$ign:/trivyignore:ro" -v local-ci-trivy:/root/.cache -w /src "$TRIVY_IMAGE" \
      config --quiet --severity HIGH,CRITICAL --exit-code 1 --ignorefile /trivyignore \
      --skip-dirs '**/node_modules' --skip-dirs '**/vendor' --skip-dirs '**/.terraform' /src
    rm -f "$ign"
  fi
  # Each check runs only where its subject exists (webhook receivers, private registries, Compose, release workflows)
  step "Project checks — webhooks, dependency sources, container runtime, SLSA"
  python3 -I "$HERE/project-checks.py" all
  return "$bad"
}
iac() {
  any '*Dockerfile*' '*.tf' '*.tofu' '*.tfvars' '*Chart.yaml' '*kustomization.yaml' '*kustomization.yml' '*ansible.cfg' '*playbook*.yml' '*.bicep' && return 0
  [ -n "$(tracked '*.yml' '*.yaml' | xargs -0 grep -lE '^(kind: |AWSTemplateFormatVersion)' /dev/null 2>/dev/null | head -1)" ]
}
# trivy_ignores DIR [DOCKERFILE] — DIR/.trivyignore plus the accepted findings
trivy_ignores() { if [ -f "$1/.trivyignore" ]; then cat "$1/.trivyignore"; echo; fi; accepted trivy ${2:+"$2"}; }

# True when package.json in $1 has a real "test" script (not npm's placeholder).
has_test_script() { node -e 'const t=require(process.argv[1]+"/package.json").scripts?.test; process.exit(t && !/no test specified/.test(t) ? 0 : 1)' "$ROOT/$1"; }

# contracts — what this change breaks for others, against the base of the pull request (or of this branch)
contracts() {
  local base="${CI_BASE:-}"
  if [ -z "$base" ] && [ "${CI:-}" != true ]; then base="$(git merge-base HEAD origin/HEAD 2>/dev/null || true)"; fi
  if [ -z "$base" ]; then step "API and migrations"; skip "no pull request to compare"; return 0; fi
  step "API compatibility"; python3 -I "$HERE/contracts.py" api "$base"
  step "Migrations"; python3 -I "$HERE/contracts.py" migrations "$base"
}

# "database": "postgres" | "mysql" and commands.migrate (and rollback): run on a new, empty, local server that is thrown
# away. In CI only: there no .env of yours is around that could lead to a real one.
database() {
  local kind migrate rollback id port rc=0 n
  kind="$(manifest database)" migrate="$(manifest commands migrate)" rollback="$(manifest commands rollback)"
  [ -n "$kind" ] && [ -n "$migrate" ] || return 0
  step "Migrations on an empty $kind"
  [ "${CI:-}" = true ] || { skip "CI only"; return 0; }
  MADE=1
  local pass; pass="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
  if [ "$kind" = postgres ]; then
    pull "$POSTGRES_IMAGE"
    id="$(POSTGRES_PASSWORD="$pass" docker run -d --rm --label "$LABEL" -e POSTGRES_PASSWORD -e POSTGRES_DB=ci -p 127.0.0.1::5432 "$POSTGRES_IMAGE")"
    ready() { docker exec "$id" pg_isready -q -h 127.0.0.1; }
    port="$(docker port "$id" 5432/tcp | head -1)"
  else
    pull "$MYSQL_IMAGE"
    id="$(MYSQL_ROOT_PASSWORD="$pass" docker run -d --rm --label "$LABEL" -e MYSQL_ROOT_PASSWORD -e MYSQL_DATABASE=ci -p 127.0.0.1::3306 "$MYSQL_IMAGE")"
    ready() { docker exec "$id" mysqladmin ping -h 127.0.0.1 --silent >/dev/null 2>&1; }
    port="$(docker port "$id" 3306/tcp | head -1)"
  fi
  port="${port##*:}"
  for n in $(seq 90); do ready && break; [ "$n" -lt 90 ] || rc=1; sleep 1; done
  if [ "$rc" = 0 ]; then
    (
      if [ "$kind" = postgres ]; then
        export DB_CONNECTION=pgsql DB_USERNAME=postgres DATABASE_URL="postgresql://postgres:$pass@127.0.0.1:$port/ci" PGHOST=127.0.0.1 PGPORT="$port" PGUSER=postgres PGPASSWORD="$pass" PGDATABASE=ci
      else export DB_CONNECTION=mysql DB_USERNAME=root DATABASE_URL="mysql://root:$pass@127.0.0.1:$port/ci" MYSQL_HOST=127.0.0.1 MYSQL_TCP_PORT="$port" MYSQL_PWD="$pass"; fi
      export DB_HOST=127.0.0.1 DB_PORT="$port" DB_DATABASE=ci DB_PASSWORD="$pass"
      bash -c "$migrate" </dev/null && { [ -z "$rollback" ] || { echo "rollback, and once more:"; bash -c "$rollback" </dev/null && bash -c "$migrate" </dev/null; }; }
    ) || rc=1
  else echo "✗ the database did not start" >&2; fi
  docker rm -f -v "$id" >/dev/null
  return $rc
}
# manifest KEY [NAME] — a text of .project-setup.json, or nothing
manifest() {
  python3 -I -c '
import json, sys
try: v = json.load(open(".project-setup.json"))
except FileNotFoundError: v = {}
for k in sys.argv[1:]: v = v.get(k, "") if isinstance(v, dict) else ""
print(v if isinstance(v, str) else "")' "$@"
}

# Rules about the structure of the code: the project's own tools, when it has configured them
architecture() {
  local d f
  if [ -f .project-setup.json ] && [ -n "$(dirs_with package.json; dirs_with composer.json; dirs_with go.mod; dirs_with Cargo.toml; dirs_with pyproject.toml)" ]; then
    step "Project boundaries"; python3 -I "$HERE/ci-plan.py" boundaries
  fi
  for d in $(for f in .dependency-cruiser.js .dependency-cruiser.cjs .dependency-cruiser.mjs .dependency-cruiser.json; do dirs_with "$f"; done); do
    step "dependency-cruiser — $d"
    if [ -x "$d/node_modules/.bin/depcruise" ]; then (cd "$d" && if [ -d src ]; then node_modules/.bin/depcruise src; else node_modules/.bin/depcruise --exclude node_modules .; fi); else missing depcruise; fi
  done
  for d in $({ dirs_with .importlinter; git grep -lF '[tool.importlinter]' -- pyproject.toml '*/pyproject.toml' | parents; } | sort -u | touched); do
    step "import-linter — $d"; if have lint-imports; then (cd "$d" && lint-imports); else skip "lint-imports not installed (install it in commands.lint)"; fi
  done
  for d in $(dirs_with deptrac.yaml); do
    step "deptrac — $d"; if [ -x "$d/vendor/bin/deptrac" ]; then (cd "$d" && vendor/bin/deptrac analyse --no-progress); else missing deptrac; fi
  done
}

quality() {
  local d f SKIP="$UNTOUCHED"
  for d in $(dirs_with package-lock.json); do
    step "Lockfile in sync + install — $d (npm ci --ignore-scripts)"
    (cd "$d" && npm ci --ignore-scripts --no-audit --no-fund --silent)
  done
  for d in $(dirs_with pnpm-lock.yaml); do
    step "Lockfile in sync + install — $d (pnpm --frozen-lockfile)"
    (cd "$d" && pnpm install --frozen-lockfile --ignore-scripts --silent)
  done
  for d in $(dirs_with yarn.lock); do
    step "Lockfile in sync + install — $d (yarn)"
    if ! have yarn; then missing yarn; continue; fi
    if grep -q '^__metadata:' "$d/yarn.lock"; then (cd "$d" && yarn install --immutable --mode=skip-build >/dev/null); else (cd "$d" && yarn install --frozen-lockfile --ignore-scripts --silent); fi
  done
  for d in $(dirs_with bun.lock); do
    step "Lockfile in sync + install — $d (bun)"
    if have bun; then (cd "$d" && bun install --frozen-lockfile --ignore-scripts >/dev/null); else skip "bun not installed (optional)"; fi
  done
  for d in $(dirs_with composer.lock); do
    step "composer.json valid + install — $d"
    (cd "$d" && composer validate --no-check-publish --no-interaction && composer install --no-scripts --no-interaction --quiet)
  done

  if any '*.js' '*.mjs' '*.cjs'; then
    step "JavaScript syntax"
    tracked '*.js' '*.mjs' '*.cjs' | xargs -0 -n 1 node --check
  fi
  if any '*.php'; then
    step "PHP syntax"
    tracked '*.php' | xargs -0 -n 1 -P 4 php -l -d display_errors=1 >/dev/null
  fi
  if any '*.py'; then
    step "Python syntax"
    tracked '*.py' | xargs -0 python3 -c 'import ast,sys; [ast.parse(open(f,encoding="utf-8").read(), f) for f in sys.argv[1:]]'
  fi

  for d in $(dirs_with package.json); do
    if has_test_script "$d"; then
      step "Tests — $d"
      if [ -f "$d/pnpm-lock.yaml" ]; then (cd "$d" && pnpm test); elif [ -f "$d/yarn.lock" ]; then (cd "$d" && yarn test); else (cd "$d" && npm test); fi
    elif [ -n "$(git ls-files -- "$d/*.test.js" "$d/*.test.mjs" | { grep -v -E "$EXCLUDE" || true; })" ]; then
      step "Tests — $d (node --test)"
      (cd "$d" && node --test)
    fi
  done
  for d in $(dirs_with phpunit.xml); do
    step "Tests — $d (phpunit)"
    (cd "$d" && vendor/bin/phpunit)
  done
  for d in $(dirs_with go.mod); do
    step "Go — vet + tests — $d"
    if have go; then (cd "$d" && go vet ./... && go test ./...); else missing go; fi
  done
  # Libraries compiled by an earlier run (see ci.yml); Cargo decides by version and time what still counts
  # For these two commands only: the project's own may look for target/
  local cargo=(cargo); [ -z "${CI_BUILD_CACHE:-}" ] || cargo=(env "CARGO_TARGET_DIR=$CI_BUILD_CACHE/cargo" CARGO_INCREMENTAL=0 cargo)
  for d in $(dirs_with Cargo.toml); do
    [ -f "$d/Cargo.lock" ] || continue
    step "Rust — clippy + tests — $d"
    if have cargo; then (cd "$d" && "${cargo[@]}" clippy --all-targets --locked -- -D warnings && "${cargo[@]}" test --locked); else missing cargo; fi
  done
  # What the tests and tools above wrote (coverage, JUnit, perf-results.json), plus locale files, templates, fixtures
  step "Quality — coverage, test results, performance, i18n, accessibility, fixtures"
  local qbase="${CI_BASE:-}"
  if [ -z "$qbase" ] && [ "${CI:-}" != true ]; then qbase="$(git merge-base HEAD origin/HEAD 2>/dev/null || true)"; fi
  python3 -I "$HERE/quality.py" all ${qbase:+--base "$qbase"}

  if [ -n "$(shell_files | head -c1)" ]; then
    step "Shell scripts (shellcheck, warnings and errors)"
    # The version decides the checks (older ones miss SC2337 or report false SC2218): the pinned one, the same on every
    # machine and runner; an installed one only when the pinned one can't be fetched (offline). Say which ran
    local sc; sc="$("$HERE/get-tool.sh" shellcheck 2>/dev/null || command -v shellcheck || true)"
    if [ -n "$sc" ]; then echo "  $("$sc" --version | sed -n 's/^version: /shellcheck /p')"; shell_files | xargs -0 "$sc" -S warning; else missing shellcheck; fi
  fi
  if any '.github/workflows/*'; then
    step "Workflows (actionlint)"
    "$(command -v actionlint || "$HERE/get-tool.sh" actionlint)"
  fi
  if [ -n "$(compose_files)" ]; then
    step "Compose files"
    while IFS= read -r f; do
      local env=() ex tmp v ok
      ex="$(dirname "$f")/.env.example"
      [ -f "$ex" ] && env=(--env-file "$ex")
      docker compose ${env[@]+"${env[@]}"} -f "$f" config --quiet --no-interpolate 2>/dev/null && continue
      # Validate a throwaway copy, interpolated the way Compose reads it (--no-interpolate
      # can't parse "${VAR:-x}:/path" volumes): .env from .env.example, every *.env from its
      # *.env.example (env_file: entries), and required ${VAR:?…} the example leaves empty
      # set to a placeholder. The user's real values are never needed.
      tmp="$(mktemp -d "$TMP_DIR/XXXXXX")"; cp -R "$(dirname "$f")/." "$tmp/"
      if [ -f "$ex" ]; then cp "$ex" "$tmp/.env"; else : > "$tmp/.env"; fi
      for e in "$tmp"/*.env.example; do [ -f "$e" ] && [ ! -e "${e%.example}" ] && cp "$e" "${e%.example}"; done
      for v in $(grep -oE '\$\{[A-Za-z_][A-Za-z0-9_]*:?\?' "$f" | sed -E 's/^\$\{//; s/:?\?$//' | sort -u); do
        grep -qE "^${v}=." "$tmp/.env" || printf '%s=/tmp/ci-placeholder\n' "$v" >> "$tmp/.env"
      done
      ok=0; docker compose --project-directory "$tmp" -f "$tmp/$(basename "$f")" config --quiet || ok=$?
      rm -rf "$tmp"
      [ "$ok" = 0 ] || { echo "✗ $f is not a valid Compose file (above)" >&2; return 1; }
    done < <(compose_files)
  fi
  for d in $(dirs_with kustomization.yaml); do
    step "Kustomize build — $d"
    if ! have kustomize; then missing kustomize; continue; fi
    # A template ships X.example.yaml where a deployment has X.yaml: build with the example
    local made=() e rc=0
    for e in "$d"/*.example.yaml; do
      [ -f "$e" ] && [ ! -e "${e%.example.yaml}.yaml" ] || continue
      cp "$e" "${e%.example.yaml}.yaml"; made+=("${e%.example.yaml}.yaml")
    done
    kustomize build --enable-helm "$d" >/dev/null || rc=$?
    [ ${#made[@]} -eq 0 ] || rm -f "${made[@]}"
    [ "$rc" -eq 0 ] || return "$rc"
  done
  # The project's own checks: "commands" in .project-setup.json, for what isn't detected above
  local name cmd own; own="$(mktemp "$TMP_DIR/XXXXXX")"
  python3 -I -c '
import json
try: own = json.load(open(".project-setup.json")).get("commands", {})
except FileNotFoundError: own = {}
for k in ("lint", "typecheck", "check", "test", "build"):
    if isinstance(own.get(k), str): print(k, own[k], sep="\t", end="\0")' > "$own"   # a file: a broken manifest must fail the check
  while IFS=$'\t' read -r -d '' name cmd; do
    step "Project command — $name: $cmd"
    bash -c "$cmd" </dev/null
  done < "$own"
  rm -f "$own"
  database
  contracts
  architecture
  # Native validators, where the machine has them: Trivy already checked these files (codescan)
  for d in $(dirs_with Chart.yaml); do
    step "Helm lint — $d"; if have helm; then helm lint "$d"; else skip "helm not installed (optional)"; fi
  done
  for d in $(git ls-files -- '*.tf' '*.tofu' | { grep -vE "$EXCLUDE" || true; } | parents); do
    step "Terraform/OpenTofu format — $d"
    if have tofu; then tofu -chdir="$d" fmt -check -diff; elif have terraform; then terraform -chdir="$d" fmt -check -diff; else skip "neither tofu nor terraform installed (optional)"; fi
  done
  # What npm would publish must not carry local AI files
  for d in $(dirs_with package.json); do
    node -e 'const p = require(process.argv[1]); process.exit(p.name && p.version && !p.private ? 0 : 1)' "$ROOT/$d/package.json" 2>/dev/null || continue
    step "npm package contents — $d"
    (cd "$d" && npm pack --dry-run --ignore-scripts --json 2>/dev/null) | node -e 'let r=""; process.stdin.on("data", c => r += c).on("end", () => process.stdout.write(JSON.parse(r)[0].files.map(f => f.path + "\0").join("")))' \
      | "$HERE/privacy-check.sh" paths
  done
}

images() {
  local f tag ign cid ctx out kept="" cache SKIP="$UNTOUCHED"
  # Layers of an earlier run (see ci.yml). Only Docker's containerd image store can write them
  if [ -n "${CI_BUILD_CACHE:-}" ]; then
    if grep -q containerd <<< "$(docker info -f '{{.DriverStatus}}')"; then kept="$CI_BUILD_CACHE/images"; mkdir -p "$kept"; else skip "no layer cache: Docker here has no containerd image store"; fi
  fi
  while IFS= read -r -d '' f; do
    [ -n "$(dirname "$f" | touched)" ] || continue
    tag="local-ci/$(printf '%s' "$f" | tr -c 'a-zA-Z0-9' '-' | tr 'A-Z' 'a-z'):ci-$(printf '%s' "$LABEL" | cksum | cut -d' ' -f1)"
    step "Image build + Trivy (HIGH/CRITICAL, fixable) — $f"
    MADE=1
    # The Dockerfile's own folder, unless a comment in it says "Build context: the repository root"
    ctx="$(dirname "$f")"; ! grep -q '^#.*Build context: the repository root' "$f" || ctx=.
    cache=()
    if [ -n "$kept" ]; then
      kept="$CI_BUILD_CACHE/images/$(basename "${tag%:*}")"
      [ ! -f "$kept/index.json" ] || cache+=(--cache-from "type=local,src=$kept")
      [ "${CI_BUILD_SAVE:-}" != true ] || cache+=(--cache-to "type=local,dest=$kept.new,mode=max")
    fi
    out="$(docker build ${cache[@]+"${cache[@]}"} --progress=plain --label "$LABEL" -f "$f" -t "$tag" "$ctx" 2>&1)" || { tail -n 60 <<< "$out"; exit 1; }   # -q hides what the failed command said
    if [ -n "$kept" ] && [ -d "$kept.new" ]; then rm -rf "$kept"; mv "$kept.new" "$kept"; fi   # a new folder: the old one would only grow
    # A .trivyignore next to the Dockerfile (each entry with its reason) applies to that image only
    ign="$(mktemp "$TMP_DIR/XXXXXX")"; trivy_ignores "$(dirname "$f")" "$f" > "$ign"
    pull "$TRIVY_IMAGE"
    docker run --rm --label "$LABEL" -v /var/run/docker.sock:/var/run/docker.sock -v "$ign:/trivyignore:ro" -v local-ci-trivy:/root/.cache "$TRIVY_IMAGE" \
      image --quiet --ignorefile /trivyignore --severity HIGH,CRITICAL --ignore-unfixed --exit-code 1 "$tag"
    rm -f "$ign"
    step "Image contents (no AI-tool or Graphify files) — $f"
    cid="$(docker create "$tag" /none)"
    docker export "$cid" | tar -tf - | tr '\n' '\0' | "$HERE/privacy-check.sh" paths
    docker rm -f "$cid" >/dev/null; docker rmi -f "$tag" >/dev/null
  done < <(tracked 'Dockerfile' '*/Dockerfile' 'Dockerfile.*' '*/Dockerfile.*')
}

sbom() {
  local out="$1" f; mkdir -p "$out"; out="$(cd "$out" && pwd)"
  step "SBOM — CycloneDX and SPDX"
  pull "$TRIVY_IMAGE"
  for f in cyclonedx:sbom.cdx.json spdx-json:sbom.spdx.json; do
    docker run --rm --label "$LABEL" -v "$ROOT:/src:ro" -v local-ci-trivy:/root/.cache "$TRIVY_IMAGE" fs --quiet --format "${f%%:*}" \
      --skip-dirs '**/.claude' --skip-dirs '**/graphify-out' /src > "$out/${f#*:}"
    [ -s "$out/${f#*:}" ] || { echo "✗ empty ${f#*:}" >&2; return 1; }
    if grep -qE 'graphify-out|CLAUDE\.md|/\.claude/' "$out/${f#*:}"; then echo "✗ ${f#*:} names local AI files" >&2; return 1; fi
  done
  ls -l "$out"
}

release() {
  step "Release readiness"
  python3 -I "$HERE/release-check.py" "$@"
}

case "$MODE" in
  release) shift; release "$@" ;;
  sbom) sbom "${2:-sbom}" ;;
  security) security ;;
  codescan) codescan ;;
  quality) quality ;;
  images) images ;;
  cleanup) cleanup; exit 0 ;;
  quick) security; codescan; quality ;;
  all) security; codescan; quality; images ;;
  *) echo "usage: $0 [all|quick|security|codescan|quality|images|sbom|release|cleanup]" >&2; exit 2 ;;
esac
printf '\n\033[1;32m✓ %s checks passed\033[0m\n' "$MODE"
