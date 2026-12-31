#!/usr/bin/env python3
"""Support status of what this project runs on: runtimes, base images, databases, frameworks, CI runner images, packages.

  lifecycle.py check [--base REF] [--json]   report; exit 1 only for what .project-setup.json "lifecycle" blocks
  lifecycle.py report                        the same as JSON, never failing

Found in version files, manifests, lockfiles, Dockerfiles, Compose files and workflows; never guessed. A range (">=3.9",
"^8.1") counts by the oldest version it allows. Each is: supported (lts), security_only (no more bug fixes), ending (end of
life within warn_days), end_of_life, or unknown (not in the data). Lifecycle risk is not a vulnerability: advisories are the
audits' job. Packages: npm's "deprecated" and Composer's "abandoned" marks, which their registries set; a package that just
releases rarely is never called abandoned.

Dates: lifecycle.json, from each vendor's published policy (its "source"), refreshed with kit releases; older than a year
is reported. Nothing is looked up online, nothing is upgraded.

.project-setup.json: "lifecycle": {"warn_days": 180, "block": "no" | "new"}
  block new: fail when this change brings in something at end of life that --base did not have. What was there before never
  fails a build: moving off it is planned work. Accepted for a while: .github/security-exceptions.json, scanner "lifecycle",
  id EOL-PRODUCT-VERSION (EOL-node-18), with a reason and an end date like every exception.
"""
from __future__ import annotations

import datetime
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
DATA = json.load(open(os.path.join(HERE, "lifecycle.json"), encoding="utf-8"))
IMAGES = {"node": "node", "python": "python", "php": "php", "golang": "go", "ruby": "ruby", "eclipse-temurin": "java", "openjdk": "java",
          "amazoncorretto": "java", "debian": "debian", "ubuntu": "ubuntu", "alpine": "alpine", "postgres": "postgres", "mysql": "mysql",
          "mariadb": "mariadb", "redis": "redis", "mongo": "mongo", "mcr.microsoft.com/dotnet/sdk": "dotnet", "mcr.microsoft.com/dotnet/aspnet": "dotnet",
          "mcr.microsoft.com/dotnet/runtime": "dotnet", "oven/bun": "bun", "denoland/deno": "deno"}
DEBIAN = {"buster": "10", "bullseye": "11", "bookworm": "12", "trixie": "13", "forky": "14"}
PACKAGES = {"npm": {"@angular/core": "angular", "next": "next", "vue": "vue"}, "composer": {"laravel/framework": "laravel", "symfony/framework-bundle": "symfony"},
            "python": {"django": "django"}, "ruby": {"rails": "rails"}}
# Actions GitHub has switched off (github.blog/changelog 2024-04-16 artifact v3, 2024-12-05 cache): they fail, whatever else is right
DEAD_ACTIONS = {"actions/upload-artifact": 4, "actions/download-artifact": 4, "actions/cache": 4}


def files() -> list[str]:
    out = subprocess.run(["git", "ls-files", "-z"], capture_output=True).stdout.decode(errors="replace").split("\0")
    return [f for f in out if f and not re.search(r"(^|/)(node_modules|vendor|third_party|\.git)/", f) and os.path.isfile(f)]


def text(path: str) -> str:
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read(50_000_000)
    except OSError:
        return ""


def lowest(spec: str) -> str:
    """The oldest version a requirement allows: '>=3.9,<4' → 3.9, '^8.1 || ^8.2' → 8.1, '20.x' → 20."""
    found = re.findall(r"(?<![\w.])v?(\d+(?:\.\d+){0,2})", spec or "")
    if not found:
        return ""
    return min(found, key=lambda v: tuple(int(x) for x in v.split(".")))


def detect() -> list[tuple[str, str, str]]:
    """(product, version, where)"""
    seen: list[tuple[str, str, str]] = []
    add = lambda p, v, w: v and seen.append((p, v, w))  # noqa: E731
    for f in files():
        b = os.path.basename(f)
        if b in (".nvmrc", ".node-version"):
            add("node", lowest(text(f).strip()), f)
        elif b == ".python-version":
            add("python", lowest(text(f).split()[0] if text(f).split() else ""), f)
        elif b == ".ruby-version":
            add("ruby", lowest(text(f).strip()), f)
        elif b == ".java-version":
            add("java", lowest(text(f).strip()), f)
        elif b == ".tool-versions":
            for line in text(f).splitlines():
                k, _, v = line.partition(" ")
                p = {"nodejs": "node", "python": "python", "ruby": "ruby", "golang": "go", "java": "java", "php": "php", "terraform": "terraform"}.get(k)
                if p:
                    add(p, lowest(re.sub(r"^[a-z]+-", "", v.split()[0] if v.split() else "")), f)
        elif b == "package.json":
            try:
                add("node", lowest(str((json.loads(text(f)).get("engines") or {}).get("node", ""))), f)
            except (ValueError, AttributeError):
                pass
        elif b == "composer.json":
            try:
                add("php", lowest(str((json.loads(text(f)).get("require") or {}).get("php", ""))), f)
            except (ValueError, AttributeError):
                pass
        elif b == "pyproject.toml":
            m = re.search(r'^requires-python\s*=\s*["\']([^"\']+)', text(f), re.M)
            add("python", lowest(m.group(1)) if m else "", f)
        elif b == "go.mod":
            m = re.search(r"^go (\d+\.\d+)", text(f), re.M)
            add("go", m.group(1) if m else "", f)
        elif b == "global.json":
            m = re.search(r'"version"\s*:\s*"(\d+)', text(f))
            add("dotnet", m.group(1) if m else "", f)
        elif b.endswith((".csproj", ".fsproj")):
            for v in re.findall(r"<TargetFrameworks?>[^<]*?net(\d+)\.\d", text(f)):
                add("dotnet", v, f)
        elif b == "pom.xml":
            m = re.search(r"<(?:maven\.compiler\.release|java\.version|maven\.compiler\.source)>(\d+)<", text(f))
            add("java", m.group(1) if m else "", f)
        elif b == "Gemfile":
            m = re.search(r'^ruby ["\'][~>= ]*(\d+\.\d+)', text(f), re.M)
            add("ruby", m.group(1) if m else "", f)
        if "Dockerfile" in b or b.endswith((".dockerfile", "compose.yml", "compose.yaml")) or re.fullmatch(r"docker-compose[\w.-]*\.ya?ml", b):
            for img in re.findall(r"^\s*(?:FROM(?:\s+--platform=\S+)?|image:)\s+[\"']?([\w./-]+:[\w.-]+)", text(f), re.M | re.I):
                name, tag = img.rsplit(":", 1)
                name = re.sub(r"^(docker\.io/)?(library/)?", "", name)
                if name in IMAGES:
                    add(IMAGES[name], lowest(tag.split("-")[0]) if IMAGES[name] not in ("debian", "ubuntu") else DEBIAN.get(tag.split("-")[0], tag.split("-")[0]), f)
                for code, v in DEBIAN.items():   # node:20-bookworm, python:3.12-slim-bullseye
                    if re.search(rf"(^|-){code}($|-)", tag):
                        add("debian", v, f)
                m = re.search(r"alpine(\d+\.\d+)", tag)
                if m:
                    add("alpine", m.group(1), f)
        if f.startswith(".github/workflows/") and b.endswith((".yml", ".yaml")):
            for label in re.findall(r"runs-on:[^\n#]*?(?<![\w-])((?:ubuntu|macos|windows)-[\w.-]+)", text(f)):
                if label not in DATA["runners"]:
                    seen.append(("runner", label, f))
            for action, ref, comment in re.findall(r"uses:\s*([\w.-]+/[\w.-]+)@([\w.-]+)[ \t]*(?:#\s*(v[\d.]+))?", text(f)):
                major = re.match(r"v(\d+)", comment or ref)
                if action in DEAD_ACTIONS and major and int(major.group(1)) < DEAD_ACTIONS[action]:
                    seen.append(("action", f"{action}@v{major.group(1)}", f))
    for f in files():
        b = os.path.basename(f)
        try:
            if b == "package-lock.json":
                for path, p in (json.loads(text(f)).get("packages") or {}).items():
                    name = path.rsplit("node_modules/", 1)[-1]
                    if name in PACKAGES["npm"] and "node_modules/" in path and path.count("node_modules/") == 1:
                        add(PACKAGES["npm"][name], p.get("version", ""), f)
                    if p.get("deprecated") and path.count("node_modules/") == 1:
                        seen.append(("deprecated", f"{name}@{p.get('version', '?')}", f))
            elif b == "composer.lock":
                for p in json.loads(text(f)).get("packages", []) + json.loads(text(f)).get("packages-dev", []):
                    if p.get("name") in PACKAGES["composer"]:
                        add(PACKAGES["composer"][p["name"]], p.get("version", "").lstrip("v"), f)
                    if p.get("abandoned"):
                        seen.append(("deprecated", f"{p.get('name', '?')}@{p.get('version', '?')}", f))
        except (ValueError, AttributeError, TypeError):
            pass
        if b in ("requirements.txt", "poetry.lock", "uv.lock", "Pipfile.lock"):
            m = re.search(r'(?:^|\n|name = ")django(?:==|"\nversion = "|":\s*\{\s*"version":\s*"==)(\d+\.\d+)', text(f), re.I)
            add("django", m.group(1) if m else "", f)
        elif b == "Gemfile.lock":
            m = re.search(r"^    rails \((\d+\.\d+)", text(f), re.M)
            add("rails", m.group(1) if m else "", f)
    return sorted(set(seen))


def status(product: str, version: str, today: datetime.date, warn: int) -> tuple[str, str]:
    if product == "runner":
        return "end_of_life", "GitHub no longer offers this runner image (runner-images); jobs on it don't start"
    if product == "action":
        return "end_of_life", "GitHub has switched this major version off: the step fails; use the current major"
    if product == "deprecated":
        return "deprecated", "marked deprecated or abandoned by its registry: plan a replacement"
    p = DATA["products"].get(product)
    if not p:
        return "unknown", "not in the lifecycle data"
    rel = [r for r in p["releases"] if version == r[0] or version.startswith(r[0] + ".")]
    if not rel:
        nums = lambda v: tuple(int(x) for x in re.findall(r"\d+", v))  # noqa: E731
        older = all(nums(version) < nums(r[0]) for r in p["releases"]) if p["releases"] and nums(version) else False
        return ("end_of_life", f"older than every release still tracked; see {p['source']}") if older else ("unknown", f"not in the data of {DATA['checked']}: update the kit")
    name, lts, active, eol, extended = max(rel, key=lambda r: len(r[0]))
    day = lambda d: datetime.date.fromisoformat(d) if d else None  # noqa: E731
    if day(eol) and day(eol) <= today:
        more = f"; extended support (often paid) until {extended}" if day(extended) and day(extended) > today else ""
        return "end_of_life", f"{product} {name}: no security fixes since {eol}{more}. {p['source']}"
    if day(eol) and (day(eol) - today).days <= warn:
        return "ending", f"{product} {name}: end of life on {eol}, in {(day(eol) - today).days} days. {p['source']}"
    if day(active) and day(active) <= today:
        return "security_only", f"{product} {name}: maintenance only (security and critical fixes) since {active}, until {eol or 'not announced'}"
    return "supported", f"{product} {name}{' (LTS)' if lts else ''}: supported until {eol or 'not announced'}"


def policy() -> tuple[int, str]:
    try:
        lc = json.loads(text(".project-setup.json") or "{}").get("lifecycle") or {}
    except (ValueError, AttributeError):
        lc = {}
    if not isinstance(lc, dict):
        sys.exit('.project-setup.json: "lifecycle" is {"warn_days": 0..1000, "block": "no" | "new"}')
    warn, block = lc.get("warn_days", 180), lc.get("block", "no")
    if not isinstance(warn, int) or not 0 <= warn <= 1000 or block not in ("no", "new"):
        sys.exit('.project-setup.json: "lifecycle" is {"warn_days": 0..1000, "block": "no" | "new"}')
    return warn, block


def accepted() -> set[str]:
    p = subprocess.run([sys.executable, "-I", os.path.join(HERE, "security-exceptions.py"), "ids", "lifecycle"], capture_output=True, text=True)
    return set(p.stdout.split())


def at(ref: str) -> set[tuple[str, str]]:
    """What --base had: the same detection on that commit's files, in a scratch folder."""
    data = subprocess.run(["git", "archive", "--format=tar", ref], capture_output=True)
    if data.returncode:
        sys.exit(f"--base {ref}: no such commit here (fetch it first)")
    with tempfile.TemporaryDirectory() as t:
        # nosemgrep: tarfile-extractall-traversal -- the data filter refuses paths outside t
        with tarfile.open(fileobj=io.BytesIO(data.stdout)) as tar:
            tar.extractall(t, filter="data")
        cwd = os.getcwd()
        try:
            os.chdir(t)
            subprocess.run(["git", "init", "-q"], check=True)
            subprocess.run(["git", "add", "-A"], check=True)
            return {(p, v) for p, v, _ in detect()}
        finally:
            os.chdir(cwd)


def main() -> int:
    args = sys.argv[1:]
    if not args or args[0] not in ("check", "report"):
        sys.exit(__doc__)
    as_json = args[0] == "report" or "--json" in args
    base = args[args.index("--base") + 1] if "--base" in args and args.index("--base") + 1 < len(args) else ""
    os.chdir(subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True).stdout.strip() or ".")
    today = datetime.date.fromisoformat(os.environ.get("PS_TODAY") or datetime.date.today().isoformat())
    warn, block = policy()
    ok_ids, before = accepted(), (at(base) if base and block == "new" else None)
    rows, bad = [], 0
    for product, version, where in detect():
        state, note = status(product, version, today, warn)
        xid = "EOL-" + re.sub(r"[^\w.-]", "-", f"{product}-{version}")[:60]
        new = before is not None and (product, version) not in before
        failing = state == "end_of_life" and block == "new" and new and xid not in ok_ids
        bad += failing
        rows.append({"product": product, "version": version, "where": where, "status": state, "note": note, "id": xid,
                     "accepted": xid in ok_ids, "new": new, "fails": failing})
    stale = (today - datetime.date.fromisoformat(DATA["checked"])).days > 365
    if as_json:
        print(json.dumps({"checked": DATA["checked"], "stale": stale, "findings": rows}, indent=2))
        return 0 if args[0] == "report" else int(bool(bad))
    mark = {"supported": "✓", "security_only": "•", "ending": "!", "end_of_life": "✗", "deprecated": "!", "unknown": "?"}
    for r in rows:
        extra = " (accepted)" if r["accepted"] else " (new in this change)" if r["new"] and r["status"] == "end_of_life" else ""
        print(f"{mark[r['status']]} {r['status']:13} {r['product']} {r['version']} — {r['where']}{extra}: {r['note']}")
    if not rows:
        print("nothing with a known lifecycle found")
    if stale:
        print(f"! the lifecycle data is from {DATA['checked']}: update the kit for current dates")
    if bad:
        print(f"✗ newly introduced at end of life (lifecycle.block = new): {', '.join(r['id'] for r in rows if r['fails'])}. Move to a supported version, or accept it for a while: scanner \"lifecycle\", that id")
    return int(bool(bad))


if __name__ == "__main__":
    sys.exit(main())
