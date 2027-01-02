#!/usr/bin/env python3
"""Static checks that depend on what the project is: each one runs only where its subject exists.

  project-checks.py webhooks | dependencies | containers | slsa | all  [--json]
  project-checks.py inline-scripts DIR   the scripts inside HTML, Vue, Svelte and PHP/Blade files, as DIR/<file>.js or .ts with
                                         the lines where they were: Semgrep reads JavaScript in script files only

webhooks      code that receives GitHub webhooks: HMAC-SHA256 over the raw body (X-Hub-Signature-256), compared in constant
              time, the secret from the environment, X-GitHub-Event checked, X-GitHub-Delivery used against duplicates,
              a body size limit. GitHub signs no timestamp: replays are caught by the delivery id, not by time.
dependencies  where packages come from: private scopes routed to their registry, no public fallback for them, no extra
              index mixed with the default one (pip --extra-index-url, uv unsafe-best-match, Poetry supplemental), NuGet
              source mapping, Gradle content filtering, Composer canonical repositories, https only, integrity in lockfiles,
              packages from git or tarball URLs, install scripts. A lockfile alone doesn't stop dependency confusion.
containers    Compose services at run time: privileged, host namespaces, the Docker socket, sensitive host mounts, added
              capabilities, unconfined seccomp/AppArmor, root, secrets in plain environment values, databases on every
              interface, unpinned images; and (low) no read-only root, no no-new-privileges, no cap_drop, no limits, no
              health check. Dockerfiles, Kubernetes and Helm: Trivy in the same CI job already checks them.
slsa          what the release workflows can claim on the SLSA v1.2 Build track, and what is missing. Never "compliant"
              on its own: a level holds once a real release's provenance has been verified.

Severity high fails (exit 1) unless accepted in .github/security-exceptions.json (scanner "project", the id shown, a
reason and an end date). Medium and low are reported. Findings of a check that has nothing to look at: none.
Line-based reading of YAML, JSON and code: it finds the patterns above, it does not prove their absence elsewhere.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from urllib.parse import urlsplit

HERE = os.path.dirname(os.path.realpath(__file__))
SKIP = re.compile(r"(^|/)(node_modules|vendor|third_party|dist|build|\.git|test|tests|__tests__|spec|fixtures?)/")
F: list[dict] = []
PREFIX = {"webhooks": "WH", "dependencies": "DEP", "containers": "CTR"}


def files() -> list[str]:
    out = subprocess.run(["git", "ls-files", "-z"], capture_output=True).stdout.decode(errors="replace").split("\0")
    return sorted(f for f in out if f and not SKIP.search(f) and os.path.isfile(f) and not os.path.islink(f))


def text(path: str) -> str:
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read(50_000_000)   # whole lockfiles: a cut one is no JSON, and its checks would be skipped
    except OSError:
        return ""


def find(check: str, sev: str, key: str, where: str, msg: str) -> None:
    F.append({"check": check, "severity": sev, "id": f"{PREFIX[check]}-{key}"[:120], "where": where, "message": msg})


def line(t: str, pos: int) -> int:
    return t.count("\n", 0, pos) + 1


# --- webhooks ------------------------------------------------------------------------------------------------------
CODE = (".js", ".mjs", ".cjs", ".ts", ".py", ".php", ".go", ".rb", ".java", ".kt", ".cs", ".rs")


def webhooks(fs: list[str]) -> None:
    hooks = [f for f in fs if f.endswith(CODE) and re.search(r"x-hub-signature|x-github-event|@octokit/webhooks|octokit\.webhooks|github[-_]?webhook", text(f), re.I)]
    if not hooks:
        return
    allt = "\n".join(text(f) for f in hooks)
    octokit = re.search(r"@octokit/webhooks|\.verify(AndReceive)?\(|createNodeMiddleware|webhooks\.verify", allt) is not None
    w = ", ".join(hooks[:3])
    if re.search(r"x-hub-signature(?!-256)", allt, re.I) and not re.search(r"x-hub-signature-256", allt, re.I):
        find("webhooks", "high", "sha1", w, "only X-Hub-Signature (SHA-1) is checked: verify X-Hub-Signature-256")
    elif not octokit and not re.search(r"x-hub-signature-256", allt, re.I):
        find("webhooks", "high", "unsigned", w, "no X-Hub-Signature-256 verification found: anyone who finds the URL can send events")
    if not octokit and not re.search(r"createHmac\(\s*['\"]sha256|hmac\.new\([^)]*sha256|hash_hmac\(\s*['\"]sha256|hmac\.New\(\s*sha256\.New|Hmac<Sha256>|HmacSHA256|HMACSHA256|OpenSSL::HMAC", allt):
        find("webhooks", "high", "hmac", w, "no HMAC-SHA256 computation found next to the signature header")
    if not octokit and not re.search(r"timingSafeEqual|compare_digest|hash_equals|hmac\.Equal|ConstantTimeCompare|secure_compare|MessageDigest\.isEqual|FixedTimeEquals|constant_time_eq", allt):
        find("webhooks", "high", "timing", w, "the signature is not compared in constant time (timingSafeEqual, hmac.compare_digest, hash_equals, hmac.Equal …)")
    if re.search(r"(webhook_?secret|WEBHOOK_SECRET|secret)\s*[:=]\s*['\"][^'\"\s$]{12,}['\"]", allt) and not re.search(r"process\.env|os\.environ|getenv|env\(", allt):
        find("webhooks", "high", "secret", w, "the webhook secret looks written into the code: read it from the environment or a secret store")
    if not octokit and not re.search(r"express\.raw|bodyParser\.raw|rawBody|raw_body|get_data\(|await request\.body\(\)|php://input|ReadAll\(\s*r\.Body|getRawBody|request\.raw_post|InputStream", allt):
        find("webhooks", "medium", "raw-body", w, "verify the signature over the raw request body, before any JSON parsing changes it")
    if not re.search(r"x-github-delivery", allt, re.I):
        find("webhooks", "medium", "delivery", w, "X-GitHub-Delivery is not used: a redelivered or replayed event is processed twice (GitHub signs no timestamp)")
    if not octokit and not re.search(r"x-github-event", allt, re.I):
        find("webhooks", "medium", "event", w, "X-GitHub-Event is not checked: handle only the events you subscribed to")
    if not re.search(r"limit\s*:\s*['\"]?\d|MaxBytesReader|client_max_body_size|MAX_CONTENT_LENGTH|max_body|content-length", allt, re.I):
        find("webhooks", "low", "size", w, "no request size limit found (GitHub caps payloads at 25 MB)")
    if re.search(r"(console\.log|print|logger\.\w+|log\.\w+)\(\s*(req\.body|request\.(json|data|body)|payload)\s*\)", allt):
        find("webhooks", "low", "logging", w, "whole payloads are logged: they can hold private repository data")


# --- dependencies --------------------------------------------------------------------------------------------------
def dependencies(fs: list[str]) -> None:
    for f in fs:
        try:
            dependency_file(f)
        except (ValueError, AttributeError, TypeError, KeyError):
            print(f"! {f}: not in the expected format, skipped", file=sys.stderr)   # stdout may be --json


def dependency_file(f: str) -> None:
    b, t = os.path.basename(f), text(f)
    if b == ".npmrc":
        if re.search(r"^\s*(@[\w-]+:)?registry\s*=\s*http://", t, re.M):
            find("dependencies", "high", f"http-registry:{f}", f, "a registry over plain http: packages can be swapped in transit")
        if re.search(r"_authToken\s*=\s*(?!\$\{)\S{8,}", t):
            find("dependencies", "high", f"token:{f}", f, "a registry token is written into the tracked .npmrc: use ${NPM_TOKEN}")
    elif b == "package-lock.json":
        try:
            pk = (json.loads(t).get("packages") or {})
        except ValueError:
            return
        scopes = scoped_registries(os.path.dirname(f))
        for path, p in pk.items():
            name, res = path.rsplit("node_modules/", 1)[-1], str(p.get("resolved", ""))
            if not path or not res:
                continue
            scope = name.split("/")[0] if name.startswith("@") else ""
            if scope in scopes and on_npmjs(res) and not on_npmjs(scopes[scope]):
                find("dependencies", "high", f"public-fallback:{name}", f, f"{name}: its scope {scope} is routed to {scopes[scope]}, yet the lockfile took it from the public registry (dependency confusion)")
            if res.startswith("http://"):
                find("dependencies", "high", f"http:{name}", f, f"{name} is downloaded over plain http")
            elif re.match(r"(git\+|git:|github:|https://codeload|https?://[^/]+/.+\.tgz$)", res) and "registry" not in res:
                find("dependencies", "medium", f"url:{name}", f, f"{name} comes from a git or tarball URL, outside any registry's checks")
            if res.startswith("http") and not p.get("integrity"):
                find("dependencies", "medium", f"integrity:{name}", f, f"{name} has no integrity hash in the lockfile")
        n = sum(1 for p in pk.values() if p.get("hasInstallScript"))
        if n and not re.search(r"ignore-scripts\s*=\s*true", text(os.path.join(os.path.dirname(f), ".npmrc"))):
            find("dependencies", "low", f"install-scripts:{f}", f, f"{n} package(s) run install scripts: review them, or set ignore-scripts=true and allow the few that need it")
    elif b == "yarn.lock" and re.search(r'resolved "http://', t):
        find("dependencies", "high", f"http:{f}", f, "packages downloaded over plain http")
    elif re.fullmatch(r"requirements[\w.-]*\.(txt|in)", b) or b in ("pip.conf", "pip.ini"):
        if re.search(r"^\s*(--extra-index-url|extra-index-url)", t, re.M):
            find("dependencies", "high", f"extra-index:{f}", f, "--extra-index-url: pip takes the highest version from any index, so a public package can replace a private one. Use one index that proxies the other, or uv with an explicit index")
        if re.search(r"(index-url|--index-url|-i)\s*=?\s*http://", t):
            find("dependencies", "high", f"http-index:{f}", f, "a package index over plain http")
    elif b == "pyproject.toml":
        if re.search(r'index-strategy\s*=\s*"unsafe-(best-match|first-match)"', t):
            find("dependencies", "high", f"uv-strategy:{f}", f, "uv index-strategy unsafe-*: packages are looked for on every index (dependency confusion); uv's default first-index is safe")
        if re.search(r'extra-index-url\s*=', t):
            find("dependencies", "high", f"extra-index:{f}", f, "extra-index-url: use [[tool.uv.index]] with explicit = true for private packages")
        if re.search(r'priority\s*=\s*"(supplemental|secondary)"', t):
            find("dependencies", "high", f"poetry-supplemental:{f}", f, "a supplemental Poetry source is only asked when PyPI hasn't the package: a public name wins. Use priority = \"explicit\" and source = for private packages")
    elif b.lower() == "nuget.config":
        if len(re.findall(r"<add\s+key=", t)) > 1 and "<packageSourceMapping" not in t:
            find("dependencies", "high", f"nuget-mapping:{f}", f, "several package sources without <packageSourceMapping>: NuGet may take a package from any of them")
    elif b == "composer.json":
        try:
            repos = json.loads(t).get("repositories") or []
        except ValueError:
            repos = []
        for r in repos if isinstance(repos, list) else repos.values():
            if isinstance(r, dict) and r.get("canonical") is False:
                find("dependencies", "medium", f"composer-canonical:{f}", f, f"repository {r.get('url', '?')} has canonical: false: packages it holds can also come from Packagist")
            if isinstance(r, dict) and str(r.get("url", "")).startswith("http://"):
                find("dependencies", "high", f"http:{f}", f, "a Composer repository over plain http")
        if re.search(r'"secure-http"\s*:\s*false', t):
            find("dependencies", "high", f"secure-http:{f}", f, "secure-http is off: downloads over plain http are allowed")
    elif b in ("build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"):
        if len(re.findall(r"\bmaven\s*[({]", t)) and re.search(r"mavenCentral\(\)", t) and not re.search(r"exclusiveContent|content\s*\{", t):
            find("dependencies", "medium", f"gradle-content:{f}", f, "a private Maven repository next to Maven Central without content filtering (exclusiveContent / content { includeGroup })")
        if re.search(r"url\s*[=(]?\s*['\"]http://", t):
            find("dependencies", "high", f"http:{f}", f, "a Maven repository over plain http")
    elif b == "pom.xml" and re.search(r"<url>\s*http://", t):
        find("dependencies", "high", f"http:{f}", f, "a Maven repository over plain http")
    elif b == "go.mod" and re.search(r"^require\b", t, re.M) and not os.path.exists(os.path.join(os.path.dirname(f), "go.sum")):
        find("dependencies", "medium", f"go-sum:{f}", f, "no go.sum: module checksums are not pinned")
    elif f.endswith(".cargo/config.toml") or f.endswith(".cargo/config"):
        if re.search(r'(index|registry)\s*=\s*"http://', t):
            find("dependencies", "high", f"http:{f}", f, "a Cargo registry over plain http")


def on_npmjs(url: str) -> bool:
    try:
        return urlsplit(url.strip("'\"")).hostname == "registry.npmjs.org"
    except ValueError:   # not a URL at all
        return False


def scoped_registries(folder: str) -> dict:
    out = {}
    for d in {folder, "."}:
        for scope, url in re.findall(r"^\s*(@[\w.-]+):registry\s*=\s*(\S+)", text(os.path.join(d, ".npmrc")), re.M):
            out[scope] = url
    for scope, url in re.findall(r"^\s{2}([\w.-]+):\s*\n\s{4}npmRegistryServer:\s*['\"]?(\S+?)['\"]?$", text(os.path.join(folder, ".yarnrc.yml")), re.M):
        out["@" + scope] = url
    return out


# --- containers (Compose) ------------------------------------------------------------------------------------------
SENSITIVE = r"(/|/etc|/root|/home|/var/run|/run|/proc|/sys|/dev|/boot|/var/lib/docker|~|\$HOME)(/[^:\n'\"]*)?"
DATABASES = r"postgres|mysql|mariadb|mongo|redis|elasticsearch|opensearch|memcached|rabbitmq|cassandra"


def services(t: str) -> dict[str, str]:
    """Compose service name → its block of lines (top-level services: only)."""
    m = re.search(r"^services:\s*\n((?:[ \t].*\n|\s*\n)*)", t + "\n", re.M)
    if not m:
        return {}
    out, name, buf = {}, None, []
    indent = None
    for ln in m.group(1).splitlines():
        if ln.lstrip().startswith("#"):   # a comment that names the Docker socket mounts nothing
            continue
        k = re.match(r"^( +)([\w.-]+):\s*$", ln)
        if k and (indent is None or len(k.group(1)) == indent):
            indent = len(k.group(1))
            if name:
                out[name] = "\n".join(buf)
            name, buf = k.group(2), []
        elif name:
            buf.append(ln)
    if name:
        out[name] = "\n".join(buf)
    return out


def containers(fs: list[str]) -> None:
    for f in fs:
        b = os.path.basename(f)
        if not re.fullmatch(r"(docker-)?compose[\w.-]*\.ya?ml", b):
            continue
        for name, s in services(text(f)).items():
            k = f"{name}:{f}"
            hit = lambda rx: re.search(rx, s, re.M | re.I)  # noqa: E731
            if hit(r"^[ \t]+privileged:\s*true"):
                find("containers", "high", f"privileged:{k}", f, f"{name}: privileged gives the container the host")
            for ns in ("network", "pid", "ipc"):
                if hit(rf"^[ \t]+{ns}(_mode)?:\s*['\"]?host"):
                    find("containers", "high", f"host-{ns}:{k}", f, f"{name}: the host's {ns} namespace")
            if hit(r"docker\.sock"):
                find("containers", "high", f"docker-socket:{k}", f, f"{name}: the Docker socket is root on the host")
            for src in (x for x in re.findall(rf"^[ \t]+-[ \t]*['\"]?({SENSITIVE}):", s, re.M) if "docker.sock" not in x[0]):
                find("containers", "high", f"host-mount:{src[0]}:{k}", f, f"{name}: mounts {src[0]} from the host")
            caps = hit(r"^[ \t]+cap_add:\s*(\[[^\]]*\]|(?:\n[ \t]+-[^\n]*)+)")   # its own list only, never cap_drop's
            if caps and re.search(r"\b(ALL|SYS_ADMIN|SYS_PTRACE|SYS_MODULE|NET_ADMIN|DAC_READ_SEARCH)\b", caps.group(1)):
                find("containers", "high", f"cap-add:{k}", f, f"{name}: adds a capability that can reach the host")
            if hit(r"(seccomp|apparmor)[:=]\s*['\"]?unconfined"):
                find("containers", "high", f"unconfined:{k}", f, f"{name}: seccomp or AppArmor switched off")
            if hit(r"^[ \t]+devices:"):
                find("containers", "medium", f"devices:{k}", f, f"{name}: host devices passed in")
            if hit(r"^[ \t]+user:\s*['\"]?(root|0)(:0)?['\"]?\s*$"):
                find("containers", "medium", f"root:{k}", f, f"{name}: runs as root")
            for var in re.findall(r"^[ \t]+-?[ \t]*['\"]?(\w*(PASSWORD|SECRET|TOKEN|API_KEY|PRIVATE_KEY)\w*)['\"]?\s*[:=]\s*['\"]?(?!\$\{)[^\s'\"$][^\n]*", s, re.M | re.I):
                find("containers", "medium", f"env-secret:{var[0]}:{k}", f, f"{name}: {var[0]} is set in plain text: use secrets: or ${{{var[0]}}} from an untracked .env")
            img = hit(r"^[ \t]+image:\s*['\"]?([^\s'\"]+)")
            if img and (":" not in img.group(1).split("/")[-1] or img.group(1).endswith(":latest")) and "@sha256:" not in img.group(1):
                find("containers", "medium", f"unpinned:{k}", f, f"{name}: image {img.group(1)} has no version: builds change under you")
            if img and re.search(DATABASES, img.group(1)) and hit(r"^[ \t]+-\s*['\"]?\d+:\d+"):
                find("containers", "medium", f"db-exposed:{k}", f, f"{name}: a database port published on every interface: bind it to 127.0.0.1 or drop it")
            for what, rx, why in (("read-only", r"^[ \t]+read_only:\s*true", "no read-only root filesystem"), ("no-new-privileges", r"no-new-privileges", "no no-new-privileges"),
                                  ("cap-drop", r"^[ \t]+cap_drop:", "no cap_drop (ALL, then add back only what it needs)"), ("limits", r"^[ \t]+(mem_limit|cpus|pids_limit|deploy:)", "no memory, CPU or process limits"),
                                  ("healthcheck", r"^[ \t]+healthcheck:", "no health check")):
                if not hit(rx):
                    find("containers", "low", f"{what}:{k}", f, f"{name}: {why}")


# --- SLSA ----------------------------------------------------------------------------------------------------------
def slsa(fs: list[str]) -> dict:
    wf = {f: text(f) for f in fs if f.startswith(".github/workflows/") and f.endswith((".yml", ".yaml"))}
    release = {f: t for f, t in wf.items() if re.search(r"^\s*(release:|tags:)|gh release (create|upload)|npm publish|docker (push|buildx)|twine upload|cargo publish|goreleaser|softprops/action-gh-release", t, re.M)}
    try:
        m = json.loads(text(".project-setup.json") or "{}")
    except ValueError:
        m = {}
    vis = m.get("visibility", "unknown") if isinstance(m, dict) else "unknown"
    st = {"applicable": bool(release), "visibility": vis, "level": 0, "have": [], "missing": [], "notes": []}
    if not release:
        st["notes"].append("no workflow builds or publishes releases: the Build track has nothing to rate")
        return st
    allt = "\n".join(release.values())
    hosted = not re.search(r"runs-on:.*(self-hosted|vars(\.RUNS_ON|\[))", allt)
    attest = re.search(r"actions/attest(-build-provenance)?@", allt)
    generator = re.search(r"slsa-framework/slsa-github-generator/\.github/workflows/", allt)
    reusable_attest = any(re.search(r"workflow_call", t) and re.search(r"actions/attest(-build-provenance)?@", t) for t in wf.values()) and re.search(r"uses:\s*\./\.github/workflows/", allt)
    if re.search(r"sbom|syft|cyclonedx|spdx", allt, re.I):
        st["have"].append("an SBOM (lists what went in; not provenance)")
    if re.search(r"cosign sign-blob|cosign sign\b", allt):
        st["have"].append("a cosign signature (proves who signed the artifact; not provenance)")
    if generator:
        st["level"] = 3
        st["have"].append("slsa-github-generator: provenance signed in an isolated reusable workflow (Build L3 design)")
    elif attest:
        st["level"] = 3 if reusable_attest else 2
        st["have"].append("GitHub artifact attestations: provenance generated and signed by the hosted platform" + (", inside a reusable workflow" if reusable_attest else ""))
        if not reusable_attest:
            st["missing"].append("L3: sign in a reusable workflow, and verify with gh attestation verify --signer-workflow")
    else:
        st["missing"].append("L1: no provenance is generated (actions/attest-build-provenance, or slsa-github-generator)")
    if st["level"] >= 2 and not hosted:
        st["level"] = 1
        st["missing"].append("L2: the release runs on a self-hosted runner, not a hosted build platform")
    if not re.search(r"gh attestation verify|slsa-verifier|cosign verify-attestation", "\n".join(text(f) for f in fs if f.endswith((".md", ".sh", ".yml", ".yaml")))):
        st["missing"].append("verification: nothing tells consumers how to check the provenance (gh attestation verify / slsa-verifier) — a level counts only when it is checked")
    if vis != "public":
        st["notes"].append("private or internal: GitHub attestations need GitHub Enterprise Cloud here; slsa-github-generator would write the repository's name and workflow to the public Rekor log, so not without the owner's consent. Without them: SBOM, checksums and a key-signed file (no SLSA provenance)")
    st["notes"].append("Source track: git history exists; branch rules (.github/rulesets) are checked by project-setup audit, not rated here")
    st["notes"].append("claimable from the workflows, not verified: a level holds once a real release's provenance has been checked")
    return st


def accepted() -> set[str]:
    p = subprocess.run([sys.executable, "-I", os.path.join(HERE, "security-exceptions.py"), "ids", "project"], capture_output=True, text=True)
    return set(p.stdout.split())


def inline_scripts(out: str) -> int:
    n = 0
    for f in files():
        if not re.search(r"\.(html?|vue|svelte|php)$", f) or re.search(r"(^|/)(node_modules|vendor)/", f) or os.path.islink(f) or not os.path.isfile(f):
            continue
        with open(f, encoding="utf-8", errors="replace") as h:
            t = h.read()
        keep, pos, ext = [], 0, "js"
        for m in re.finditer(r"<script\b([^>]*)>(.*?)</script\b[^>]*>", t, re.S | re.I):
            if not m[2].strip() or re.search(r"\btype\s*=\s*[\"']?(?!module|(text|application)/(java|ecma)script)\w", m[1], re.I):
                continue   # JSON, templates, import maps
            if re.search(r"\blang\s*=\s*[\"']?ts", m[1]):
                ext = "ts"
            keep.append(re.sub(r"[^\n]", "", t[pos:m.start(2)]) + m[2] + ";")
            pos = m.end(2)
        if keep:
            to = os.path.join(out, f"{f}.{ext}")
            os.makedirs(os.path.dirname(to), exist_ok=True)
            with open(to, "w", encoding="utf-8") as h:
                h.write("".join(keep))
            n += 1
    print(f"scripts inside {n} page(s) or component(s) scanned as well")
    return 0


def main() -> int:
    a = sys.argv[1:]
    if len(a) == 2 and a[0] == "inline-scripts":
        out = os.path.abspath(a[1])
        os.chdir(subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True).stdout.strip() or ".")
        return inline_scripts(out)
    what = a[0] if a and a[0] in ("webhooks", "dependencies", "containers", "slsa", "all") else sys.exit(__doc__)
    os.chdir(subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True).stdout.strip() or ".")
    fs = files()
    for name, fn in (("webhooks", webhooks), ("dependencies", dependencies), ("containers", containers)):
        if what in (name, "all"):
            fn(fs)
    level = slsa(fs) if what in ("slsa", "all") else None
    ok = accepted()
    for x in F:
        x["accepted"] = x["id"] in ok
    stale = sorted(i for i in ok if not any(x["id"] == i for x in F)) if what == "all" else []
    bad = [x for x in F if x["severity"] == "high" and not x["accepted"]]
    if "--json" in a:
        print(json.dumps({"findings": F, "slsa": level, "accepted_but_gone": stale}, indent=2))
        return int(bool(bad))
    for x in sorted(F, key=lambda x: ({"high": 0, "medium": 1, "low": 2}[x["severity"]], x["id"])):
        print(f"{'✗' if x['severity'] == 'high' and not x['accepted'] else '!' if x['severity'] != 'low' else '·'} {x['severity']:6} {x['id']}  {x['where']}: {x['message']}{' (accepted)' if x['accepted'] else ''}")
    if level is not None:
        rated = f"L{level['level']} claimable from the workflows" if level["applicable"] else "not applicable"
        print(f"SLSA Build track: {rated}")
        for k in ("have", "missing", "notes"):
            for s in level[k]:
                print(f"  {k}: {s}")
    for i in stale:
        print(f"! accepted but no longer found: {i} — remove it from .github/security-exceptions.json")
    if not F and what != "slsa":
        print(f"{what}: nothing found")
    return int(bool(bad))


if __name__ == "__main__":
    sys.exit(main())
