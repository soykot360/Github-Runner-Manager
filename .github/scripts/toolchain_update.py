"""Propose verified updates for pinned toolchains, containers, and coupled packages."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
from urllib.error import HTTPError, URLError

from dependency_maintenance import (
    BASE_IMAGES,
    REPO,
    RUNNER_FILE,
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
    hub_digest,
    oci_index_digest,
    repo_api,
    stable_rust,
    verify_upstream,
)


def latest_github_release(repo):
    rel = api(f"repos/{repo}/releases/latest")
    if rel.get("draft") or rel.get("prerelease"):
        return None
    return rel


def update_rust_toolchain(root, summary):
    manifest = root / "Cargo.toml"
    text = manifest.read_text()
    cur, new = re.search(rf'^rust-version = "({VERSION})"$', text, re.M)[1], stable_rust()
    if not compatible(cur, new):
        return
    manifest.write_text(text.replace(f'rust-version = "{cur}"', f'rust-version = "{new}"', 1))
    for doc_name in ("README.md", "docs/dependency-maintenance.md"):
        doc = root / doc_name
        doc.write_text(doc.read_text().replace(f"Rust {cur}", f"Rust {new}"))
    summary.append(f"Rust toolchain `{cur}` -> `{new}`")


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
    for wf in (".github/workflows/toolchain-report.yml",):
        path = root / wf
        if path.is_file():
            path.write_text(re.sub(rf"((?:node-version|NODE_VERSION):\s*'){VERSION}(')", rf"\g<1>{new}\g<2>", path.read_text()))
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
    ci_path = root / ".github/scripts/ci.sh"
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


def update_official_runner(root, summary):
    dl_path = root / RUNNER_FILE
    dl_text = dl_path.read_text()
    cur = re.search(rf'const VERSION: &str = "({VERSION})"', dl_text)[1]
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
    updated = dl_text.replace(f'const VERSION: &str = "{cur}"', f'const VERSION: &str = "{new}"', 1)
    updated = updated.replace(f"actions/runner v{cur} release.", f"actions/runner v{new} release.", 1)
    for plat, (size, sha) in resolved.items():
        updated = re.sub(
            rf'("{re.escape(plat)}", )[1-9][0-9]*(, ")[0-9a-f]{{64}}("\),)',
            rf"\g<1>{size}\g<2>{sha}\g<3>",
            updated,
            count=1,
        )
    dl_path.write_text(updated)
    summary.append(f"Official GitHub Actions runner `{cur}` -> `{new}`")


def update_tools_and_containers(root, summary):
    ci_path = root / ".github/scripts/ci.sh"
    ci_text = ci_path.read_text()
    for name, tag in BASE_IMAGES:
        image = f"{name}:{tag}"
        new = hub_digest(name, tag)
        cur = re.search(re.escape(image) + r"@sha256:([0-9a-f]{64})", ci_text)[1]
        if new != cur:
            ci_text = ci_text.replace(f"{image}@sha256:{cur}", f"{image}@sha256:{new}")
            summary.append(f"`{image}` container digest `{cur[:12]}…` -> `{new[:12]}…`")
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
        ".github/scripts/ci.sh",
        ".github/workflows/ci.yml",
        ".github/workflows/release.yml",
        ".github/workflows/toolchain-report.yml",
        "Cargo.toml",
        "README.md",
        RUNNER_FILE,
        "desktop/ui/package-lock.json",
        "desktop/ui/package.json",
        "docs/dependency-maintenance.md",
    )
    return {p: (root / p).read_text() for p in candidates if (root / p).is_file()}


def run_updates(root):
    originals = tracked_originals(root)
    summary = []
    update_rust_toolchain(root, summary)
    update_node_lts(root, summary)
    update_playwright(root, summary)
    update_official_runner(root, summary)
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

    runtime_touch = bool(set(changes) & {"Cargo.toml", RUNNER_FILE})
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
