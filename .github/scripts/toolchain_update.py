"""Propose verified updates for pinned toolchains, containers, and coupled packages."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
from urllib.error import HTTPError, URLError

from dependency_maintenance import (
    GO_TOOLS,
    REPO,
    SHA,
    VERSION,
    api,
    api_json,
    assess,
    base_tip,
    commit_on_base,
    compatible,
    dispatch_branch,
    fetch_bytes,
    fetch_json,
    oci_index_digest,
    repo_api,
    verify_upstream,
)


def latest_github_tag(repo):
    tags = api(f"repos/{repo}/tags?per_page=100")
    stable = [
        (tuple(map(int, tag["name"][1:].split("."))), tag["name"][1:])
        for tag in tags
        if re.fullmatch("v" + VERSION, tag["name"])
    ]
    return max(stable, key=lambda item: item[0])[1]


def latest_github_release(repo):
    rel = api(f"repos/{repo}/releases/latest")
    if rel.get("draft") or rel.get("prerelease"):
        return None
    return rel


def update_go_toolchain(root, summary):
    gomod = root / "go.mod"
    text = gomod.read_text()
    cur = re.search(rf"^go ({VERSION})$", text, re.M)[1]
    releases, _ = fetch_json("https://go.dev/dl/?mode=json")
    candidates = [
        r["version"].removeprefix("go")
        for r in releases
        if r.get("stable") and re.fullmatch("go" + VERSION, r.get("version", ""))
    ]
    compat = [v for v in candidates if compatible(cur, v)]
    if not compat:
        return
    new = max(compat, key=lambda v: tuple(map(int, v.split("."))))
    gomod.write_text(re.sub(rf"^go {re.escape(cur)}$", f"go {new}", text, count=1, flags=re.M))
    for doc_name in ("README.md", "docs/dependency-maintenance.md"):
        doc = root / doc_name
        doc.write_text(doc.read_text().replace(f"Go {cur}", f"Go {new}"))
    summary.append(f"Go toolchain `{cur}` -> `{new}`")


def update_node_lts(root, summary):
    ci_path = root / ".github/workflows/ci.yml"
    ci_text = ci_path.read_text()
    cur = re.search(rf"NODE_VERSION:\s*'({VERSION})'", ci_text)[1]
    releases, _ = fetch_json("https://nodejs.org/dist/index.json")
    lts = next(
        (r for r in releases if r.get("lts") and re.fullmatch("v" + VERSION, r.get("version", ""))
         and compatible(cur, r["version"][1:])),
        None,
    )
    if not lts:
        return
    new = lts["version"][1:]
    new_npm = lts.get("npm", "")
    ci_path.write_text(ci_text.replace(f"NODE_VERSION: '{cur}'", f"NODE_VERSION: '{new}'"))
    for wf in (".github/workflows/codeql.yml", ".github/workflows/toolchain-report.yml"):
        path = root / wf
        if path.is_file():
            path.write_text(re.sub(rf"(node-version:\s*'){VERSION}(')", rf"\g<1>{new}\g<2>", path.read_text()))
    readme = root / "README.md"
    readme.write_text(readme.read_text().replace(f"Node.js {cur}", f"Node.js {new}"))
    maint = root / "docs/dependency-maintenance.md"
    m_text = maint.read_text().replace(f"Node.js {cur}", f"Node.js {new}")
    if re.fullmatch(VERSION, new_npm):
        m_text = re.sub(rf"(which bundles\s+npm ){VERSION}", rf"\g<1>{new_npm}", m_text)
    maint.write_text(m_text)
    summary.append(f"Node.js LTS `{cur}` -> `{new}` (npm `{new_npm}`)")


def update_playwright(root, summary):
    pkg_path = root / "desktop/ui/package.json"
    ci_path = root / ".github/workflows/ci.yml"
    pkg = json.loads(pkg_path.read_text())
    cur = pkg["devDependencies"]["@playwright/test"]
    meta, _ = fetch_json("https://registry.npmjs.org/@playwright/test/latest")
    new = meta.get("version", "")
    if not compatible(cur, new):
        return
    try:
        digest = oci_index_digest(f"https://mcr.microsoft.com/v2/playwright/manifests/v{new}-noble")
    except (HTTPError, URLError, ValueError):
        return
    pkg["devDependencies"]["@playwright/test"] = new
    pkg["scripts"]["test:visual"] = re.sub(
        r"(mcr\.microsoft\.com/playwright@sha256:)[0-9a-f]{64}",
        rf"\g<1>{digest}",
        pkg["scripts"]["test:visual"],
    )
    pkg_path.write_text(json.dumps(pkg, indent=2) + "\n")
    ci_path.write_text(re.sub(
        r"(mcr\.microsoft\.com/playwright@sha256:)[0-9a-f]{64}",
        rf"\g<1>{digest}",
        ci_path.read_text(),
    ))
    subprocess.run(
        ["npm", "--prefix", str(root / "desktop/ui"), "install", "--package-lock-only",
         "--ignore-scripts", "--no-audit", "--no-fund"],
        check=True,
        timeout=120,
    )
    summary.append(f"Playwright `{cur}` -> `{new}` (`mcr.microsoft.com/playwright@sha256:{digest[:12]}…`)")


def update_wails(root, summary):
    gomod_path = root / "go.mod"
    pkg_path = root / "desktop/ui/package.json"
    m = re.search(rf"github\.com/wailsapp/wails/v3 v({VERSION})", gomod_path.read_text())
    if not m:
        return
    cur = m[1]
    releases = api("repos/wailsapp/wails/releases?per_page=30")
    candidates = [
        r["tag_name"][1:]
        for r in releases
        if not r.get("draft") and not r.get("prerelease")
        and re.fullmatch("v" + VERSION, r.get("tag_name", ""))
        and compatible(cur, r["tag_name"][1:])
    ]
    if not candidates:
        return
    new = max(candidates, key=lambda v: tuple(map(int, v.split("."))))
    try:
        fetch_json(f"https://registry.npmjs.org/@wailsio/runtime/{new}")
    except (HTTPError, URLError):
        return
    subprocess.run(["go", "get", f"github.com/wailsapp/wails/v3@v{new}"], cwd=root, check=True, timeout=180)
    subprocess.run(["go", "mod", "tidy"], cwd=root, check=True, timeout=180)
    pkg = json.loads(pkg_path.read_text())
    pkg["dependencies"]["@wailsio/runtime"] = new
    pkg_path.write_text(json.dumps(pkg, indent=2) + "\n")
    subprocess.run(
        ["npm", "--prefix", str(root / "desktop/ui"), "install", "--package-lock-only",
         "--ignore-scripts", "--no-audit", "--no-fund"],
        check=True,
        timeout=120,
    )
    summary.append(f"Wails `v{cur}` -> `v{new}` (Go + `@wailsio/runtime`)")


def update_official_runner(root, summary):
    dl_path = root / "internal/runnerpkg/download.go"
    acc_path = root / ".github/scripts/acceptance.py"
    dl_text = dl_path.read_text()
    cur = re.search(rf'const Version = "({VERSION})"', dl_text)[1]
    rel = latest_github_release("actions/runner")
    if not rel or not re.fullmatch("v" + VERSION, rel.get("tag_name", "")):
        return
    new = rel["tag_name"][1:]
    if not compatible(cur, new):
        return
    body_shas = dict(re.findall(r"<!-- BEGIN SHA ([\w-]+) -->([0-9a-f]{64})<!-- END SHA \1 -->", rel.get("body") or ""))
    by_name = {a["name"]: a for a in rel.get("assets", [])}
    platforms = ("linux-x64", "linux-arm64", "osx-x64", "osx-arm64", "win-x64", "win-arm64")
    resolved = {}
    for plat in platforms:
        ext = "zip" if plat.startswith("win-") else "tar.gz"
        asset = by_name.get(f"actions-runner-{plat}-{new}.{ext}")
        if not asset or not asset.get("digest", "").startswith("sha256:") or asset.get("size", 0) <= 0:
            return
        sha = asset["digest"].removeprefix("sha256:")
        if plat in body_shas and body_shas[plat] != sha:
            return
        resolved[plat] = (asset["size"], sha)
    updated = dl_text.replace(f'const Version = "{cur}"', f'const Version = "{new}"', 1)
    updated = updated.replace(f"actions/runner v{cur} release.", f"actions/runner v{new} release.", 1)
    for plat, (size, sha) in resolved.items():
        updated = re.sub(
            rf'(\{{"{re.escape(plat)}",\s+)[1-9][0-9]*(,\s+")[0-9a-f]{{64}}("\}},)',
            rf"\g<1>{size}\g<2>{sha}\g<3>",
            updated,
            count=1,
        )
    dl_path.write_text(updated)
    acc_path.write_text(re.sub(
        rf'^PINNED, OLDER = "{VERSION}", "{VERSION}"$',
        f'PINNED, OLDER = "{new}", "{cur}"',
        acc_path.read_text(),
        count=1,
        flags=re.M,
    ))
    summary.append(f"Official GitHub Actions runner `{cur}` -> `{new}`")


def update_sqlcipher(root, summary):
    mac_path = root / "packaging/macos/build-sqlcipher.sh"
    mac_text = mac_path.read_text()
    cur_mac = re.search(rf"^version=({VERSION})$", mac_text, re.M)[1]
    rel = latest_github_release("sqlcipher/sqlcipher")
    if rel and re.fullmatch("v" + VERSION, rel.get("tag_name", "")):
        new_mac = rel["tag_name"][1:]
        if compatible(cur_mac, new_mac):
            raw, _ = fetch_bytes(f"https://github.com/sqlcipher/sqlcipher/archive/refs/tags/v{new_mac}.tar.gz")
            with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as tf:
                names = set(tf.getnames())
            required = {
                f"sqlcipher-{new_mac}/configure",
                f"sqlcipher-{new_mac}/LICENSE.md",
                f"sqlcipher-{new_mac}/SQLITE_LICENSE.md",
            }
            if required <= names:
                sha = hashlib.sha256(raw).hexdigest()
                updated = re.sub(rf"^version={re.escape(cur_mac)}$", f"version={new_mac}", mac_text, count=1, flags=re.M)
                updated = re.sub(r"^archive_sha=[0-9a-f]{64}$", f"archive_sha={sha}", updated, count=1, flags=re.M)
                mac_path.write_text(updated)
                summary.append(f"SQLCipher (macOS source) `{cur_mac}` -> `{new_mac}`")

    win_path = root / "packaging/windows/install-sqlcipher.sh"
    win_text = win_path.read_text()
    cur_win = re.search(rf"^version=({VERSION}-[1-9][0-9]*)$", win_text, re.M)[1]
    msys, _ = fetch_json("https://packages.msys2.org/api/search?query=sqlcipher")
    item = next(
        (entry for entry in [msys["results"]["exact"], *msys["results"]["other"]]
         if entry.get("name") == "mingw-w64-sqlcipher"),
        None,
    )
    if item and {"ucrt64", "clangarm64"} <= set(item.get("repos", [])):
        cand = item.get("version", "")
        m_cur = re.fullmatch(rf"({VERSION})-([1-9][0-9]*)", cur_win)
        m_cand = re.fullmatch(rf"({VERSION})-([1-9][0-9]*)", cand)
        advance = m_cand and (
            (m_cand[1] == m_cur[1] and int(m_cand[2]) > int(m_cur[2]))
            or compatible(m_cur[1], m_cand[1])
        )
        if advance:
            try:
                ucrt, _ = fetch_bytes(f"https://repo.msys2.org/mingw/ucrt64/mingw-w64-ucrt-x86_64-sqlcipher-{cand}-any.pkg.tar.zst")
                fetch_bytes(f"https://repo.msys2.org/mingw/ucrt64/mingw-w64-ucrt-x86_64-sqlcipher-{cand}-any.pkg.tar.zst.sig")
                arm, _ = fetch_bytes(f"https://repo.msys2.org/mingw/clangarm64/mingw-w64-clang-aarch64-sqlcipher-{cand}-any.pkg.tar.zst")
                fetch_bytes(f"https://repo.msys2.org/mingw/clangarm64/mingw-w64-clang-aarch64-sqlcipher-{cand}-any.pkg.tar.zst.sig")
            except (HTTPError, URLError):
                return
            u_sha, a_sha = hashlib.sha256(ucrt).hexdigest(), hashlib.sha256(arm).hexdigest()
            lines = win_text.splitlines()
            digests = iter((u_sha, a_sha))
            out_lines = []
            for line in lines:
                if line.startswith("version="):
                    out_lines.append(f"version={cand}")
                elif re.fullmatch(r"\s+digest=[0-9a-f]{64}", line):
                    prefix = line.split("=", 1)[0]
                    out_lines.append(f"{prefix}={next(digests)}")
                else:
                    out_lines.append(line)
            win_path.write_text("\n".join(out_lines) + "\n")
            maint = root / "docs/dependency-maintenance.md"
            maint.write_text(maint.read_text().replace(f"SQLCipher {cur_win}", f"SQLCipher {cand}"))
            summary.append(f"SQLCipher (Windows MSYS2) `{cur_win}` -> `{cand}`")


def update_tools_and_containers(root, summary):
    ci_path = root / ".github/workflows/ci.yml"
    ci_text = ci_path.read_text()
    for tool_path, gh_repo in sorted(GO_TOOLS.items()):
        m = re.search(re.escape(tool_path) + rf"@v({VERSION})", ci_text)
        if not m:
            continue
        cur = m[1]
        if gh_repo == "golang/vuln":
            new = latest_github_tag(gh_repo)
        else:
            rel = latest_github_release(gh_repo)
            if not rel or not re.fullmatch("v" + VERSION, rel.get("tag_name", "")):
                continue
            new = rel["tag_name"][1:]
        if not compatible(cur, new):
            continue
        ci_text = ci_text.replace(f"{tool_path}@v{cur}", f"{tool_path}@v{new}")
        if gh_repo == "golang/vuln":
            env_path = root / "scripts/tool-versions.env"
            env_path.write_text(re.sub(
                rf"^GOVULNCHECK_VERSION={re.escape(cur)}$",
                f"GOVULNCHECK_VERSION={new}",
                env_path.read_text(),
                count=1,
                flags=re.M,
            ))
        summary.append(f"`{gh_repo}` `v{cur}` -> `v{new}`")

    tok, _ = fetch_json("https://auth.docker.io/token?service=registry.docker.io&scope=repository:library/fedora:pull")
    fedora_digest = oci_index_digest("https://registry-1.docker.io/v2/library/fedora/manifests/45", tok["token"])
    cur_fedora = re.search(r"fedora:45@sha256:([0-9a-f]{64})", ci_text)[1]
    if fedora_digest != cur_fedora:
        ci_text = ci_text.replace(f"fedora:45@sha256:{cur_fedora}", f"fedora:45@sha256:{fedora_digest}")
        fhost = root / ".github/acceptance/fedora-host.sh"
        fhost.write_text(fhost.read_text().replace(f"fedora:45@sha256:{cur_fedora}", f"fedora:45@sha256:{fedora_digest}"))
        summary.append(f"`fedora:45` container digest `{cur_fedora[:12]}…` -> `{fedora_digest[:12]}…`")
    ci_path.write_text(ci_text)

    rel_path = root / ".github/workflows/release.yml"
    rel_text = rel_path.read_text()
    cur_cosign = re.search(rf"gh release download v({VERSION}) --repo sigstore/cosign", rel_text)[1]
    cosign_rel = latest_github_release("sigstore/cosign")
    if cosign_rel and re.fullmatch("v" + VERSION, cosign_rel.get("tag_name", "")):
        new_cosign = cosign_rel["tag_name"][1:]
        if compatible(cur_cosign, new_cosign):
            asset = next((a for a in cosign_rel.get("assets", []) if a["name"] == "cosign-linux-amd64"), None)
            cs_asset = next((a for a in cosign_rel.get("assets", []) if a["name"] == "cosign_checksums.txt"), None)
            if asset and cs_asset and asset.get("digest", "").startswith("sha256:"):
                sha = asset["digest"].removeprefix("sha256:")
                cs_lines = fetch_bytes(cs_asset["browser_download_url"])[0].decode().splitlines()
                if any(line.strip() == f"{sha}  cosign-linux-amd64" for line in cs_lines):
                    updated = rel_text.replace(
                        f"gh release download v{cur_cosign} --repo sigstore/cosign",
                        f"gh release download v{new_cosign} --repo sigstore/cosign",
                        1,
                    )
                    updated = re.sub(
                        r"(printf ')[0-9a-f]{64}(  %s\\n' \"\$tool\" \| sha256sum --check --strict)",
                        rf"\g<1>{sha}\g<2>",
                        updated,
                        count=1,
                    )
                    rel_path.write_text(updated)
                    summary.append(f"Cosign `v{cur_cosign}` -> `v{new_cosign}`")


def collect_changes(root, originals):
    changed = {}
    for rel_path, before in originals.items():
        after = (root / rel_path).read_text()
        if before != after:
            changed[rel_path] = (before, after)
    return changed


def tracked_originals(root):
    candidates = (
        ".github/acceptance/fedora-host.sh",
        ".github/scripts/acceptance.py",
        ".github/workflows/ci.yml",
        ".github/workflows/codeql.yml",
        ".github/workflows/release.yml",
        ".github/workflows/toolchain-report.yml",
        "README.md",
        "desktop/ui/package-lock.json",
        "desktop/ui/package.json",
        "docs/dependency-maintenance.md",
        "go.mod",
        "go.sum",
        "internal/runnerpkg/download.go",
        "packaging/macos/build-sqlcipher.sh",
        "packaging/windows/install-sqlcipher.sh",
        "scripts/tool-versions.env",
    )
    return {p: (root / p).read_text() for p in candidates if (root / p).is_file()}


def run_updates(root):
    originals = tracked_originals(root)
    summary = []
    update_go_toolchain(root, summary)
    update_node_lts(root, summary)
    update_playwright(root, summary)
    update_wails(root, summary)
    update_official_runner(root, summary)
    update_sqlcipher(root, summary)
    update_tools_and_containers(root, summary)
    changes = collect_changes(root, originals)
    if not changes:
        return {}, []
    decision = assess(changes)
    if decision.reason:
        raise RuntimeError(f"Generated toolchain update failed policy check: {decision.reason}")
    upstream_error = verify_upstream(decision)
    if upstream_error:
        raise RuntimeError(f"Generated toolchain update failed upstream verification: {upstream_error}")
    return changes, summary


def publish_pull_request(base, changes, summary):
    branch = f"ci/toolchain-{base[:12]}"
    pages = repo_api("pulls?state=open&base=production&per_page=100", "--paginate", "--slurp")
    open_toolchain_prs = [
        p for page in pages for p in page
        if (p["head"]["repo"] or {}).get("full_name") == REPO and p["head"]["ref"].startswith("ci/toolchain-")
    ]
    if any(p["head"]["ref"] == branch for p in open_toolchain_prs):
        print(f"Automated toolchain PR on {branch} is already open for {base[:12]}.")
        return

    runtime_touch = bool(set(changes) & {"go.mod", "internal/runnerpkg/download.go", "packaging/macos/build-sqlcipher.sh",
                                         "packaging/windows/install-sqlcipher.sh"})
    prefix = "fix(deps)" if runtime_touch else "ci(deps)"
    title = f"{prefix}: automated verified toolchain and container updates"
    bullets = "\n".join(f"- {item}" for item in summary)
    body = f"Automated verified updates against official upstream releases and digests:\n\n{bullets}\n"
    message = f"{title}\n\n{bullets}"

    updated_files = {path: pair[1] for path, pair in changes.items()}
    commit_sha = commit_on_base(base, message, updated_files)
    api_json(f"repos/{REPO}/git/refs", {"ref": f"refs/heads/{branch}", "sha": commit_sha})
    pr = api_json(f"repos/{REPO}/pulls", {
        "title": title,
        "head": branch,
        "base": "production",
        "body": body,
    })
    dispatch_branch(branch)
    print(f"Opened #{pr['number']} ({branch} at {commit_sha[:12]}) and dispatched CI/CodeQL/Privacy.")

    for old_pr in open_toolchain_prs:
        old_ref = old_pr["head"]["ref"]
        api_json(f"repos/{REPO}/pulls/{old_pr['number']}", {"state": "closed"}, method="PATCH")
        subprocess.run(["gh", "api", f"repos/{REPO}/git/refs/heads/{old_ref}", "--method", "DELETE"],
                       check=False, timeout=30)
        print(f"Closed superseded toolchain PR #{old_pr['number']} ({old_ref}).")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--local", action="store_true", help="apply verified updates to the local working tree")
    parser.add_argument("--apply", action="store_true", help="create or refresh an automated GitHub PR on production")
    args = parser.parse_args()
    root = Path.cwd()
    if args.apply:
        base = base_tip()
        if not SHA.fullmatch(base) or os.environ.get("POLICY_SHA") != base:
            print("Production moved after the workflow started. Skipping until the next scheduled run.")
            return
    changes, summary = run_updates(root)
    if not changes:
        print("All tracked toolchains, containers, and coupled packages are up to date.")
        return
    for line in summary:
        print(f"- {line}")
    if args.apply:
        publish_pull_request(base, changes, summary)
    elif not args.local:
        for rel_path, (before, _) in changes.items():
            (root / rel_path).write_text(before)
        print("(Dry run: reverted local working tree after policy and upstream verification.)")


if __name__ == "__main__":
    main()
