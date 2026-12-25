"""Apply dependency and toolchain policy to GitHub-verified automated pull requests."""

import argparse
import base64
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib
from urllib.request import Request, urlopen


REPO = "soykot360/Github-Runner-Manager"
DEPENDABOT = {"id": 49699333, "login": "dependabot[bot]", "type": "Bot"}
ACTIONS_BOT = {"id": 41898282, "login": "github-actions[bot]", "type": "Bot"}
WEB_FLOW_ID = 19864447
# GitHub reports "blocked" even when every production rule is met; the merge API applies the rules itself.
MERGEABLE = {"clean", "blocked"}
REQUIRED_WORKFLOWS = ("ci.yml", "codeql.yml")
DISPATCH_WORKFLOWS = ("ci.yml", "codeql.yml", "privacy.yml")
# The workflows and the script their jobs run
WORKFLOW_FILES = {
    ".github/scripts/ci.sh",
    ".github/workflows/ci.yml",
    ".github/workflows/codeql.yml",
    ".github/workflows/dependency-maintenance.yml",
    ".github/workflows/privacy.yml",
    ".github/workflows/release.yml",
    ".github/workflows/toolchain-report.yml",
}
ACTIONS = {
    "actions/attest-build-provenance",
    "actions/checkout",
    "actions/dependency-review-action",
    "actions/download-artifact",
    "actions/setup-node",
    "actions/upload-artifact",
    "github/codeql-action/analyze",
    "github/codeql-action/init",
    "msys2/setup-msys2",
}
NPM_FILES = {"desktop/ui/package.json", "desktop/ui/package-lock.json"}
NPM_SECTIONS = {"dependencies", "devDependencies", "optionalDependencies", "peerDependencies"}
NPM_LICENSES = {"0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "MIT", "OFL-1.1"}
CARGO_FILES = {"Cargo.toml", "Cargo.lock"} | {f"crates/{name}/Cargo.toml" for name in ("backend", "cli", "core", "desktop", "ui", "ui-build")}
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
RUNNER_FILE = "crates/core/src/runnerpkg.rs"
PIN_FILES = {
    "README.md",
    RUNNER_FILE,
    "docs/dependency-maintenance.md",
    "packaging/macos/requirements.txt",
}
ALLOWED_FILES = WORKFLOW_FILES | NPM_FILES | CARGO_FILES | PIN_FILES

VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
SHA = re.compile(r"^[0-9a-f]{40}$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
USE = re.compile(rf"^(\s*(?:- )?uses:\s+)(\S+)@([0-9a-f]{{40}}) # (v{VERSION})$")
NODE_ENV = re.compile(rf"^(\s*(?:NODE_VERSION|node-version):\s*')({VERSION})(')$")
PLAYWRIGHT_IMAGE = re.compile(r"^(PLAYWRIGHT_IMAGE=mcr\.microsoft\.com/playwright@sha256:)([0-9a-f]{64})$")
PLAYWRIGHT_SCRIPT = re.compile(
    r'^(docker run --rm --ipc=host -v "\$PWD":/work -v /work/node_modules -w /work '
    r'-e PLAYWRIGHT_VISUAL=1 mcr\.microsoft\.com/playwright@sha256:)([0-9a-f]{64})( sh -c .+ sh)$'
)
BASE_IMAGES = (("ubuntu", "26.04"), ("ubuntu", "24.04"), ("fedora", "45"))
BASE_IMAGE = re.compile(r"^(\w+_IMAGE=(ubuntu|fedora):([\d.]+)@sha256:)([0-9a-f]{64})$")
COSIGN_DL = re.compile(
    rf'^(\s*gh release download v)({VERSION})( --repo sigstore/cosign --pattern cosign-linux-amd64 --output "\$tool")$'
)
COSIGN_SHA = re.compile(r"^(\s*printf ')([0-9a-f]{64})(  %s\\n' \"\$tool\" \| sha256sum --check --strict)$")
RUST_VERSION = re.compile(rf'^(rust-version = ")({VERSION})(")$')
CARGO_PIN = re.compile(rf'^([\w-]+ = (?:\{{ version = )?")({VERSION})(".*)$')
PIP_ENTRY = re.compile(rf"^([A-Za-z0-9_.-]+)==({VERSION})((?:\s+--hash=sha256:[0-9a-f]{{64}})+)$")
RUNNER_CONST = re.compile(rf'^(pub const VERSION: &str = ")({VERSION})(";)$')
RUNNER_COMMENT = re.compile(rf'^(/// These sizes and digests are from the official actions/runner v)({VERSION})( release\.)$')
RUNNER_ENTRY = re.compile(
    r'^(    \("(?:linux|darwin|windows)", "(?:amd64|arm64)", ")'
    r'(linux-x64|linux-arm64|osx-x64|osx-arm64|win-x64|win-arm64)(", )([1-9][0-9]*)(, ")([0-9a-f]{64})("\),)$'
)


@dataclass(frozen=True)
class Decision:
    reason: str = ""
    pins: tuple = ()
    checks: tuple = ()


def compatible(before, after):
    if not re.fullmatch(VERSION, before) or not re.fullmatch(VERSION, after):
        return False
    old, new = tuple(map(int, before.split("."))), tuple(map(int, after.split(".")))
    family = 1 if old[0] else 2
    return old[:family] == new[:family] and new > old


def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate JSON keys")
    return fields


def cargo_manifest(path, original, updated, state):
    """Only versions may move, and only to compatible ones."""
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError(f"{path} line count changed")
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        toolchain = path == "Cargo.toml"
        pattern = RUST_VERSION if toolchain else CARGO_PIN
        m_old, m_new = pattern.fullmatch(old), pattern.fullmatch(new)
        if not m_old or not m_new or (m_old[1], m_old[3]) != (m_new[1], m_new[3]) or not compatible(m_old[2], m_new[2]):
            raise ValueError(f"{path} changes exceed existing version pins")
        if toolchain:
            state["checks"].append(("rust", m_new[2]))


def cargo_lock(text):
    lock = tomllib.loads(text)
    if lock.keys() != {"version", "package"}:
        raise ValueError("Cargo.lock has unexpected sections")
    packages = {}
    for entry in lock["package"]:
        key = entry["name"], entry["version"]
        if key in packages:
            raise ValueError("Cargo.lock names a package twice")
        packages[key] = entry
    return lock["version"], packages


def cargo_updates(files, state):
    for path in sorted(set(files) & CARGO_FILES - {"Cargo.lock"}):
        cargo_manifest(path, *files[path], state)
    if "Cargo.lock" not in files:
        if set(files) & CARGO_FILES != {"Cargo.toml"}:
            raise ValueError("Cargo manifest changed without Cargo.lock")
        return
    (old_format, old), (new_format, new) = (cargo_lock(text) for text in files["Cargo.lock"])
    if old_format != new_format:
        raise ValueError("Cargo.lock format changed")
    known = {}
    for name, version in old:
        known.setdefault(name, []).append(version.partition("+")[0])
    own = {key for key, entry in old.items() if "source" not in entry}
    if own != {key for key, entry in new.items() if "source" not in entry}:
        raise ValueError("Cargo.lock changes the project's own packages")
    changed = False
    for key, entry in new.items():
        if key in own:
            continue
        if entry["source"] != CRATES_IO or not SHA256.fullmatch(entry.get("checksum", "")):
            raise ValueError(f"Cargo package {key[0]} does not come from crates.io with a checksum")
        if key in old:
            if old[key].get("checksum") != entry["checksum"]:
                raise ValueError("Cargo existing package checksum changed")
            continue
        changed = True
        # A new package can only be another one's dependency here; CI refuses licences that were not approved.
        if key[0] in known and not any(compatible(version, key[1].partition("+")[0]) for version in known[key[0]]):
            raise ValueError(f"Cargo incompatible update for {key[0]}")
        state["checks"].append(("crate", *key, entry["checksum"]))
    if not changed:
        raise ValueError("Cargo.lock contains no supported version change")


def npm_manifest(before, after, state):
    edited = {}
    if before.keys() != after.keys():
        raise ValueError("npm manifest fields changed")
    for key in before:
        if before[key] == after[key]:
            continue
        if key == "scripts":
            old_scripts, new_scripts = before["scripts"], after["scripts"]
            if old_scripts.keys() != new_scripts.keys():
                raise ValueError("npm scripts changed")
            for sname in old_scripts:
                if old_scripts[sname] == new_scripts[sname]:
                    continue
                if sname != "test:visual":
                    raise ValueError("npm script requires maintainer review")
                m_old = PLAYWRIGHT_SCRIPT.fullmatch(old_scripts[sname])
                m_new = PLAYWRIGHT_SCRIPT.fullmatch(new_scripts[sname])
                if not m_old or not m_new or m_old[1] != m_new[1] or m_old[3] != m_new[3] or m_old[2] == m_new[2]:
                    raise ValueError("npm test:visual change exceeds Playwright image digest")
                state["playwright_script_digest"] = m_new[2]
            continue
        if key not in NPM_SECTIONS or before[key].keys() != after[key].keys():
            raise ValueError("npm manifest changes exceed existing dependency pins")
        for name, value in before[key].items():
            if value != after[key][name]:
                if not compatible(value, after[key][name]):
                    raise ValueError(f"npm incompatible update for {name}")
                edited[name] = after[key][name]
    return edited


def validate_npm_package_entry(path, entry):
    name = path.rsplit("node_modules/", 1)[-1]
    if entry.get("license") not in NPM_LICENSES:
        raise ValueError(f"npm package license needs review for {name}")
    if entry.get("hasInstallScript") or "scripts" in entry:
        raise ValueError(f"npm lifecycle scripts are not permitted in {name}")
    if not entry.get("integrity", "").startswith("sha512-"):
        raise ValueError(f"npm integrity format changed for {name}")
    version = entry.get("version", "")
    if not re.fullmatch(VERSION, version):
        raise ValueError(f"npm non-standard package version for {name}")
    tarball = f"https://registry.npmjs.org/{name}/-/{name.split('/')[-1]}-{version}.tgz"
    if entry.get("resolved") != tarball:
        raise ValueError(f"npm updated tarball does not match the official registry for {name}")
    return name, version


def npm_updates(files, state):
    edited = {}
    script_state = {}
    if "desktop/ui/package.json" in files:
        edited = npm_manifest(*(json.loads(data, object_pairs_hook=unique_fields)
                                for data in files["desktop/ui/package.json"]), script_state)
    if "desktop/ui/package-lock.json" not in files:
        if script_state.get("playwright_script_digest") and not edited:
            state.update(script_state)
            return
        raise ValueError("npm manifest changed without lockfile")
    old, new = (json.loads(data, object_pairs_hook=unique_fields)
                for data in files["desktop/ui/package-lock.json"])
    if {k: v for k, v in old.items() if k != "packages"} != {k: v for k, v in new.items() if k != "packages"}:
        raise ValueError("npm lockfile metadata changed")
    roots = [lock["packages"][""] for lock in (old, new)]
    if npm_manifest(*roots, {}) != edited:
        raise ValueError("npm manifest and lockfile disagree")
    known = set()
    for path, newer in new["packages"].items():
        if not path:
            continue
        older = old["packages"].get(path)
        if older == newer:
            continue
        name, new_ver = validate_npm_package_entry(path, newer)
        if older is not None:
            if older.get("version") != new_ver and not compatible(older.get("version", ""), new_ver):
                raise ValueError(f"npm lock includes an incompatible update for {name}")
        known.add(name)
    removed = set(old["packages"]) - set(new["packages"])
    if not known and not removed:
        raise ValueError("npm lock contains no package changes")
    if not set(edited).issubset(known):
        raise ValueError("npm lock does not include the manifest updates")
    state.update(script_state)
    if "@playwright/test" in edited:
        state["playwright_npm"] = edited["@playwright/test"]


def workflow_updates(path, original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError(f"workflow line count changed in {path}")
    changed = False
    cosign_ver = None
    cosign_sha = None
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        changed = True
        u_old, u_new = USE.fullmatch(old), USE.fullmatch(new)
        if u_old and u_new and u_old.groups()[:2] == u_new.groups()[:2]:
            action, sha, version = u_new.groups()[1:]
            if action not in ACTIONS or not compatible(u_old[4][1:], version[1:]) or u_old[3] == sha:
                raise ValueError("action or version requires maintainer review")
            state["pins"].add((action, version, sha))
            continue
        n_old, n_new = NODE_ENV.fullmatch(old), NODE_ENV.fullmatch(new)
        if n_old and n_new and n_old[1] == n_new[1] and compatible(n_old[2], n_new[2]):
            state["node_versions"].add((n_old[2], n_new[2]))
            state["checks"].append(("node", n_new[2]))
            continue
        p_old, p_new = PLAYWRIGHT_IMAGE.fullmatch(old), PLAYWRIGHT_IMAGE.fullmatch(new)
        if p_old and p_new and p_old[1] == p_new[1] and p_old[2] != p_new[2]:
            state["playwright_ci_digest"] = p_new[2]
            continue
        b_old, b_new = BASE_IMAGE.fullmatch(old), BASE_IMAGE.fullmatch(new)
        if b_old and b_new and b_old[1] == b_new[1] and b_old[4] != b_new[4]:
            state["checks"].append(("base_image", b_new[2], b_new[3], b_new[4]))
            continue
        if path == ".github/workflows/release.yml":
            cd_old, cd_new = COSIGN_DL.fullmatch(old), COSIGN_DL.fullmatch(new)
            if cd_old and cd_new and cd_old[1] == cd_new[1] and compatible(cd_old[2], cd_new[2]):
                cosign_ver = cd_new[2]
                continue
            cs_old, cs_new = COSIGN_SHA.fullmatch(old), COSIGN_SHA.fullmatch(new)
            if cs_old and cs_new and cs_old[1] == cs_new[1] and cs_old[2] != cs_new[2]:
                cosign_sha = cs_new[2]
                continue
        raise ValueError(f"workflow changes exceed pinned dependency references in {path}")
    if (cosign_ver is None) != (cosign_sha is None):
        raise ValueError("Cosign version and checksum must update together")
    if cosign_ver and cosign_sha:
        state["checks"].append(("cosign", cosign_ver, cosign_sha))
    if not changed:
        raise ValueError(f"no verifiable workflow change in {path}")


def parse_pip_requirements(text):
    joined = re.sub(r"\\\r?\n\s*", " ", text.strip())
    packages = {}
    for raw in joined.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        match = PIP_ENTRY.fullmatch(line)
        if not match or match[1] in packages:
            raise ValueError("pip requirements must use exact version and sha256 pins")
        hashes = tuple(re.findall(r"--hash=sha256:([0-9a-f]{64})", match[3]))
        packages[match[1]] = (match[2], hashes)
    if not packages:
        raise ValueError("empty pip requirements")
    return packages


def pip_updates(original, updated, state):
    old_pkgs, new_pkgs = parse_pip_requirements(original), parse_pip_requirements(updated)
    if old_pkgs.keys() != new_pkgs.keys():
        raise ValueError("pip package membership changed")
    changed = False
    for name, (old_ver, old_hashes) in old_pkgs.items():
        new_ver, new_hashes = new_pkgs[name]
        if (old_ver, old_hashes) == (new_ver, new_hashes):
            continue
        if not compatible(old_ver, new_ver):
            raise ValueError(f"pip incompatible update for {name}")
        changed = True
        state["checks"].append(("pypi", name, new_ver, new_hashes))
    if not changed:
        raise ValueError("no verifiable pip update")


def runner_updates(original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError("runnerpkg.rs structure changed")
    old_ver = new_ver = comment_ver = None
    assets = []
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        c_old, c_new = RUNNER_CONST.fullmatch(old), RUNNER_CONST.fullmatch(new)
        if c_old and c_new:
            if not compatible(c_old[2], c_new[2]):
                raise ValueError("official runner major version changed")
            old_ver, new_ver = c_old[2], c_new[2]
            continue
        cm_old, cm_new = RUNNER_COMMENT.fullmatch(old), RUNNER_COMMENT.fullmatch(new)
        if cm_old and cm_new:
            comment_ver = cm_new[2]
            continue
        e_old, e_new = RUNNER_ENTRY.fullmatch(old), RUNNER_ENTRY.fullmatch(new)
        if e_old and e_new and e_old[1] == e_new[1] and e_old[2] == e_new[2]:
            assets.append((e_new[2], int(e_new[4]), e_new[6]))
            continue
        raise ValueError("unexpected change in runnerpkg.rs")
    if not new_ver or comment_ver != new_ver or len(assets) != 6:
        raise ValueError("runnerpkg.rs must update VERSION, comment, and all 6 platform digests")
    state["runner_version"] = (old_ver, new_ver)
    state["checks"].append(("runner", new_ver, tuple(sorted(assets))))


def doc_pin_updates(path, original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError(f"{path} line count changed")
    token_re = re.compile(rf"(?:Rust |Node\.js |npm )({VERSION}(?:-[1-9][0-9]*)?)")
    changed = False
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        if token_re.sub("PIN", old) != token_re.sub("PIN", new):
            raise ValueError(f"unexpected text change in {path}")
        for ov, nv in zip(token_re.findall(old), token_re.findall(new), strict=True):
            if ov != nv and not compatible(ov.split("-")[0], nv.split("-")[0]):
                if ov.split("-")[0] != nv.split("-")[0]:
                    raise ValueError(f"incompatible version reference in {path}")
        changed = True
    if not changed:
        raise ValueError(f"no version change in {path}")


def assess(files):
    if not files or not (set(files) <= ALLOWED_FILES):
        return Decision("unexpected or disallowed files")
    state = {
        "pins": set(),
        "checks": [],
        "node_versions": set(),
    }
    try:
        if set(files) & CARGO_FILES:
            cargo_updates(files, state)
        if "desktop/ui/package.json" in files or "desktop/ui/package-lock.json" in files:
            npm_updates(files, state)
        for path in sorted(set(files) & WORKFLOW_FILES):
            workflow_updates(path, *files[path], state)
        if "packaging/macos/requirements.txt" in files:
            pip_updates(*files["packaging/macos/requirements.txt"], state)
        if RUNNER_FILE in files:
            runner_updates(*files[RUNNER_FILE], state)
        for doc in ("README.md", "docs/dependency-maintenance.md"):
            if doc in files:
                doc_pin_updates(doc, *files[doc], state)

        # Enforce cross-file coupling invariants.
        pw_npm = state.get("playwright_npm")
        pw_ci = state.get("playwright_ci_digest")
        pw_script = state.get("playwright_script_digest")
        if any((pw_npm, pw_ci, pw_script)):
            if not (pw_npm and pw_ci and pw_script and pw_ci == pw_script):
                raise ValueError("Playwright npm package and both container digests must update together")
            state["checks"].append(("playwright_image", pw_npm, pw_ci))
        if len(state["node_versions"]) > 1:
            raise ValueError("workflow Node.js versions must move to a single LTS version")
    except (AttributeError, TypeError, IndexError, KeyError, json.JSONDecodeError, tomllib.TOMLDecodeError):
        return Decision("invalid dependency data")
    except ValueError as error:
        return Decision(str(error))
    return Decision(pins=tuple(sorted(state["pins"])), checks=tuple(dict.fromkeys(state["checks"])))


def bot_pull(pull):
    base, head, author = pull["base"], pull["head"], pull["user"]
    if (pull["state"] != "open" or pull["draft"] or base["ref"] != "production"
            or base["repo"]["full_name"] != REPO or (head["repo"] or {}).get("full_name") != REPO):
        return False
    ref = head["ref"]
    if ref.startswith("dependabot/") and all(author.get(k) == v for k, v in DEPENDABOT.items()):
        return True
    if ref.startswith("ci/toolchain-") and all(author.get(k) == v for k, v in ACTIONS_BOT.items()):
        return True
    return False


def verified_bot_commit(pull, commit):
    if not commit["commit"]["verification"]["verified"]:
        return False
    if (commit["committer"] or {}).get("id") != WEB_FLOW_ID:
        return False
    author_id = (commit["author"] or {}).get("id")
    if pull["head"]["ref"].startswith("dependabot/"):
        return author_id in {DEPENDABOT["id"], ACTIONS_BOT["id"]}
    return author_id == ACTIONS_BOT["id"]


def checks_pass(checks):
    return {"CI passed", "CodeQL"} <= {item["name"] for item in checks} and all(
        item["state"] == "SUCCESS" for item in checks
    )


def api(path, *args):
    output = subprocess.check_output(["gh", "api", path, *args], timeout=45)
    return json.loads(output) if output else None


def repo_api(path, *args):
    return api(f"repos/{REPO}/{path}", *args)


def fetch_bytes(url, headers=None, timeout=60):
    # crates.io refuses clients without a name.
    req = Request(url, headers={"User-Agent": "dependency-maintenance"} | (headers or {}))
    with urlopen(req, timeout=timeout) as resp:
        return resp.read(), {k.lower(): v for k, v in resp.headers.items()}


def fetch_json(url, headers=None):
    raw, hdrs = fetch_bytes(url, headers=headers, timeout=30)
    return json.loads(raw), hdrs


def oci_index_digest(registry_url, token=None):
    headers = {
        "Accept": "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json"
    }
    if token:
        headers["Authorization"] = f"Bearer {token}"
    body, hdrs = fetch_json(registry_url, headers=headers)
    arches = {m.get("platform", {}).get("architecture") for m in body.get("manifests", [])}
    digest = hdrs.get("docker-content-digest", "")
    if not {"amd64", "arm64"} <= arches or not digest.startswith("sha256:"):
        raise ValueError("OCI image index missing amd64/arm64 or content digest")
    return digest.removeprefix("sha256:")


def hub_digest(name, tag):
    """The digest an official Docker Hub image's tag has now."""
    tok, _ = fetch_json(f"https://auth.docker.io/token?service=registry.docker.io&scope=repository:library/{name}:pull")
    return oci_index_digest(f"https://registry-1.docker.io/v2/library/{name}/manifests/{tag}", tok["token"])


def stable_rust():
    channel, _ = fetch_bytes("https://static.rust-lang.org/dist/channel-rust-stable.toml")
    return tomllib.loads(channel.decode())["pkg"]["rust"]["version"].split()[0]


def verify_upstream(decision):
    for action, version, sha in decision.pins:
        repo = "/".join(action.split("/")[:2])
        release = api(f"repos/{repo}/releases/tags/{version}")
        if release["draft"] or release["prerelease"] or api(f"repos/{repo}/commits/{version}")["sha"] != sha:
            return f"action pin {action}@{version} does not match an official stable release"
    for check in decision.checks:
        kind = check[0]
        if kind == "rust":
            if stable_rust() != check[1]:
                return f"Rust {check[1]} is not the current stable release"
        elif kind == "crate":
            _, name, version, checksum = check
            meta, _ = fetch_json(f"https://crates.io/api/v1/crates/{name}/{version}")
            if meta["version"]["checksum"] != checksum or meta["version"]["yanked"]:
                return f"crates.io does not offer {name} {version} with this checksum"
        elif kind == "node":
            releases, _ = fetch_json("https://nodejs.org/dist/index.json")
            if not any(r.get("version") == f"v{check[1]}" and r.get("lts") for r in releases):
                return f"Node.js {check[1]} is not an official LTS release"
        elif kind == "playwright_image":
            _, pw_ver, digest = check
            got = oci_index_digest(f"https://mcr.microsoft.com/v2/playwright/manifests/v{pw_ver}-noble")
            if got != digest:
                return "Playwright container digest does not match official MCR release"
        elif kind == "base_image":
            _, name, tag, digest = check
            if hub_digest(name, tag) != digest:
                return f"{name}:{tag} container digest does not match official Docker Hub index"
        elif kind == "cosign":
            _, ver, sha = check
            rel = api(f"repos/sigstore/cosign/releases/tags/v{ver}")
            if rel["draft"] or rel["prerelease"]:
                return "Cosign release is not stable"
            asset = next((a for a in rel["assets"] if a["name"] == "cosign-linux-amd64"), None)
            if not asset or asset.get("digest") != f"sha256:{sha}":
                return "Cosign checksum does not match official GitHub release asset"
        elif kind == "runner":
            _, ver, assets = check
            rel = api(f"repos/actions/runner/releases/tags/v{ver}")
            if rel["draft"] or rel["prerelease"]:
                return "Official actions/runner release is not stable"
            by_name = {a["name"]: a for a in rel["assets"]}
            for plat, size, sha in assets:
                ext = "zip" if plat.startswith("win-") else "tar.gz"
                asset = by_name.get(f"actions-runner-{plat}-{ver}.{ext}")
                if not asset or asset.get("size") != size or asset.get("digest") != f"sha256:{sha}":
                    return f"Official runner asset {plat} size or digest mismatch"
        elif kind == "pypi":
            _, pkg, ver, hashes = check
            meta, _ = fetch_json(f"https://pypi.org/pypi/{pkg}/{ver}/json")
            published = {u.get("digests", {}).get("sha256") for u in meta.get("urls", [])}
            if not set(hashes) <= published:
                return f"PyPI checksum mismatch for {pkg}=={ver}"
    return ""


def base_tip():
    return repo_api("git/ref/heads/production")["object"]["sha"]


def release_pending():
    """Why automatic merges wait: a release publishes only from the tip it was built from."""
    notes = Path(__file__).resolve().parents[2] / "docs" / "release-notes.md"
    tag = "v" + notes.read_text().split("\n", 1)[0].split()[-1]
    # shortcut: a stable version is covered only once Package release runs, when stable builds collide too
    if not any(item["tag_name"] == tag and not item["draft"] for item in repo_api("releases?per_page=100")):
        return f"{tag} is not published yet"
    runs = repo_api("actions/workflows/release.yml/runs?per_page=10")["workflow_runs"]
    return "a release is being published" if any(run["status"] != "completed" for run in runs) else ""


def latest_runs(sha):
    runs = {}
    for workflow in REQUIRED_WORKFLOWS:
        result = repo_api(f"actions/workflows/{workflow}/runs?branch=production&head_sha={sha}&per_page=30")
        runs[workflow] = [run for run in result["workflow_runs"] if run["head_sha"] == sha
                          and run["event"] in {"push", "workflow_dispatch", "schedule"}]
    return runs


def dispatch_branch(branch, workflows=DISPATCH_WORKFLOWS):
    for workflow in workflows:
        repo_api(f"actions/workflows/{workflow}/dispatches", "--method", "POST", "-f", f"ref={branch}")


def validate_production(sha, dry_run):
    healthy = True
    for workflow, runs in latest_runs(sha).items():
        if not runs:
            if not dry_run and base_tip() == sha:
                repo_api(f"actions/workflows/{workflow}/dispatches", "--method", "POST", "-f", "ref=production")
                print(f"Dispatched {workflow} for production at {sha}")
            healthy = False
        elif runs[0]["conclusion"] != "success":
            print(f"Waiting on or blocked by {runs[0]['html_url']}")
            healthy = False
    return healthy


def read_blob(path, sha):
    contents = repo_api(f"contents/{path}?ref={sha}")
    if contents.get("type") != "file" or contents.get("encoding") != "base64" or contents["size"] > 2_000_000:
        raise ValueError("unexpected dependency file")
    return base64.b64decode(contents["content"]).decode()


def commit_on_base(base, message, updated_files):
    base_commit = repo_api(f"git/commits/{base}")
    tree_entries = []
    for path, content in sorted(updated_files.items()):
        blob = api_json(f"repos/{REPO}/git/blobs", {"content": content, "encoding": "utf-8"})
        tree_entries.append({"path": path, "mode": "100644", "type": "blob", "sha": blob["sha"]})
    new_tree = api_json(f"repos/{REPO}/git/trees", {"base_tree": base_commit["tree"]["sha"], "tree": tree_entries})
    return api_json(f"repos/{REPO}/git/commits", {
        "message": message,
        "tree": new_tree["sha"],
        "parents": [base],
    })["sha"]


def api_json(path, payload, method="POST"):
    proc = subprocess.run(
        ["gh", "api", path, "--method", method, "--input", "-"],
        input=json.dumps(payload).encode(),
        capture_output=True,
        check=True,
        timeout=45,
    )
    return json.loads(proc.stdout) if proc.stdout else None


def rebase_behind_pull(pull, commit, old_base, base, changed_files):
    ref = pull["head"]["ref"]
    if not ref.startswith("dependabot/"):
        return "stale toolchain pull request awaits next toolchain refresh"
    for filename, (old_text, _) in changed_files.items():
        if read_blob(filename, base) != old_text:
            try:
                api_json(f"repos/{REPO}/pulls/{pull['number']}/update-branch", {
                    "expected_head_sha": pull["head"]["sha"],
                    "update_method": "rebase",
                }, method="PUT")
                dispatch_branch(ref)
                return "REBASED"
            except subprocess.CalledProcessError:
                return "waiting for Dependabot to resolve conflict with latest production"
    new_sha = commit_on_base(base, commit["commit"]["message"],
                             {name: pair[1] for name, pair in changed_files.items()})
    api_json(f"repos/{REPO}/git/refs/heads/{ref}", {"sha": new_sha, "force": True}, method="PATCH")
    dispatch_branch(ref)
    print(f"Rebased #{pull['number']} onto {base[:12]} at {new_sha[:12]} and dispatched validation")
    return "REBASED"


def ensure_validation_runs(pull, head, dry_run):
    dispatched = False
    for workflow in REQUIRED_WORKFLOWS:
        runs = repo_api(f"actions/workflows/{workflow}/runs?head_sha={head}&per_page=30")
        matching = [run for run in runs["workflow_runs"] if run["head_sha"] == head
                    and run["head_branch"] == pull["head"]["ref"]
                    and run["event"] in {"pull_request", "workflow_dispatch"}]
        if not matching and not dry_run:
            repo_api(f"actions/workflows/{workflow}/dispatches", "--method", "POST", "-f", f"ref={pull['head']['ref']}")
            print(f"Dispatched {workflow} for #{pull['number']} at {head[:12]}")
            dispatched = True
    return dispatched


def delete_merged_branch(ref):
    # GitHub left the branch behind when this workflow's token merged #72, despite the repository setting.
    try:
        repo_api(f"git/refs/heads/{ref}", "--method", "DELETE")
        print(f"Deleted {ref}")
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
        print(f"Could not delete {ref}; it may already be gone")


def review(number, base, dry_run):
    pull = repo_api(f"pulls/{number}")
    if not bot_pull(pull):
        return "not a verified automated pull request targeting production"
    head = pull["head"]["sha"]
    if not SHA.fullmatch(head) or pull["commits"] != 1:
        return "expected a single, verified bot commit"
    commit = repo_api(f"commits/{head}")
    parents = [parent["sha"] for parent in commit["parents"]]
    if not verified_bot_commit(pull, commit) or len(parents) != 1:
        return "head commit identity or ancestry needs review"
    parent_sha = parents[0]
    if pull["changed_files"] == 0 or pull["changed_files"] > len(ALLOWED_FILES):
        return "change exceeds the dependency file allowlist"
    changed = repo_api(f"pulls/{number}/files?per_page=100")
    if len(changed) != pull["changed_files"] or any(
        item["filename"] not in ALLOWED_FILES or item["status"] != "modified" for item in changed
    ):
        return "unexpected files or change type"
    tree_sha = commit["commit"]["tree"]["sha"]
    tree = repo_api(f"git/trees/{tree_sha}?recursive=1")
    regular_files = {entry["path"] for entry in tree["tree"] if entry["type"] == "blob" and entry["mode"] == "100644"}
    if tree["truncated"] or not {item["filename"] for item in changed} <= regular_files:
        return "dependency changes must be ordinary non-executable files"
    file_pairs = {item["filename"]: (read_blob(item["filename"], parent_sha), read_blob(item["filename"], head))
                  for item in changed}
    decision = assess(file_pairs)
    if decision.reason:
        return decision.reason
    upstream_error = verify_upstream(decision)
    if upstream_error:
        return upstream_error
    if parent_sha != base:
        if dry_run:
            return f"eligible for automated rebase onto {base[:12]} (dry run)"
        return rebase_behind_pull(pull, commit, parent_sha, base, file_pairs)
    if ensure_validation_runs(pull, head, dry_run):
        return "REBASED"
    if pull["mergeable_state"] not in MERGEABLE or pull["base"]["sha"] != base:
        return "waiting for a clean, up-to-date pull request"
    check_query = subprocess.run(["gh", "pr", "checks", str(number), "--repo", REPO, "--required",
                                  "--json", "name,state"], capture_output=True, timeout=45)
    if check_query.returncode != 0 or not checks_pass(json.loads(check_query.stdout)):
        return "required CI or CodeQL results are incomplete or unsuccessful"
    for workflow in REQUIRED_WORKFLOWS:
        runs = repo_api(f"actions/workflows/{workflow}/runs?head_sha={head}&per_page=30")
        matching = [run for run in runs["workflow_runs"] if run["head_sha"] == head
                    and run["head_branch"] == pull["head"]["ref"]
                    and run["event"] in {"pull_request", "workflow_dispatch"}]
        if not matching or matching[0]["conclusion"] != "success":
            return "the exact branch validation run is incomplete or unsuccessful"
    current = repo_api(f"pulls/{number}")
    if not bot_pull(current) or current["head"]["sha"] != head or current["mergeable_state"] not in MERGEABLE or base_tip() != base:
        return "pull request or production moved during review"
    if dry_run:
        return f"eligible at {head} (dry run)"
    try:
        merged = repo_api(f"pulls/{number}/merge", "--method", "PUT", "-f", "merge_method=squash", "-f", f"sha={head}")
    except subprocess.CalledProcessError:
        return "GitHub's production rules refused the merge"
    if not merged["merged"]:
        raise RuntimeError("GitHub rejected the protected squash merge")
    print(f"Merged #{number} at {merged['sha']}")
    validate_production(merged["sha"], dry_run=False)
    delete_merged_branch(current["head"]["ref"])
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--apply", action="store_true", help="rebase or merge an eligible verified pull request")
    args = parser.parse_args()
    base = base_tip()
    if not SHA.fullmatch(base):
        raise RuntimeError("invalid production commit")
    if args.apply and os.environ.get("POLICY_SHA") != base:
        print("Production moved after the workflow started. A fresh run will use the new policy.")
        return
    if args.apply and (reason := release_pending()):
        print(f"Automatic merges wait: {reason}.")
        return
    if not validate_production(base, not args.apply):
        print("Production requires successful CI and CodeQL before another automated merge.")
        return
    pages = repo_api("pulls?state=open&base=production&per_page=100", "--paginate", "--slurp")
    for pull in (pull for page in pages for pull in page if bot_pull(pull)):
        number = pull["number"]
        result = review(number, base, not args.apply)
        if result in {None, "REBASED"}:
            break
        print(f"#{number}: {result}")


if __name__ == "__main__":
    main()
