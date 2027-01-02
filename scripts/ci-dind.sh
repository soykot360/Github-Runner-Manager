#!/usr/bin/env bash
# Runs one CI job's command in a throwaway Docker-in-Docker sandbox (CI mode "dind"): tools, images, builds, databases
# and volumes all live inside it and disappear with it. The runner itself needs only bash, git and Docker.
#
#   scripts/ci-dind.sh [--tools] [-e VAR]... COMMAND [ARG...]   run COMMAND on a copy of the workspace
#   scripts/ci-dind.sh --cleanup                                last step of every job, also after a failure or a cancel
#
#   --tools       install what the tracked files need: Node.js, PHP (version from composer.json), Go, Rust, kustomize, Helm
#   -e VAR        pass this variable on (by name, so secrets stay off the command line)
#   CI_DIND_APK   extra Alpine packages the command needs (e.g. "github-cli")
#   CI_DIND_OUT   a folder of the workspace copied back to the runner when COMMAND passed
#   CI_BUILD_CACHE   a folder of the runner with earlier build results, for COMMAND; copied back when CI_BUILD_SAVE=true
#
# stdin and stdout are COMMAND's own; what this script says goes to stderr. What COMMAND writes to $GITHUB_OUTPUT and
# $GITHUB_STEP_SUMMARY is handed back to the job. In a workflow step call it with `exec`: a cancel signals only the
# step's own shell, which would die and leave this script running.
#
# The sandbox goes away whatever happens: on exit (passed or failed), by the --cleanup step (job cancelled), before the
# runner's next job, and by itself after MAX_SECONDS (runner killed). It runs privileged, as Docker-in-Docker must: a
# self-hosted runner that offers this is for trusted contributors only, like any runner with access to Docker.
set -euo pipefail

[ "${GITHUB_ACTIONS:-}" = true ] || { echo "CI only: it copies the whole workspace, and --cleanup empties it" >&2; exit 2; }
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${GITHUB_WORKSPACE:?}"
case "$HERE/" in "$ROOT"/*) ;; *) echo "$HERE is not in the workspace $ROOT" >&2; exit 2 ;; esac
# shellcheck source=/dev/null
. "$HERE/tool-versions.env"
MAX_SECONDS=9000   # longer than any job's timeout-minutes
# Everything GNU the scripts rely on (the image itself is busybox)
PACKAGES="bash coreutils curl findutils gawk git grep jq python3 sed tar xz"
# A runner takes one job at a time, so whatever carries its label is this job's or a leftover. With the repository:
# runners of two repositories may share a name and a Docker daemon
LABEL="ci-dind=${RUNNER_NAME:-local}${GITHUB_REPOSITORY:+@$GITHUB_REPOSITORY}"

# -v: the sandbox's /var/lib/docker is an anonymous volume
remove_sandboxes() {
  local i ids
  for i in 1 2 3 4 5; do
    ids="$(docker ps -aq --filter "label=$LABEL")" || return 1
    [ -n "$ids" ] || return 0
    # shellcheck disable=SC2086 # container ids
    docker rm -f -v $ids >/dev/null 2>&1 || sleep "$i"
  done
  [ -z "$(docker ps -aq --filter "label=$LABEL")" ] || { echo "::warning::a CI sandbox is still on the runner" >&2; return 1; }
}

if [ "${1:-}" = --cleanup ]; then
  rc=0; remove_sandboxes || rc=1
  cd "$ROOT" && find . -mindepth 1 -delete || rc=1
  if [ "$rc" = 0 ]; then echo "✓ sandbox, its volume and the workspace are gone"; else echo "::error::the runner is not clean"; fi
  exit "$rc"
fi

usage() { echo "usage: $0 [--tools] [-e VAR]... COMMAND [ARG...] | --cleanup" >&2; exit 2; }
tools=no pass=()
while [ $# -gt 0 ]; do
  case "$1" in
    --tools) tools=yes; shift ;;
    -e) [ $# -ge 2 ] || usage; pass+=(-e "$2"); shift 2 ;;
    -*) usage ;;
    *) break ;;
  esac
done
[ $# -gt 0 ] || usage
# What scripts ask a runner: "am I in CI" decides whether a missing tool fails a check
for v in CI RUNNER_ENVIRONMENT GITHUB_ACTIONS GITHUB_REPOSITORY GITHUB_SERVER_URL GITHUB_API_URL GITHUB_SHA GITHUB_REF GITHUB_REF_NAME GITHUB_EVENT_NAME GITHUB_RUN_ID; do pass+=(-e "$v"); done

remove_sandboxes
trap 'remove_sandboxes || true' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

{
  echo "::group::Docker-in-Docker sandbox"
  # What runs in it, nested containers included, gets three quarters of the memory now free: a job that wants more fails
  # alone, instead of the kernel killing the runner or another service of the same machine
  mem="$(awk '/^MemAvailable:/ { print int($2 * 3 / 4) "k" }' /proc/meminfo)"
  # Every sandbox starts without images, which would soon hit Docker Hub's anonymous pull limit: Hub images come through
  # Google's public mirror (Docker falls back to Hub by itself; images pinned by digest are the same bytes either way)
  # The same bytes (pinned by digest) from the mirror when Hub fails, and both again: a busy registry fails no job
  image="$DIND_IMAGE"
  for i in 1 2 3; do
    for image in "$DIND_IMAGE" "mirror.gcr.io/library/${DIND_IMAGE/:*@/@}"; do
      if docker image inspect "$image" >/dev/null 2>&1 || docker pull -q "$image"; then break 2; fi
    done
    sleep $((i * 5))
  done
  box="$(docker run -d --rm --init --privileged --memory "$mem" --memory-swap "$mem" --label "$LABEL" -e DOCKER_TLS_CERTDIR= --entrypoint timeout "$image" \
    "$MAX_SECONDS" dockerd-entrypoint.sh dockerd --host=unix:///var/run/docker.sock --registry-mirror=https://mirror.gcr.io)"
  # shellcheck disable=SC2086 # lists of packages
  docker exec "$box" sh -c 'for i in 1 2 3; do apk add -q --no-cache "$@" && exit; sleep 5; done; exit 1' sh $PACKAGES ${CI_DIND_APK:-}
  docker exec "$box" mkdir /ci /work
  tar -C "$ROOT" -cf - . | docker exec -i "$box" tar -C /work -xof -
  if [ -n "${CI_BUILD_CACHE:-}" ]; then
    mkdir -p "$CI_BUILD_CACHE"; docker exec "$box" mkdir /ci/build
    tar -C "$CI_BUILD_CACHE" -cf - . | docker exec -i "$box" tar -C /ci/build -xof -
    pass+=(-e CI_BUILD_CACHE=/ci/build -e CI_BUILD_SAVE)
  fi
  if [ "$tools" = yes ]; then
    docker exec -i -w /work -e COREPACK_VERSION="$COREPACK_VERSION" "$box" bash -euo pipefail -s <<'BOX'
has() { local f; for f in "$@"; do [ -z "$(git ls-files -- "$f" "*/$f" | grep -vE '(^|/)(node_modules|vendor)/' | head -1)" ] || return 0; done; return 1; }
add() { local i; for i in 1 2 3; do apk add -q --no-cache "$@" && return; sleep 5; done; return 1; }
if has package.json package-lock.json pnpm-lock.yaml yarn.lock '*.js' '*.mjs' '*.cjs'; then
  add nodejs npm icu-data-full   # all languages, not only English: number and date formats
  # pnpm and Yarn in the version "packageManager" names; Node.js itself no longer brings corepack
  if has pnpm-lock.yaml yarn.lock; then npm install -g --silent --ignore-scripts "corepack@$COREPACK_VERSION" && corepack enable; fi
fi
if has composer.json '*.php'; then
  v="$(git ls-files -z -- composer.json '*/composer.json' | xargs -0r jq -r '.require.php // empty' | grep -oE '[0-9]+\.[0-9]+' | sort -V | tail -1 || true)"
  p="php$(tr -d . <<< "${v:-8.4}")"
  apk search -qx "$p" | grep -q . || { echo "::error::PHP $v is not in the sandbox's Alpine release: use another version, or CI mode normal (project-setup update --ci-mode normal)"; exit 1; }
  want="bcmath ctype curl dom exif fileinfo gd iconv intl mbstring mysqli mysqlnd opcache openssl pcntl pdo pdo_mysql pdo_pgsql pdo_sqlite phar posix session simplexml soap sockets sodium sqlite3 tokenizer xml xmlreader xmlwriter zip"
  want="$want $(git ls-files -z -- composer.json '*/composer.json' | xargs -0r jq -r '.require // {} | keys[] | select(test("^ext-[a-z0-9_]+$")) | .[4:]' | tr '\n' ' ')"
  # What PHP has built in is no package; what is missing altogether, Composer names
  apk search -q "$p-*" | sort -u > /tmp/php-packages
  add "$p" composer icu-data-full $(for e in $want; do for n in "$p-$e" "$p-pecl-$e"; do grep -xF -- "$n" /tmp/php-packages || true; done; done | sort -u)
  ln -sf "/usr/bin/$p" /usr/local/bin/php
  echo memory_limit=-1 > "/etc/$p/conf.d/99-ci.ini"   # as setup-php does in CI mode normal: the sandbox has a limit of its own
  # Alpine's composer always runs on its newest PHP, which has none of these extensions
  printf '#!/bin/sh\nexec /usr/local/bin/php /usr/bin/composer.phar "$@"\n' > /usr/local/bin/composer
  chmod +x /usr/local/bin/composer
fi
if has go.mod; then
  add go
  # govulncheck reports the toolchain's own advisories: Go's newest release, not Alpine's
  go env -w "GOTOOLCHAIN=$(curl -fsS --retry 3 'https://go.dev/VERSION?m=text' | head -n1)"
fi
if has Cargo.toml; then add build-base cargo rust rust-clippy; fi
if has kustomization.yaml Chart.yaml; then add helm kustomize; fi
BOX
  fi
  for i in $(seq 60); do
    docker exec "$box" docker info >/dev/null 2>&1 && break
    [ "$i" -lt 60 ] || { docker logs "$box" 2>&1 | tail -40; echo "::error::Docker did not start in the sandbox"; exit 1; }
    sleep 1
  done
  echo "::endgroup::"
} >&2

# In the background, so a cancel reaches the traps at once instead of after COMMAND
# umask: some Docker hosts hand down 0, and every file COMMAND creates would be world-writable
rc=0
docker exec -i -w /work -e GITHUB_OUTPUT=/ci/output -e GITHUB_STEP_SUMMARY=/ci/summary "${pass[@]}" "$box" sh -c 'umask 022; exec "$@"' sh "$@" <&0 &
wait "$!" || rc=$?
if [ "$rc" != 0 ] && docker exec "$box" grep -qE '^oom_kill [1-9]' /sys/fs/cgroup/memory.events 2>/dev/null; then
  echo "::error::the job ran out of memory: its sandbox may use $mem, three quarters of what was free on the runner" >&2
fi
for f in output:GITHUB_OUTPUT summary:GITHUB_STEP_SUMMARY; do
  host="${f#*:}"
  docker exec "$box" sh -c "cat /ci/${f%%:*} 2>/dev/null || true" >> "${!host:-/dev/null}"
done
if [ "$rc" = 0 ] && [ -n "${CI_DIND_OUT:-}" ]; then
  docker exec "$box" tar -C /work -cf - "$CI_DIND_OUT" | tar -C "$ROOT" -xof -
fi
if [ "$rc" = 0 ] && [ -n "${CI_BUILD_CACHE:-}" ] && [ "${CI_BUILD_SAVE:-}" = true ]; then
  find "$CI_BUILD_CACHE" -mindepth 1 -delete
  docker exec "$box" tar -C /ci/build -cf - . | tar -C "$CI_BUILD_CACHE" -xof -
fi
exit "$rc"
