#!/usr/bin/env python3
"""Licences of the locked dependencies, against this project's policy.

  licenses.py [check]     exit 1 when the policy denies one; everything else is only reported
  licenses.py report      every package with its licence, as JSON

Policy: .github/license-policy.json; without it nothing is denied, and copyleft and unknown licences are listed for review.
  {"default": {"deny": ["AGPL-3.0-only"], "review": ["GPL-*"], "unknown": "review"}, "public": {…}, "private": {…}}
"public", "private" or "internal" adds to "default" for a repository of that visibility ($REPO_VISIBILITY). Names are SPDX
identifiers, * matches the rest; "unknown" is review or deny. An accepted package is an entry of security-exceptions.json:
scanner "license", id "PKG-name". Licences come from package-lock.json and composer.lock; other lockfiles need
OSV-Scanner, which asks deps.dev (it sends package names and versions) unless OFFLINE=1: then they are unknown, and said so.
This is a list to look at, not legal advice: what a licence asks of you depends on how you use and distribute the package.
"""
import fnmatch
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
REVIEW = ["AGPL-*", "GPL-*", "LGPL-*", "MPL-*", "EPL-*", "CDDL-*", "EUPL-*", "SSPL-*", "BUSL-*", "CC-BY-NC*", "CC-BY-SA*", "OSL-*", "Elastic-*", "Commons-Clause", "UNLICENSED"]
VENDORED = re.compile(r"(^|/)(node_modules|vendor|dist|build|\.next|target|graphify-out)/")


def load(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def policy():
    try:
        p = load(".github/license-policy.json")
    except FileNotFoundError:
        return {"deny": [], "review": REVIEW, "unknown": "review"}
    except ValueError as e:
        sys.exit(f"✗ .github/license-policy.json: {e}")
    if not isinstance(p, dict) or set(p) - {"default", "public", "private", "internal"}:
        sys.exit('✗ license-policy.json: an object with "default", "public", "private", "internal"')
    out = {"deny": [], "review": [], "unknown": "review"}
    for part in (p.get("default", {}), p.get(os.environ.get("REPO_VISIBILITY") or "private", {})):
        if not isinstance(part, dict) or set(part) - set(out) or part.get("unknown", "review") not in ("review", "deny") \
           or any(not isinstance(part.get(k, []), list) or not all(isinstance(x, str) for x in part.get(k, [])) for k in ("deny", "review")):
            sys.exit('✗ license-policy.json: each part has "deny" and "review" (lists of SPDX identifiers) and "unknown" (review or deny)')
        out["deny"] += part.get("deny", [])
        out["review"] += part.get("review", [])
        out["unknown"] = part.get("unknown", out["unknown"])
    return out


def tokens(text):
    return re.findall(r"\(|\)|[A-Za-z0-9.+:-]+", text)


def family(name):
    return re.sub(r"(-only|-or-later|\+)$", "", name.lower())


def rate(text, p):
    """ok | review | deny | unknown, of an SPDX expression: OR takes the mildest side, AND the strictest."""
    order = ["ok", "review", "unknown", "deny"]

    def one(name):
        if not name or name.upper() in ("NOASSERTION", "NONE", "UNKNOWN", "NON-STANDARD") or name.upper().startswith(("LICENSEREF", "SEE")):
            return "unknown"
        for level in ("deny", "review"):
            for rule in p[level]:
                # GPL-3.0, GPL-3.0+, GPL-3.0-only and GPL-3.0-or-later count as one: older names are common
                if fnmatch.fnmatchcase(name.lower(), rule.lower()) or fnmatch.fnmatchcase(family(name), family(rule)):
                    return level
        return "ok"

    toks, i = tokens(text), 0

    def atom():
        nonlocal i
        if i >= len(toks):
            raise ValueError
        t = toks[i]
        i += 1
        if t == "(":
            r = either()
            if i >= len(toks) or toks[i] != ")":
                raise ValueError
            i += 1
            return r
        if t == ")" or t.upper() in ("AND", "OR", "WITH"):
            raise ValueError
        if i < len(toks) and toks[i].upper() == "WITH":   # an exception only adds permissions
            i += 2
        return one(t)

    def both():
        nonlocal i
        r = atom()
        while i < len(toks) and toks[i].upper() == "AND":
            i += 1
            r = max(r, atom(), key=order.index)
        return r

    def either():
        nonlocal i
        r = both()
        while i < len(toks) and toks[i].upper() == "OR":
            i += 1
            r = min(r, both(), key=order.index)
        return r

    try:
        r = either()
        return r if i == len(toks) else "unknown"   # a text, not an expression
    except (ValueError, RecursionError):
        return "unknown"


def npm(path):
    for where, e in load(path).get("packages", {}).items():
        if "node_modules/" not in where or e.get("link"):
            continue
        lic = e.get("license")
        lic = lic.get("type") if isinstance(lic, dict) else lic
        yield (str(e.get("name") or where.split("node_modules/")[-1]), str(e.get("version", "")), lic if isinstance(lic, str) else "")


def composer(path):
    d = load(path)
    for e in [*d.get("packages", []), *d.get("packages-dev", [])]:
        lic = e.get("license") or []
        yield (str(e.get("name")), str(e.get("version", "")), " OR ".join(x if re.fullmatch(r"[\w.+-]+", x) else f"({x})" for x in ([lic] if isinstance(lic, str) else lic)))


def osv(path):
    """name, version, licence; None when there was no answer."""
    if os.environ.get("OFFLINE") == "1":
        return None
    try:
        tool = subprocess.run([f"{HERE}/get-tool.sh", "osv-scanner"], capture_output=True, text=True, check=True, timeout=120).stdout.strip()
        with tempfile.TemporaryDirectory() as t:
            out = subprocess.run([tool, "scan", "source", "--licenses", "--all-packages", "--format", "json", "--config", "/dev/null", "-L", os.path.abspath(path)], capture_output=True, text=True, timeout=300, cwd=t).stdout
        found = json.loads(out)["results"]
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError):
        return None
    return [(p["package"]["name"], p["package"].get("version", ""), " AND ".join(f"({x})" if " " in x else x for x in p.get("licenses") or []))
            for r in found for p in r.get("packages", [])]


def packages():
    """(lockfile, name, version, licence) and the lockfiles nothing is known about."""
    rows, silent = [], []
    with open(f"{HERE}/tool-versions.env", encoding="utf-8") as f:
        other = re.search(r'OSV_LOCKFILES="([^"]*)"', f.read()).group(1).split()
    for f in sorted(subprocess.run(["git", "ls-files", "-z"], capture_output=True, check=True).stdout.decode(errors="surrogateescape").split("\0")):
        base = os.path.basename(f)
        if VENDORED.search(f) or os.path.islink(f):
            continue
        if base in ("package-lock.json", "composer.lock"):
            try:
                rows += [(f, *r) for r in (npm if base[0] == "p" else composer)(f)]
            except (ValueError, AttributeError, TypeError):
                silent.append(f)
        elif base in (*other, "pnpm-lock.yaml", "Cargo.lock", "go.mod"):
            got = osv(f)
            silent += [f] if got is None else []
            rows += [(f, *r) for r in got or []]
    return rows, silent


def accepted():
    spec = importlib.util.spec_from_file_location("exceptions", f"{HERE}/security-exceptions.py")
    m = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(m)
    import datetime
    return [e for e in m.load(datetime.date.today())[0] if e["scanner"] == "license"], m.covers


def main():
    os.chdir(subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True).stdout.strip())
    p = policy()
    rows, silent = packages()
    if sys.argv[1:] == ["report"]:
        print(json.dumps([dict(zip(("lockfile", "package", "version", "license"), r)) for r in rows], indent=1))
        return 0
    if sys.argv[1:] not in ([], ["check"]):
        sys.exit(__doc__)
    ok, covers = accepted()
    bad, look, n = [], {}, 0
    for lock, name, version, lic in sorted(set(rows)):
        level = rate(lic, p)
        level = p["unknown"] if level == "unknown" else level
        n += 1
        if level == "ok" or any(e["id"] == f"PKG-{name}" and covers(e["scope"], lock) for e in ok):
            continue
        if level == "deny":
            bad.append(f"✗ {name} {version} ({lock}): {lic or 'licence unknown'}")
        else:
            look.setdefault(lic or "licence unknown", []).append(name)
    for lic, names in sorted(look.items()):
        print(f"to look at: {lic}: {', '.join(sorted(set(names))[:8])}{' …' if len(set(names)) > 8 else ''}")
    for f in silent:
        print(f"! licences of {f} unknown: no answer")
    print("\n".join(bad) or f"{n} package(s), none denied")
    return int(bool(bad) or bool(silent) and p["unknown"] == "deny")


if __name__ == "__main__":
    sys.exit(main())
