#!/usr/bin/env python3
"""Quality checks over what the project's own tools already wrote; each runs only where its input exists.

  quality.py all [--base REF]        what CI runs: coverage, tests, perf, i18n, a11y, fixtures
  quality.py coverage [--base REF] [--update]   lcov, Cobertura, JaCoCo, Clover or Go cover reports: total against the
                                     baseline, and the lines this change adds (needs --base)
  quality.py tests [JUNIT.xml …]     JUnit results: failures, flaky tests (failed, then passed on a rerun), quarantine
  quality.py perf [--update]         perf-results.json ({"name": number} or {"name": {"value": n, "better": "higher"}})
                                     against the baseline
  quality.py i18n                    locale files (JSON, ARB, .po, .properties): missing, extra and empty keys, placeholders
  quality.py a11y [--url URL]        templates: alt text, labels, lang, empty buttons and links, tabindex, zoom;
                                     --url runs axe (only if installed) on a local address only
  quality.py fixtures check          real-looking personal data in test fixtures (emails, card numbers), reported
  quality.py fixtures make users|orders [--count N] [--seed S]   synthetic records, deterministic, nobody real
  quality.py mutation [--run]        the mutation tool for the stack; --run starts it if installed. Never in CI by default

Baselines live in .github/quality-baseline.json, written by --update and reviewed like code. Limits in
.project-setup.json: {"quality": {"coverage_drop": 0.5, "changed_lines": 0, "perf_tolerance": 10, "i18n": "report",
"a11y": "report"}} — changed_lines is a minimum percentage (0: report only); "fail" makes i18n or a11y findings fail.
A failing test is quarantined by an exception: scanner "flaky", id TEST-<class>.<name>, with its end date. Reruns are the
runner's own (jest --retry, pytest --reruns, Surefire rerunFailingTestsCount): keep them at 2 or fewer.
Reads files only: nothing is installed, downloaded or sent.
"""
from __future__ import annotations

import json
import os
import random
import re
import subprocess
import sys
import xml.etree.ElementTree as ET  # nosec B405 # nosemgrep: use-defused-xml -- any file with a DOCTYPE is refused before parsing (no entity expansion)

HERE = os.path.dirname(os.path.realpath(__file__))
BASELINE = ".github/quality-baseline.json"
SKIPDIRS = {"node_modules", ".git", "vendor", "third_party", ".venv", "venv", "dist", "target", ".tox"}
FAILED: list[str] = []


def git(*a: str) -> str:
    return subprocess.run(["git", *a], capture_output=True, text=True).stdout


def policy() -> dict:
    try:
        q = json.load(open(".project-setup.json", encoding="utf-8")).get("quality", {})
    except (OSError, ValueError, AttributeError):
        q = {}
    q = {"coverage_drop": 0.5, "changed_lines": 0, "perf_tolerance": 10, "i18n": "report", "a11y": "report", **(q if isinstance(q, dict) else {})}
    for k in ("coverage_drop", "changed_lines", "perf_tolerance"):
        if not isinstance(q[k], (int, float)) or isinstance(q[k], bool):
            sys.exit(f'.project-setup.json: quality.{k} must be a number')
    return q


def baseline() -> dict:
    try:
        b = json.load(open(BASELINE, encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return b if isinstance(b, dict) else {}


def save_baseline(key: str, value) -> None:
    b = baseline()
    b[key] = value
    os.makedirs(".github", exist_ok=True)
    with open(BASELINE, "w", encoding="utf-8") as f:
        json.dump(b, f, indent=2, sort_keys=True)
        f.write("\n")
    print(f"wrote {key} to {BASELINE}: review and commit it")


def walk(names: re.Pattern, depth: int = 5) -> list[str]:
    out = []
    for d, dirs, files in os.walk("."):
        dirs[:] = sorted(x for x in dirs if x not in SKIPDIRS and d.count(os.sep) < depth)
        out += [os.path.normpath(os.path.join(d, f)) for f in sorted(files) if names.fullmatch(f)]
    return out


def fail(msg: str) -> None:
    FAILED.append(msg)
    print(f"✗ {msg}")


def read(path: str) -> str:
    """A regular file's text; links (which could point anywhere) and vanished files read as empty."""
    if os.path.islink(path) or not os.path.isfile(path):
        return ""
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read(50_000_000)


def xml(path: str):
    t = read(path)
    if "<!DOCTYPE" in t or "<!ENTITY" in t:   # entity expansion (billion laughs): reports never need one
        print(f"! {path}: has a DOCTYPE, skipped")
        return None
    try:
        return ET.fromstring(t)
    except ET.ParseError:
        print(f"! {path}: not readable XML, skipped")
        return None


# --- coverage --------------------------------------------------------------------------------------------------------
REPORTS = re.compile(r"lcov\.info|coverage\.xml|cobertura[\w.-]*\.xml|jacoco[\w.-]*\.xml|clover\.xml|coverage\.out|cover\.out|c\.out")


def num(v) -> int:
    try:
        return int(float(v or 0))
    except ValueError:
        return 0


def coverage_data() -> tuple[dict[str, dict[int, bool]], list[str]]:
    """repo-relative file → {line: covered}, and the reports read."""
    tracked = git("ls-files").split("\n")
    root = os.getcwd()

    def where(p: str, base: str) -> str | None:
        p = p.replace("\\", "/")
        for c in (os.path.relpath(p, root) if os.path.isabs(p) else None, os.path.normpath(os.path.join(base, p)), p):
            if c and not c.startswith("..") and os.path.isfile(c):
                return c
        hit = [t for t in tracked if t.endswith("/" + p.lstrip("/")) or p.endswith("/" + t)]
        return hit[0] if len(hit) == 1 else None

    data: dict[str, dict[int, bool]] = {}
    reports = walk(REPORTS)

    def add(f, base, line, hit):
        f = where(f, base) if f else None
        if f:
            d = data.setdefault(f, {})
            d[line] = d.get(line, False) or hit

    for r in reports:
        base, name = os.path.dirname(r), os.path.basename(r)
        if name == "lcov.info":
            cur = None
            for ln in read(r).splitlines():
                if ln.startswith("SF:"):
                    cur = ln[3:].strip()
                elif ln.startswith("DA:") and cur:
                    m = re.match(r"DA:(\d+),(-?\d+)", ln)
                    if m:
                        add(cur, base, int(m.group(1)), int(m.group(2)) > 0)
        elif name.endswith(".out"):
            lines = read(r).splitlines()
            if not lines or not lines[0].startswith("mode:"):
                continue
            for ln in lines[1:]:
                m = re.match(r"(.+):(\d+)\.\d+,(\d+)\.\d+ \d+ (\d+)$", ln)
                if m:
                    for n in range(int(m.group(2)), int(m.group(3)) + 1):
                        add(m.group(1), base, n, int(m.group(4)) > 0)
        else:
            x = xml(r)
            if x is None:
                continue
            if x.tag == "coverage" and x.find(".//class") is not None:   # Cobertura
                srcs = [s.text or "" for s in x.iter("source")] or [""]
                for c in x.iter("class"):
                    fn = c.get("filename", "")
                    f = next((os.path.join(s, fn) for s in srcs if s and os.path.isfile(os.path.join(s, fn))), fn)
                    for ln in c.iter("line"):
                        add(f, base, num(ln.get("number")), num(ln.get("hits")) > 0)
            elif x.tag == "report":   # JaCoCo
                for p in x.iter("package"):
                    for s in p.iter("sourcefile"):
                        for ln in s.iter("line"):
                            add(f"{p.get('name', '')}/{s.get('name', '')}", base, num(ln.get("nr")), num(ln.get("ci")) > 0)
            elif x.tag == "coverage":   # Clover
                for fe in x.iter("file"):
                    for ln in fe.iter("line"):
                        if ln.get("type") == "stmt":
                            add(fe.get("path") or fe.get("name", ""), base, num(ln.get("num")), num(ln.get("count")) > 0)
    return data, reports


def added_lines(base: str) -> dict[str, set[int]]:
    out: dict[str, set[int]] = {}
    f = None
    for ln in git("diff", "-U0", "--no-color", f"{base}...HEAD").splitlines():
        if ln.startswith("+++ "):
            f = ln[6:] if ln.startswith("+++ b/") else None
        elif ln.startswith("@@") and f:
            m = re.search(r"\+(\d+)(?:,(\d+))?", ln)
            s, n = int(m.group(1)), int(m.group(2) or 1)
            out.setdefault(f, set()).update(range(s, s + n))
    return out


def coverage(base: str | None, update: bool) -> None:
    data, reports = coverage_data()
    if not data:
        print("coverage: no report found (lcov.info, coverage.xml, jacoco.xml, clover.xml, coverage.out): the tests write it, this only reads it")
        return
    lines = [h for f in data.values() for h in f.values()]
    total = round(100 * sum(lines) / len(lines), 2)
    print(f"coverage: {total}% of {len(lines)} lines ({', '.join(reports)})")
    if update:
        return save_baseline("coverage", total)
    p, was = policy(), baseline().get("coverage")
    if isinstance(was, (int, float)):
        if total < was - float(p["coverage_drop"]):
            fail(f"coverage fell from {was}% to {total}% (more than {p['coverage_drop']} points); if intended: quality.py coverage --update")
        elif total > was + 1:
            print(f"  up from {was}%: quality.py coverage --update keeps the gain")
    else:
        print(f"  no baseline yet: quality.py coverage --update writes {BASELINE}")
    if base:
        new = [(f, n) for f, ns in added_lines(base).items() for n in ns if f in data and n in data[f]]
        if new:
            pct = round(100 * sum(data[f][n] for f, n in new) / len(new), 1)
            miss = sorted({f for f, n in new if not data[f][n]})
            print(f"  lines this change adds: {pct}% of {len(new)} covered" + (f"; uncovered in {', '.join(miss[:5])}" if miss else ""))
            if pct < float(p["changed_lines"]):
                fail(f"lines this change adds are {pct}% covered, below {p['changed_lines']}%")


# --- tests (JUnit) ---------------------------------------------------------------------------------------------------
JUNIT = re.compile(r"(junit|TEST-|test-results?|.*-junit|.*\.junit|results?)[\w.-]*\.xml")
REPORT_DIRS = re.compile(r"(^|/)(test-results|test-reports|surefire-reports|failsafe-reports|junit)/")


def tests(files: list[str]) -> None:
    found = [f for f in walk(re.compile(r".+\.xml")) if JUNIT.fullmatch(os.path.basename(f)) or REPORT_DIRS.search(f)]
    files = files or [f for f in found if (x := xml(f)) is not None and x.tag in ("testsuites", "testsuite")]
    if not files:
        print("tests: no JUnit results found (junit*.xml, TEST-*.xml, test-results/*.xml)")
        return
    runs: dict[str, list[bool]] = {}
    for f in files:
        x = xml(f)
        if x is None:
            continue
        for tc in x.iter("testcase"):
            tid = re.sub(r"[^\w.:/-]+", "_", f"{tc.get('classname', '')}.{tc.get('name', '')}".strip("."))[:180]
            if tc.find("skipped") is not None:
                continue
            bad = tc.find("failure") is not None or tc.find("error") is not None
            retried = any(tc.find(t) is not None for t in ("flakyFailure", "flakyError", "rerunFailure", "rerunError"))
            runs.setdefault(tid, []).extend([False, True] if retried and not bad else [not bad])
    quarantined = set(subprocess.run([sys.executable, "-I", os.path.join(HERE, "security-exceptions.py"), "ids", "flaky"],
                                     capture_output=True, text=True).stdout.split())
    failed = sorted(t for t, r in runs.items() if not any(r))
    flaky = sorted(t for t, r in runs.items() if any(r) and not all(r))
    print(f"tests: {len(runs)} in {len(files)} report(s); {len(failed)} failing, {len(flaky)} flaky")
    for t in flaky:
        print(f"! flaky: {t} failed, then passed: fix it, or quarantine it (exception scanner flaky, id TEST-{t})")
    for t in failed:
        if f"TEST-{t}" in quarantined:
            print(f"  quarantined (fails, accepted until its end date): {t}")
        else:
            fail(f"test fails: {t}")


# --- performance -----------------------------------------------------------------------------------------------------
def perf(update: bool) -> None:
    f = os.environ.get("PS_PERF_RESULTS", "perf-results.json")
    try:
        now = json.load(open(f, encoding="utf-8"))
        assert isinstance(now, dict)
    except (OSError, ValueError, AssertionError):
        print(f"perf: no {f} (a benchmark writes {{\"name\": number}}; lower is better unless \"better\": \"higher\")")
        return
    vals = {k: (v, "lower") if isinstance(v, (int, float)) else (v.get("value"), v.get("better", "lower")) for k, v in now.items() if isinstance(v, (int, float, dict))}
    if update:
        return save_baseline("perf", {k: {"value": v, "better": b} for k, (v, b) in vals.items()})
    tol, was = float(policy()["perf_tolerance"]), baseline().get("perf", {})
    for k, (v, better) in sorted(vals.items()):
        old = (was.get(k) or {}).get("value")
        if not isinstance(v, (int, float)) or not isinstance(old, (int, float)) or old == 0:
            print(f"  perf {k}: {v} (no baseline)")
            continue
        change = 100 * (v - old) / abs(old) * (1 if better == "lower" else -1)
        line = f"perf {k}: {old} → {v} ({change:+.1f}% {'worse' if change > 0 else 'better'})"
        fail(f"{line}, beyond {tol}%; if intended: quality.py perf --update") if change > tol else print(f"  {line}")


# --- i18n ------------------------------------------------------------------------------------------------------------
LANG = r"[a-z]{2,3}(?:[-_][A-Za-z]{2,4})?"
PLACE = re.compile(r"\{\{\s*\w+\s*\}\}|\{\w+\}|%\(\w+\)[sd]|%[sd]|:\w+\b|\$\{\w+\}")


def flat(d, pre="") -> dict[str, str]:
    out = {}
    for k, v in (d.items() if isinstance(d, dict) else []):
        if isinstance(v, dict):
            out.update(flat(v, f"{pre}{k}."))
        elif not str(k).startswith("@"):   # ARB metadata
            out[f"{pre}{k}"] = v if isinstance(v, str) else json.dumps(v)
    return out


def locales() -> dict[str, dict[str, dict[str, str]]]:
    """set → language → key → text."""
    sets: dict[str, dict[str, dict[str, str]]] = {}
    for f in git("ls-files").split("\n"):
        p, b = os.path.dirname(f), os.path.basename(f)
        lang = None
        if re.search(r"(^|/)(locales?|i18n|lang|languages|translations|messages|l10n)(/|$)", p):
            m = re.fullmatch(rf"({LANG})\.(json|arb|po)", b) or re.fullmatch(rf"\w+_({LANG})\.arb", b)
            if m:
                lang, key = m.group(1), f"{p}/*.{b.rsplit('.', 1)[1]}"
            elif re.fullmatch(LANG, os.path.basename(p)) and b.endswith((".json", ".po")):
                lang, key = os.path.basename(p), f"{os.path.dirname(p)}/*/{b}"
        m = re.fullmatch(rf"(\w+?)_({LANG})\.properties", b)
        if m:
            lang, key = m.group(2), f"{p}/{m.group(1)}_*.properties"
        if not lang:
            continue
        text = read(f)
        if f.endswith((".json", ".arb")):
            try:
                kv = flat(json.loads(text))
            except ValueError:
                print(f"! {f}: not valid JSON")
                continue
        elif f.endswith(".po"):
            kv = {m.group(1): m.group(2) for m in re.finditer(r'^msgid "(.+)"\s*\nmsgstr "(.*)"', text, re.M)}
        else:
            kv = dict(re.findall(r"^\s*([^#!\s][^=:\s]*)\s*[=:]\s*(.*)$", text, re.M))
        sets.setdefault(key, {})[lang] = kv
    return sets


def i18n() -> None:
    sets = {k: v for k, v in locales().items() if len(v) > 1}
    if not sets:
        print("i18n: no locale files in two or more languages")
        return
    strict, n = policy()["i18n"] == "fail", 0
    for key, langs in sorted(sets.items()):
        ref = "en" if "en" in langs else max(langs, key=lambda x: len(langs[x]))
        for lang, kv in sorted(langs.items()):
            if lang == ref:
                continue
            probs = [f"missing {k}" for k in sorted(set(langs[ref]) - set(kv))] + [f"not in {ref}: {k}" for k in sorted(set(kv) - set(langs[ref]))]
            probs += [f"empty {k}" for k, v in sorted(kv.items()) if not v.strip()]
            probs += [f"placeholders differ in {k}" for k, v in sorted(kv.items()) if k in langs[ref] and v.strip()
                      and sorted(PLACE.findall(v)) != sorted(PLACE.findall(langs[ref][k]))]
            n += len(probs)
            for pr in probs[:20]:
                (fail if strict else lambda s: print(f"! {s}"))(f"i18n {key} [{lang}]: {pr}")
            if len(probs) > 20:
                print(f"  … and {len(probs) - 20} more in {lang}")
    print(f"i18n: {len(sets)} set(s) of locale files, {n} finding(s)")


# --- accessibility ---------------------------------------------------------------------------------------------------
A11Y = [
    (r"<img\b(?![^>]{0,2000}\balt\s*=)[^>]{0,2000}>", "image without alt (alt=\"\" when it is decoration)"),
    (r"<html\b(?![^>]{0,2000}\blang\s*=)[^>]{0,2000}>", "<html> without lang"),
    (r"<button\b(?![^>]{0,2000}aria-label)[^>]{0,2000}>\s*</button>", "button with no text or aria-label"),
    (r"<a\b(?![^>]{0,2000}aria-label)[^>]{0,2000}href[^>]{0,2000}>\s*</a>", "link with no text or aria-label"),
    (r"<input\b(?![^>]{0,2000}\b(aria-label|aria-labelledby|title|id)\s*=)(?![^>]{0,2000}type\s*=\s*['\"]?(hidden|submit|button|reset|image))[^>]{0,2000}>", "input without a label (id + <label for>, or aria-label)"),
    (r"tabindex\s*=\s*['\"{]?\s*[1-9]", "positive tabindex changes the reading order"),
    (r"user-scalable\s*=\s*no|maximum-scale\s*=\s*1(\.0)?\b", "zoom switched off"),
    (r"<(div|span)\b(?![^>]{0,2000}\brole\s*=)[^>]{0,2000}\bon[Cc]lick\s*=", "clickable div or span without a role (and keyboard support): use <button>"),
    (r"<video\b(?![^>]{0,2000}\bmuted\b)[^>]{0,2000}\bautoplay\b", "video playing sound by itself"),
]
TEMPLATES = (".html", ".htm", ".jsx", ".tsx", ".vue", ".svelte", ".astro", ".blade.php", ".twig", ".erb", ".hbs", ".njk")


def a11y(url: str | None) -> None:
    if url:
        from urllib.parse import urlparse
        host = urlparse(url).hostname or ""
        import ipaddress
        import socket
        try:
            local = all(ipaddress.ip_address(a[4][0].split("%")[0]).is_loopback for a in socket.getaddrinfo(host, None))
        except (OSError, ValueError):
            local = False
        if not host or not local:
            sys.exit(f"a11y --url scans local addresses only ({host or url} does not resolve to this machine): no external site is scanned automatically")
        if subprocess.run(["npx", "--no-install", "axe", "--version"], capture_output=True).returncode:
            sys.exit("axe is not installed here (npm i -D @axe-core/cli); nothing is downloaded by this check")
        if subprocess.run(["npx", "--no-install", "axe", url, "--exit"]).returncode:
            fail(f"axe found accessibility problems on {url}")
        return
    files = [f for f in git("ls-files").split("\n") if f.endswith(TEMPLATES) and not re.search(r"(^|/)(node_modules|vendor|dist|build)/", f)]
    if not files:
        print("a11y: no templates or pages")
        return
    strict, n = policy()["a11y"] == "fail", 0
    for f in files:
        t = read(f)[:1_000_000]   # templates; bounded so a crafted file can't stall CI
        for rx, why in A11Y:
            for m in re.finditer(rx, t, re.I | re.S):
                n += 1
                msg = f"a11y {f}:{t.count(chr(10), 0, m.start()) + 1}: {why}"
                fail(msg) if strict else print(f"! {msg}")
    print(f"a11y: {len(files)} template(s), {n} finding(s) (static patterns; a browser check: --url on a local address)")


# --- fixtures --------------------------------------------------------------------------------------------------------
SAFE_MAIL = re.compile(r"@([\w-]+\.)*(example\.(com|org|net)|example|invalid|test|localhost|local)$", re.I)
TEST_CARDS = {"4242424242424242", "4111111111111111", "5555555555554444", "378282246310005", "4000056655665556", "6011111111111117"}


def luhn(d: str) -> bool:
    s = sum(int(c) if i % 2 == 0 else (2 * int(c) - 9 if int(c) > 4 else 2 * int(c)) for i, c in enumerate(reversed(d)))
    return s % 10 == 0


def fixtures_check() -> None:
    files = [f for f in git("ls-files").split("\n") if re.search(r"(^|/)(tests?|spec|__tests__|fixtures?|__fixtures__|seeds?|factories|testdata)/", f)
             and f.endswith((".json", ".yml", ".yaml", ".csv", ".sql", ".xml", ".txt", ".js", ".ts", ".py", ".php", ".rb", ".go"))]
    n = 0
    for f in files:
        t = read(f)
        mails = sorted({m for m in re.findall(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+", t) if not SAFE_MAIL.search(m) and not m.split("@")[1].endswith(("noreply.github.com", "users.noreply.github.com"))})
        cards = sorted({c for c in (re.sub(r"[ -]", "", m) for m in re.findall(r"\b(?:\d[ -]?){13,19}\b", t)) if 13 <= len(c) <= 19 and luhn(c) and c not in TEST_CARDS and len(set(c)) > 2})
        if mails:
            n += 1
            print(f"! fixtures {f}: real-looking email addresses ({len(mails)}): use @example.com or quality.py fixtures make")
        if cards:   # reported only: one random 16-digit id in ten passes the checksum too
            n += 1
            print(f"! fixtures {f}: {len(cards)} number(s) that pass the card checksum: if they are card numbers, use the networks' published test numbers")
    print(f"fixtures: {len(files)} file(s) checked, {n} with findings" if files else "fixtures: no test data folders")


FIRST = ["Alex", "Sam", "Robin", "Kim", "Jordan", "Taylor", "Morgan", "Casey", "Riley", "Avery"]
LAST = ["Example", "Sample", "Tester", "Demo", "Fixture", "Placeholder"]


def fixtures_make(kind: str, count: int, seed: int) -> None:
    r = random.Random(seed)  # nosec B311: test data, not secrets
    out = []
    for i in range(1, count + 1):
        first, last = r.choice(FIRST), r.choice(LAST)
        user = {"id": i, "name": f"{first} {last}", "email": f"{first.lower()}.{last.lower()}{i}@example.com",
                "phone": f"+1-555-01{r.randint(0, 99):02d}", "address": f"{r.randint(1, 999)} Example Street, Testville",
                "created": f"2026-01-{r.randint(1, 28):02d}"}
        out.append(user if kind == "users" else {"id": i, "user_id": r.randint(1, max(1, count)), "total_cents": r.randint(100, 99999),
                                                  "currency": "EUR", "status": r.choice(["paid", "pending", "refunded"]), "card": "4242424242424242"})
    print(json.dumps(out, indent=2))


# --- mutation --------------------------------------------------------------------------------------------------------
def mutation(run: bool) -> None:
    tools = []
    if os.path.isfile("package.json"):
        tools.append(("Stryker", ["npx", "--no-install", "stryker", "run"], "npm i -D @stryker-mutator/core; thresholds.break in stryker.config.json fails it"))
    if os.path.isfile("pyproject.toml") or os.path.isfile("setup.py"):
        tools.append(("mutmut", ["mutmut", "run"], "pip install mutmut; mutmut results lists the survivors"))
    if os.path.isfile("composer.json"):
        tools.append(("Infection", ["vendor/bin/infection", "--min-msi=60"], "composer require --dev infection/infection"))
    if os.path.isfile("go.mod"):
        tools.append(("gremlins", ["gremlins", "unleash"], "go install github.com/go-gremlins/gremlins/cmd/gremlins@latest"))
    if not tools:
        print("mutation: no stack with a mutation tool known here")
    for name, cmd, how in tools:
        print(f"mutation ({name}): {' '.join(cmd)}  — {how}. Slow: run it by hand or on a schedule, not on every pull request")
        if run and subprocess.run(cmd).returncode:
            fail(f"{name} reported surviving mutants or could not run")


def main() -> int:
    a = sys.argv[1:]
    if not a or a[0] not in ("all", "coverage", "tests", "perf", "i18n", "a11y", "fixtures", "mutation"):
        sys.exit(__doc__)
    os.chdir(git("rev-parse", "--show-toplevel").strip() or ".")
    base = a[a.index("--base") + 1] if "--base" in a and a.index("--base") + 1 < len(a) else None
    cmd, update = a[0], "--update" in a
    if cmd in ("coverage", "all"):
        coverage(base, update and cmd == "coverage")
    if cmd in ("tests", "all"):
        tests([x for x in a[1:] if x.endswith(".xml")] if cmd == "tests" else [])
    if cmd in ("perf", "all"):
        perf(update and cmd == "perf")
    if cmd in ("i18n", "all"):
        i18n()
    if cmd in ("a11y", "all"):
        a11y(a[a.index("--url") + 1] if cmd == "a11y" and "--url" in a else None)
    if cmd == "fixtures" and a[1:2] == ["make"] and a[2:3] in (["users"], ["orders"]):
        get = lambda k, d: int(a[a.index(k) + 1]) if k in a else d  # noqa: E731
        fixtures_make(a[2], get("--count", 10), get("--seed", 1))
    elif cmd in ("fixtures", "all"):
        fixtures_check()
    if cmd == "mutation":
        mutation("--run" in a)
    return int(bool(FAILED))


if __name__ == "__main__":
    sys.exit(main())
