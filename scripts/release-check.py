#!/usr/bin/env python3
"""Is this commit ready to be released as TAG? Reads only: no tag, release, package or deployment is made.

  release-check.py [TAG]     TAG like v1.2.3; without it, the version in the manifests

Exit 1 when something failed, or could not be found out in CI ("unknown" is not "passed").
"""
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.realpath(__file__))
VERSION = r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?"
rows = []


def run(*cmd):
    p = subprocess.run(cmd, capture_output=True, text=True, errors="replace")
    return p.returncode, (p.stdout + p.stderr).strip()


def git(*a):
    code, out = run("git", *a)
    return out if code == 0 else ""


def row(level, text):
    rows.append(level)
    print({"passed": "✓", "failed": "✗", "unknown": "?", "warning": "!"}[level], re.sub(r"[\x00-\x08\x0b-\x1f\x7f]", "?", text))


def text(path):
    if os.path.islink(path):
        return ""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read(2_000_000)
    except OSError:
        return ""


def versions():
    """manifest in the root → version"""
    out = {}
    for f in ("package.json", "package-lock.json", "composer.json"):
        try:
            v = json.loads(text(f) or "{}").get("version")
        except (ValueError, AttributeError):
            v = "unreadable"
        if isinstance(v, str):
            out[f] = v[1:] if re.match(r"v\d", v) else v
    for f, pattern in (("pyproject.toml", rf'(?ms)^\[(?:project|tool\.poetry)\][^\[]*?^version\s*=\s*"({VERSION})"'), ("Cargo.toml", rf'(?ms)^\[(?:workspace\.)?package\][^\[]*?^version\s*=\s*"({VERSION})"'),
                       ("pubspec.yaml", rf"(?m)^version:\s*({VERSION})"), ("Chart.yaml", rf"(?m)^version:\s*v?({VERSION})"), ("VERSION", rf"^v?({VERSION})\s*$"), ("version.txt", rf"^v?({VERSION})\s*$")):
        if m := re.search(pattern, text(f)):
            out[f] = m.group(1)
    return out


def check(name, *cmd):
    code, out = run(*cmd)
    row("passed" if code == 0 else "failed", name + ("" if code == 0 else ":\n    " + "\n    ".join(out.splitlines()[-12:])))


def ci(commit):
    try:   # stdout alone: gh writes hints to stderr
        p = subprocess.run(["gh", "api", f"repos/{{owner}}/{{repo}}/commits/{commit}/check-runs?check_name=CI%20passed&filter=latest&per_page=100"], capture_output=True, text=True)
        runs = json.loads(p.stdout)["check_runs"]
        ours = [r for r in runs if r["app"]["slug"] == "github-actions" and r["head_sha"] == commit]
    except (OSError, ValueError, KeyError, TypeError):
        return row("unknown", "CI: GitHub gave no answer (gh installed, logged in, checks: read?)")
    if not ours:
        return row("failed", 'CI: no "CI passed" for this commit')
    row("passed" if all(r["conclusion"] == "success" for r in ours) else "failed", f"CI: {', '.join(sorted({str(r['conclusion'] or r['status']) for r in ours}))} for this commit")


def main():
    os.chdir(git("rev-parse", "--show-toplevel") or ".")
    tag = sys.argv[1] if len(sys.argv) > 1 else ""
    if tag and not re.fullmatch(r"[\w@/.+-]{1,200}", tag):
        sys.exit("✗ an unusual tag name")
    numbered = re.search(rf"(?:^|[^\d.])({VERSION})$", tag)
    commit = git("rev-parse", "HEAD")
    row("failed" if git("status", "--porcelain") else "passed", "working tree: " + ("uncommitted changes" if git("status", "--porcelain") else "clean"))
    found = versions()
    want = (numbered.group(1) if numbered else "") if tag else next(iter(found.values()), "")
    other = {f: v for f, v in found.items() if v != want}
    if tag and not numbered:
        row("warning", f"{tag} ends in no version like 1.2.3: versions and changelog are not compared")
    elif not want:
        row("unknown", "version: no tag given and none in the manifests")
    else:
        row("failed" if other else "passed", f"version {want}" + (f", but {', '.join(f'{f} says {v}' for f, v in other.items())}" if other else f" ({', '.join(found) or 'the tag only'})"))
    if tag and (at := git("rev-parse", "--verify", "--quiet", f"refs/tags/{tag}^{{commit}}")):
        row("passed" if at == commit else "failed", f"tag {tag} " + ("is this commit" if at == commit else f"exists already, on {at[:12]}"))
    log = next((f for f in ("CHANGELOG.md", "CHANGES.md", "HISTORY.md", "docs/CHANGELOG.md") if text(f)), None)
    if not log:
        row("warning", "no changelog")
    elif want:
        has = re.search(rf"(?m)^#+.*(?<![\d.]){re.escape(want)}(?![\d.-])", text(log))
        row("passed" if has else "failed", f"{log}: " + (f"has {want}" if has else f"no entry for {want}"))
    ci(commit)
    check("no AI-tool or Graphify files", f"{HERE}/privacy-check.sh", "tracked")
    check("security exceptions valid", sys.executable, "-I", f"{HERE}/security-exceptions.py", "check")
    check("licences: none denied", sys.executable, "-I", f"{HERE}/licenses.py", "check")
    tags = [t for t in git("tag", "--merged", "HEAD", "--sort=-v:refname").splitlines() if re.search(rf"{VERSION}$", t) and t != tag and "-" not in re.search(rf"{VERSION}$", t).group(0)]
    if tags:
        check(f"API unchanged or approved since {tags[0]}", sys.executable, "-I", f"{HERE}/contracts.py", "api", f"refs/tags/{tags[0]}")
        check(f"migrations harmless or approved since {tags[0]}", sys.executable, "-I", f"{HERE}/contracts.py", "migrations", f"refs/tags/{tags[0]}")
    elif git("rev-parse", "--is-shallow-repository") == "true":
        row("unknown", "API and migrations: a shallow clone knows no earlier release")
    else:
        row("passed", "no earlier release to compare with")
    if want and tags and (m := re.search(VERSION, tags[0])):
        key = lambda v: [int(x) for x in re.split(r"[-+]", v)[0].split(".")]  # noqa: E731
        row("passed" if key(want) >= key(m.group(0)) and want != m.group(0) else "failed", f"{want} after {m.group(0)}")
    bad = "failed" in rows or ("unknown" in rows and os.environ.get("CI") == "true")
    print("not ready" if bad else "ready as far as these checks see" + (", with unknowns" if "unknown" in rows else "") + "; releasing it is your decision")
    return int(bad)


if __name__ == "__main__":
    sys.exit(main())
