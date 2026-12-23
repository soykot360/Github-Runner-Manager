"""Apply dependency and toolchain policy to GitHub-verified automated pull requests."""

import argparse
import base64
from dataclasses import dataclass
import hashlib
import json
import os
import re
import subprocess
from urllib.request import Request, urlopen


REPO = "soykot360/Github-Runner-Manager"
DEPENDABOT = {"id": 49699333, "login": "dependabot[bot]", "type": "Bot"}
ACTIONS_BOT = {"id": 41898282, "login": "github-actions[bot]", "type": "Bot"}
WEB_FLOW_ID = 19864447
REQUIRED_WORKFLOWS = ("ci.yml", "codeql.yml")
DISPATCH_WORKFLOWS = ("ci.yml", "codeql.yml", "privacy.yml")
WORKFLOW_FILES = {
    ".github/workflows/ci.yml",
    ".github/workflows/codeql.yml",
    ".github/workflows/dependency-maintenance.yml",
    ".github/workflows/privacy.yml",
    ".github/workflows/release.yml",
    ".github/workflows/stable-acceptance.yml",
    ".github/workflows/toolchain-report.yml",
    ".github/acceptance/probe.yml",
}
ACTIONS = {
    "actions/attest-build-provenance",
    "actions/checkout",
    "actions/create-github-app-token",
    "actions/dependency-review-action",
    "actions/download-artifact",
    "actions/setup-go",
    "actions/setup-node",
    "actions/upload-artifact",
    "github/codeql-action/analyze",
    "github/codeql-action/init",
    "msys2/setup-msys2",
}
GO_TOOLS = {
    "github.com/CycloneDX/cyclonedx-gomod/cmd/cyclonedx-gomod": "CycloneDX/cyclonedx-gomod",
    "github.com/google/go-licenses/v2": "google/go-licenses",
    "github.com/rhysd/actionlint/cmd/actionlint": "rhysd/actionlint",
    "github.com/zricethezav/gitleaks/v8": "gitleaks/gitleaks",
    "golang.org/x/vuln/cmd/govulncheck": "golang/vuln",
}
NPM_FILES = {"desktop/ui/package.json", "desktop/ui/package-lock.json"}
NPM_SECTIONS = {"dependencies", "devDependencies", "optionalDependencies", "peerDependencies"}
NPM_LICENSES = {"0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "MIT", "OFL-1.1"}
PIN_FILES = {
    ".github/acceptance/fedora-host.sh",
    ".github/scripts/acceptance.py",
    "README.md",
    "docs/dependency-maintenance.md",
    "internal/runnerpkg/download.go",
    "packaging/macos/build-sqlcipher.sh",
    "packaging/macos/requirements.txt",
    "packaging/windows/install-sqlcipher.sh",
    "scripts/tool-versions.env",
}
ALLOWED_FILES = WORKFLOW_FILES | NPM_FILES | PIN_FILES | {"go.mod", "go.sum"}

VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
PSEUDO_VERSION = re.compile(rf"^({VERSION})(?:-(?:0\.)?(\d{{14}})-[0-9a-f]{{12}})?(?:\+incompatible)?$")
SHA = re.compile(r"^[0-9a-f]{40}$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
USE = re.compile(rf"^(\s*(?:- )?uses:\s+)(\S+)@([0-9a-f]{{40}}) # (v{VERSION})$")
GO_RUN_TOOL = re.compile(rf"^(.*?\bgo run )([\w./-]+)@(v{VERSION})(\b.*)$")
NODE_ENV = re.compile(rf"^(\s*(?:NODE_VERSION|node-version):\s*')({VERSION})(')$")
PLAYWRIGHT_IMAGE = re.compile(r"^(\s*image:\s*mcr\.microsoft\.com/playwright@sha256:)([0-9a-f]{64})$")
PLAYWRIGHT_SCRIPT = re.compile(
    r'^(docker run --rm --ipc=host -v "\$PWD":/work -v /work/node_modules -w /work '
    r'-e PLAYWRIGHT_VISUAL=1 mcr\.microsoft\.com/playwright@sha256:)([0-9a-f]{64})( sh -c .+ sh)$'
)
FEDORA_IMAGE = re.compile(r"^(\s*(?:image:\s*|FROM\s+)fedora:45@sha256:)([0-9a-f]{64})$")
COSIGN_DL = re.compile(
    rf'^(\s*gh release download v)({VERSION})( --repo sigstore/cosign --pattern cosign-linux-amd64 --output "\$tool")$'
)
COSIGN_SHA = re.compile(r"^(\s*printf ')([0-9a-f]{64})(  %s\\n' \"\$tool\" \| sha256sum --check --strict)$")
GO_MOD_REQ = re.compile(r"^\s*(?:require\s+)?([\w./-]+)\s+(v\S+?)(\s*// indirect)?\s*$")
GO_SUM_LINE = re.compile(r"^([\w./-]+)\s+(v\S+)\s+(h1:[A-Za-z0-9+/=]{44})$")
PIP_ENTRY = re.compile(rf"^([A-Za-z0-9_.-]+)==({VERSION})((?:\s+--hash=sha256:[0-9a-f]{{64}})+)$")
RUNNER_CONST = re.compile(rf'^(const Version = ")({VERSION})(")$')
RUNNER_COMMENT = re.compile(rf'^(// These sizes and digests are from the official actions/runner v)({VERSION})( release\.)$')
RUNNER_ENTRY = re.compile(
    r'^(\t"(?:linux|darwin|windows)/(?:amd64|arm64)":\s+\{")'
    r'(linux-x64|linux-arm64|osx-x64|osx-arm64|win-x64|win-arm64)(",\s+)([1-9][0-9]*)(,\s+")([0-9a-f]{64})("\},)$'
)
ACCEPTANCE_PIN = re.compile(rf'^(PINNED, OLDER = ")({VERSION})(", ")({VERSION})(")$')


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


def same_go_major(before, after):
    if not re.fullmatch(VERSION, before) or not re.fullmatch(VERSION, after):
        return False
    old, new = tuple(map(int, before.split("."))), tuple(map(int, after.split(".")))
    return old[0] == new[0] and new > old


def compatible_go_version(before, after, indirect):
    if before.startswith("v") and after.startswith("v"):
        before, after = before[1:], after[1:]
    if same_go_major(before.removesuffix("+incompatible"), after.removesuffix("+incompatible")):
        return True
    if not indirect:
        return False
    old_m, new_m = PSEUDO_VERSION.fullmatch(before), PSEUDO_VERSION.fullmatch(after)
    if not old_m or not new_m:
        return False
    old_base, old_ts = old_m.groups()
    new_base, new_ts = new_m.groups()
    if old_base == new_base and old_ts and new_ts:
        return new_ts > old_ts
    return same_go_major(old_base, new_base)


def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate JSON keys")
    return fields


def parse_gomod(text):
    module_name = ""
    go_version = ""
    requires = {}
    in_require = False
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("//"):
            continue
        if in_require:
            if line == ")":
                in_require = False
                continue
            match = GO_MOD_REQ.fullmatch(raw)
            if not match or match[1] in requires:
                raise ValueError("Go change exceeds existing module version pins")
            requires[match[1]] = (match[2], bool(match[3]))
            continue
        if line == "require (":
            in_require = True
        elif line.startswith("module ") and not module_name:
            module_name = line.split(None, 1)[1]
        elif line.startswith("go ") and not go_version:
            go_version = line.split(None, 1)[1]
            if not re.fullmatch(VERSION, go_version):
                raise ValueError("invalid Go toolchain version")
        elif line.startswith("require "):
            match = GO_MOD_REQ.fullmatch(raw)
            if not match or match[1] in requires:
                raise ValueError("Go change exceeds existing module version pins")
            requires[match[1]] = (match[2], bool(match[3]))
        else:
            raise ValueError("Go directive requires maintainer review")
    if in_require or not module_name or not go_version:
        raise ValueError("incomplete go.mod")
    return module_name, go_version, requires


def parse_gosum(text):
    entries = {}
    for line in text.splitlines():
        if not line.strip():
            continue
        match = GO_SUM_LINE.fullmatch(line)
        if not match:
            raise ValueError("invalid go.sum entry")
        key = (match[1], match[2])
        if key in entries and entries[key] != match[3]:
            raise ValueError("duplicate conflicting go.sum checksum")
        entries[key] = match[3]
    return entries


def go_updates(files, state):
    if "go.mod" not in files:
        raise ValueError("go.sum changed without go.mod")
    old_mod, old_go, old_reqs = parse_gomod(files["go.mod"][0])
    new_mod, new_go, new_reqs = parse_gomod(files["go.mod"][1])
    if old_mod != new_mod:
        raise ValueError("Go module path changed")
    changed = {}
    if old_go != new_go:
        if not compatible(old_go, new_go):
            raise ValueError("Go toolchain major version changed")
        state["go_version"] = (old_go, new_go)
        state["checks"].append(("go", new_go))
    for module, (new_ver, indirect) in new_reqs.items():
        if module in old_reqs:
            old_ver, _ = old_reqs[module]
            if old_ver == new_ver:
                continue
            if not compatible_go_version(old_ver, new_ver, indirect):
                raise ValueError(f"Go incompatible update for {module}")
            changed[module] = (old_ver, new_ver)
            if module == "github.com/wailsapp/wails/v3":
                state["wails_go"] = new_ver.removeprefix("v")
        else:
            if not PSEUDO_VERSION.fullmatch(new_ver.removeprefix("v")):
                raise ValueError(f"Go invalid version for added module {module}")
            if not indirect:
                raise ValueError(f"Go new direct dependency {module} requires review")
            changed[module] = (None, new_ver)
    if not changed and old_go == new_go:
        raise ValueError("Go update contains no supported version change")
    if "go.sum" in files:
        old_sum, new_sum = (parse_gosum(text) for text in files["go.sum"])
        for key, digest in new_sum.items():
            if key in old_sum and old_sum[key] != digest:
                raise ValueError("Go existing module checksum changed")
            module, version = key
            base_ver = version.removesuffix("/go.mod")
            if key not in old_sum and (module not in new_reqs or new_reqs[module][0] != base_ver):
                raise ValueError("Go new checksum does not match go.mod requirements")
        for module, (_, new_ver) in changed.items():
            if (module, new_ver) not in new_sum and (module, new_ver + "/go.mod") not in new_sum:
                raise ValueError("Go updated module checksum missing")
    elif changed:
        raise ValueError("Go module requirements changed without go.sum")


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
    if "@wailsio/runtime" in edited:
        state["wails_npm"] = edited["@wailsio/runtime"]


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
        f_old, f_new = FEDORA_IMAGE.fullmatch(old), FEDORA_IMAGE.fullmatch(new)
        if f_old and f_new and f_old[1] == f_new[1] and f_old[2] != f_new[2]:
            state["fedora_digests"].add(f_new[2])
            state["checks"].append(("fedora_image", "45", f_new[2]))
            continue
        g_old, g_new = GO_RUN_TOOL.fullmatch(old), GO_RUN_TOOL.fullmatch(new)
        if g_old and g_new and (g_old[1], g_old[2], g_old[4]) == (g_new[1], g_new[2], g_new[4]):
            tool = g_new[2]
            if tool not in GO_TOOLS or not compatible(g_old[3][1:], g_new[3][1:]):
                raise ValueError("Go CLI tool update requires maintainer review")
            state["checks"].append(("go_tool", GO_TOOLS[tool], g_new[3]))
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


def sqlcipher_macos_updates(original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError("build-sqlcipher.sh structure changed")
    new_ver = new_sha = None
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        if old.startswith("version=") and new.startswith("version="):
            ov, nv = old.split("=", 1)[1], new.split("=", 1)[1]
            if not compatible(ov, nv):
                raise ValueError("SQLCipher major version changed")
            new_ver = nv
        elif old.startswith("archive_sha=") and new.startswith("archive_sha="):
            ns = new.split("=", 1)[1]
            if not SHA256.fullmatch(ns) or old == new:
                raise ValueError("invalid SQLCipher archive sha256")
            new_sha = ns
        else:
            raise ValueError("unexpected change in build-sqlcipher.sh")
    if not new_ver or not new_sha:
        raise ValueError("SQLCipher macOS version and archive_sha must update together")
    state["checks"].append(("sqlcipher_macos", new_ver, new_sha))


def sqlcipher_msys2_updates(original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError("install-sqlcipher.sh structure changed")
    new_ver = None
    digests = []
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        if old.startswith("version=") and new.startswith("version="):
            ov, nv = old.split("=", 1)[1], new.split("=", 1)[1]
            m_old = re.fullmatch(rf"({VERSION})-([1-9][0-9]*)", ov)
            m_new = re.fullmatch(rf"({VERSION})-([1-9][0-9]*)", nv)
            if not m_old or not m_new:
                raise ValueError("invalid MSYS2 SQLCipher package version")
            if m_old[1] == m_new[1]:
                if int(m_new[2]) <= int(m_old[2]):
                    raise ValueError("MSYS2 SQLCipher pkgrel did not advance")
            elif not compatible(m_old[1], m_new[1]):
                raise ValueError("MSYS2 SQLCipher major version changed")
            new_ver = nv
        elif re.fullmatch(r"\s+digest=[0-9a-f]{64}", old) and re.fullmatch(r"\s+digest=[0-9a-f]{64}", new):
            digests.append(new.split("=", 1)[1])
        else:
            raise ValueError("unexpected change in install-sqlcipher.sh")
    if not new_ver or len(digests) != 2:
        raise ValueError("MSYS2 SQLCipher version and both architecture digests must update together")
    state["sqlcipher_msys2"] = new_ver
    state["checks"].append(("sqlcipher_msys2", new_ver, digests[0], digests[1]))


def runner_updates(original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError("runnerpkg/download.go structure changed")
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
        raise ValueError("unexpected change in internal/runnerpkg/download.go")
    if not new_ver or comment_ver != new_ver or len(assets) != 6:
        raise ValueError("runnerpkg/download.go must update Version, comment, and all 6 platform digests")
    state["runner_version"] = (old_ver, new_ver)
    state["checks"].append(("runner", new_ver, tuple(sorted(assets))))


def acceptance_updates(original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError("acceptance.py line count changed")
    pin = None
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        m_old, m_new = ACCEPTANCE_PIN.fullmatch(old), ACCEPTANCE_PIN.fullmatch(new)
        if m_old and m_new and pin is None:
            pin = (m_new[4], m_new[2])
        else:
            raise ValueError("unexpected change in acceptance.py")
    if not pin:
        raise ValueError("no verifiable pin update in acceptance.py")
    state["acceptance_runner"] = pin


def tool_env_updates(original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError("tool-versions.env line count changed")
    changed = False
    for old, new in zip(old_lines, new_lines, strict=True):
        if old == new:
            continue
        if old.startswith("GOVULNCHECK_VERSION=") and new.startswith("GOVULNCHECK_VERSION="):
            ov, nv = old.split("=", 1)[1], new.split("=", 1)[1]
            if not compatible(ov, nv):
                raise ValueError("incompatible GOVULNCHECK_VERSION")
            state["checks"].append(("go_tool", "golang/vuln", f"v{nv}"))
            changed = True
        else:
            raise ValueError("unexpected change in scripts/tool-versions.env")
    if not changed:
        raise ValueError("no change in scripts/tool-versions.env")


def doc_pin_updates(path, original, updated, state):
    old_lines, new_lines = original.splitlines(), updated.splitlines()
    if len(old_lines) != len(new_lines):
        raise ValueError(f"{path} line count changed")
    token_re = re.compile(rf"(?:Go |Node\.js |npm |SQLCipher )({VERSION}(?:-[1-9][0-9]*)?)")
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
        "fedora_digests": set(),
    }
    try:
        if "go.mod" in files or "go.sum" in files:
            go_updates(files, state)
        if "desktop/ui/package.json" in files or "desktop/ui/package-lock.json" in files:
            npm_updates(files, state)
        for path in sorted(set(files) & WORKFLOW_FILES):
            workflow_updates(path, *files[path], state)
        if ".github/acceptance/fedora-host.sh" in files:
            workflow_updates(".github/acceptance/fedora-host.sh", *files[".github/acceptance/fedora-host.sh"], state)
        if "packaging/macos/requirements.txt" in files:
            pip_updates(*files["packaging/macos/requirements.txt"], state)
        if "packaging/macos/build-sqlcipher.sh" in files:
            sqlcipher_macos_updates(*files["packaging/macos/build-sqlcipher.sh"], state)
        if "packaging/windows/install-sqlcipher.sh" in files:
            sqlcipher_msys2_updates(*files["packaging/windows/install-sqlcipher.sh"], state)
        if "internal/runnerpkg/download.go" in files:
            runner_updates(*files["internal/runnerpkg/download.go"], state)
        if ".github/scripts/acceptance.py" in files:
            acceptance_updates(*files[".github/scripts/acceptance.py"], state)
        if "scripts/tool-versions.env" in files:
            tool_env_updates(*files["scripts/tool-versions.env"], state)
        for doc in ("README.md", "docs/dependency-maintenance.md"):
            if doc in files:
                doc_pin_updates(doc, *files[doc], state)

        # Enforce cross-file coupling invariants.
        if state.get("wails_go") != state.get("wails_npm"):
            raise ValueError("Wails Go module and @wailsio/runtime must update to the same version together")
        pw_npm = state.get("playwright_npm")
        pw_ci = state.get("playwright_ci_digest")
        pw_script = state.get("playwright_script_digest")
        if any((pw_npm, pw_ci, pw_script)):
            if not (pw_npm and pw_ci and pw_script and pw_ci == pw_script):
                raise ValueError("Playwright npm package and both container digests must update together")
            state["checks"].append(("playwright_image", pw_npm, pw_ci))
        if ("internal/runnerpkg/download.go" in files) != (".github/scripts/acceptance.py" in files):
            raise ValueError("runnerpkg/download.go and acceptance.py runner pins must update together")
        if "runner_version" in state and state.get("acceptance_runner") != state["runner_version"]:
            raise ValueError("acceptance.py runner pin disagrees with runnerpkg/download.go")
        if len(state["node_versions"]) > 1:
            raise ValueError("workflow Node.js versions must move to a single LTS version")
        if len(state["fedora_digests"]) > 1:
            raise ValueError("Fedora 45 image digests must match across workflows")
    except (AttributeError, TypeError, IndexError, KeyError, json.JSONDecodeError):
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
    req = Request(url, headers=headers or {})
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


def verify_upstream(decision):
    for action, version, sha in decision.pins:
        repo = "/".join(action.split("/")[:2])
        release = api(f"repos/{repo}/releases/tags/{version}")
        if release["draft"] or release["prerelease"] or api(f"repos/{repo}/commits/{version}")["sha"] != sha:
            return f"action pin {action}@{version} does not match an official stable release"
    for check in decision.checks:
        kind = check[0]
        if kind == "go":
            releases, _ = fetch_json("https://go.dev/dl/?mode=json")
            if not any(r.get("version") == f"go{check[1]}" and r.get("stable") for r in releases):
                return f"Go {check[1]} is not an official stable Go release"
        elif kind == "node":
            releases, _ = fetch_json("https://nodejs.org/dist/index.json")
            if not any(r.get("version") == f"v{check[1]}" and r.get("lts") for r in releases):
                return f"Node.js {check[1]} is not an official LTS release"
        elif kind == "playwright_image":
            _, pw_ver, digest = check
            got = oci_index_digest(f"https://mcr.microsoft.com/v2/playwright/manifests/v{pw_ver}-noble")
            if got != digest:
                return "Playwright container digest does not match official MCR release"
        elif kind == "fedora_image":
            _, tag, digest = check
            tok, _ = fetch_json(f"https://auth.docker.io/token?service=registry.docker.io&scope=repository:library/fedora:pull")
            got = oci_index_digest(f"https://registry-1.docker.io/v2/library/fedora/manifests/{tag}", tok["token"])
            if got != digest:
                return "Fedora container digest does not match official Docker Hub index"
        elif kind == "go_tool":
            _, repo, version = check
            if repo == "golang/vuln":
                tags = api(f"repos/{repo}/tags?per_page=100")
                if not any(t.get("name") == version for t in tags):
                    return f"Go tool tag {repo}@{version} not found"
            else:
                rel = api(f"repos/{repo}/releases/tags/{version}")
                if rel["draft"] or rel["prerelease"]:
                    return f"Go tool {repo}@{version} is not a stable release"
        elif kind == "cosign":
            _, ver, sha = check
            rel = api(f"repos/sigstore/cosign/releases/tags/v{ver}")
            if rel["draft"] or rel["prerelease"]:
                return "Cosign release is not stable"
            asset = next((a for a in rel["assets"] if a["name"] == "cosign-linux-amd64"), None)
            if not asset or asset.get("digest") != f"sha256:{sha}":
                return "Cosign checksum does not match official GitHub release asset"
        elif kind == "sqlcipher_macos":
            _, ver, sha = check
            rel = api(f"repos/sqlcipher/sqlcipher/releases/tags/v{ver}")
            if rel["draft"] or rel["prerelease"]:
                return "SQLCipher release is not stable"
            raw, _ = fetch_bytes(f"https://github.com/sqlcipher/sqlcipher/archive/refs/tags/v{ver}.tar.gz")
            if hashlib.sha256(raw).hexdigest() != sha:
                return "SQLCipher source archive checksum mismatch"
        elif kind == "sqlcipher_msys2":
            _, ver, ucrt_sha, arm_sha = check
            for repo_name, pkg_prefix, expected in (
                ("ucrt64", "mingw-w64-ucrt-x86_64-sqlcipher", ucrt_sha),
                ("clangarm64", "mingw-w64-clang-aarch64-sqlcipher", arm_sha),
            ):
                raw, _ = fetch_bytes(f"https://repo.msys2.org/mingw/{repo_name}/{pkg_prefix}-{ver}-any.pkg.tar.zst")
                if hashlib.sha256(raw).hexdigest() != expected:
                    return f"MSYS2 SQLCipher {repo_name} checksum mismatch"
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
    if pull["mergeable_state"] != "clean" or pull["base"]["sha"] != base:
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
    if not bot_pull(current) or current["head"]["sha"] != head or current["mergeable_state"] != "clean" or base_tip() != base:
        return "pull request or production moved during review"
    if dry_run:
        return f"eligible at {head} (dry run)"
    merged = repo_api(f"pulls/{number}/merge", "--method", "PUT", "-f", "merge_method=squash", "-f", f"sha={head}")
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
