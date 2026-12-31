#!/usr/bin/env python3
"""Accepted security findings, in .github/security-exceptions.json: each with a reason and an end date.

  security-exceptions.py check         validate; exit 1 when one is invalid, expired or listed twice. Also reported: entries
                                      ending within 14 days, scopes wider than one file, and .trivyignore / osv-scanner.toml
                                      ignores without an end date or reason (those tools' own formats)
  security-exceptions.py ids SCANNER [PATH]   ids still valid for npm | pip | osv | trivy | license | api | migration | lifecycle | project | flaky, one per line; with PATH only
                                              those whose scope is that file, a folder above it, or *

[{"id": "GHSA-…", "scanner": "npm", "scope": "app/package-lock.json", "reason": "why it can't hurt here",
  "created": "2026-12-01", "expires": "2027-03-01", "review": "who decides what then"}]

At most 180 days; nothing is ever added here by a scanner or a workflow. Scanners with their own format
keep it: .trivyignore (CVE exp:DATE), osv-scanner.toml (ignoreUntil, reason), .gitleaksignore, nosemgrep.
"""
import datetime
import json
import re
import subprocess
import sys
from pathlib import Path

ID = r"[A-Za-z]+-[\w.:-]{4,60}"
SCANNERS = {"npm": ID, "pip": ID, "osv": ID, "trivy": ID, "license": r"PKG-[\w@./:-]{1,200}", "api": r"API-[\w-]{1,80}", "migration": r"MIG-[\w-]{1,40}",
            "lifecycle": r"EOL-[\w.-]{1,70}", "project": r"(WH|DEP|CTR)-[\w@./:-]{1,120}",
            "flaky": r"TEST-[\w.:/-]{1,180}"}
WHOLE = {"trivy", "lifecycle", "api", "migration", "project", "flaky"}   # findings without one file of their own: "*" is normal
ONCE = {"api", "migration"}   # approves one change; when it has been made, the expired entry hurts nobody
FIELDS = ("id", "scanner", "scope", "reason", "created", "expires", "review")
LONGEST = datetime.timedelta(days=180)


def load(today: datetime.date) -> tuple[list[dict], list[str]]:
    """(valid entries, problems). An entry with a problem excuses nothing."""
    root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True).stdout.strip() or "."
    path = Path(root) / ".github/security-exceptions.json"
    if not path.is_file():
        return [], []
    try:
        entries = json.loads(path.read_text(encoding="utf-8"))
        assert isinstance(entries, list)
    except (ValueError, AssertionError):
        return [], [f"{path.name}: not a JSON list"]
    good, bad, seen = [], [], set()
    for n, e in enumerate(entries, 1):
        label = f"entry {n} ({e.get('id', '?')})" if isinstance(e, dict) else f"entry {n}"
        if not isinstance(e, dict) or any(not isinstance(e.get(k), str) or not e[k].strip() for k in FIELDS):
            bad.append(f"{label}: needs {', '.join(FIELDS)}")
            continue
        try:
            created, expires = (datetime.date.fromisoformat(e[k]) for k in ("created", "expires"))
        except ValueError:
            bad.append(f"{label}: created and expires are dates like 2026-12-01")
            continue
        key = (e["scanner"], e["id"], e["scope"])
        if key in seen:
            bad.append(f"{label}: listed twice (same scanner, id and scope)")
            continue
        seen.add(key)
        if not re.fullmatch(SCANNERS.get(e["scanner"], "(?!)"), e["id"]):
            bad.append(f"{label}: unknown scanner or malformed id")
        elif created > today or expires <= created or expires - created > LONGEST:
            bad.append(f"{label}: created must be past, expires later by at most {LONGEST.days} days")
        elif expires < today and e["scanner"] in ONCE:
            continue
        elif expires < today:
            bad.append(f"{label}: expired on {e['expires']}: fix the finding or have it reviewed ({e['review']})")
        else:
            good.append(e)
    return good, bad


def notes(valid: list[dict], today: datetime.date) -> list[str]:
    """Not failures: what a reviewer should look at soon."""
    out = [f"{e['id']} ({e['scanner']}) ends on {e['expires']}: fix it or have it reviewed ({e['review']})"
           for e in valid if (datetime.date.fromisoformat(e["expires"]) - today).days <= 14]
    out += [f"{e['id']} ({e['scanner']}) is accepted for the whole project (scope {e['scope']}): name the lockfile or folder"
            for e in valid if e["scope"] in ("*", ".") and e["scanner"] not in WHOLE]
    files = subprocess.run(["git", "ls-files", "-z", "*.trivyignore", ".trivyignore", "*osv-scanner.toml", "osv-scanner.toml"],
                           capture_output=True).stdout.decode(errors="replace").split("\0")
    for f in filter(None, files):
        try:
            text = Path(f).read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        if f.endswith(".trivyignore"):
            for ln in text.splitlines():
                ln = ln.strip()
                if not ln or ln.startswith("#"):
                    continue
                m = re.search(r"\bexp:(\d{4}-\d{2}-\d{2})", ln)
                if not m:
                    out.append(f"{f}: {ln.split()[0]} is ignored with no end date (add exp:YYYY-MM-DD)")
                else:
                    try:
                        ended = datetime.date.fromisoformat(m.group(1)) < today
                    except ValueError:
                        out.append(f"{f}: {ln.split()[0]} has no real date in exp:{m.group(1)}")
                        continue
                    if ended:
                        out.append(f"{f}: {ln.split()[0]} ended on {m.group(1)}: Trivy reports it again; remove the line")
        else:
            for block in re.split(r"^\s*\[\[IgnoredVulns\]\]", text, flags=re.M)[1:]:
                vid = (re.search(r'^\s*id\s*=\s*"([^"]+)"', block, re.M) or [None, "?"])[1]
                if not re.search(r"^\s*ignoreUntil\s*=", block, re.M):
                    out.append(f"{f}: {vid} is ignored with no ignoreUntil")
                if not re.search(r'^\s*reason\s*=\s*"\S', block, re.M):
                    out.append(f"{f}: {vid} is ignored with no reason")
    return out


def covers(scope: str, path: str) -> bool:
    scope = scope[2:] if scope.startswith("./") else scope
    return scope in ("*", ".", path) or path.startswith(scope.rstrip("/") + "/")


if __name__ == "__main__":
    today = datetime.date.today()
    valid, problems = load(today)
    if sys.argv[1:2] == ["ids"] and sys.argv[2] in SCANNERS:
        for entry in valid:
            if entry["scanner"] == sys.argv[2] and (len(sys.argv) < 4 or covers(entry["scope"], sys.argv[3])):
                print(entry["id"])
    elif sys.argv[1:] == ["check"]:
        for p in problems:
            print(f"✗ security exception: {p}")
        for n in notes(valid, today):
            print(f"! {n}")
        for entry in valid:
            print(f"accepted until {entry['expires']}: {entry['id']} ({entry['scanner']}, {entry['scope']}): {entry['reason']}")
        sys.exit(1 if problems else 0)
    else:
        sys.exit(__doc__)
