"""Validate, assemble and publish exact native build outputs."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from dependency_maintenance import REPO, repo_api

NUM = r"(?:0|[1-9][0-9]*)"
BASE = rf"{NUM}\.{NUM}\.{NUM}"
PLATFORMS = {
    "ubuntu-26.04": "linux_amd64",
    "ubuntu-26.04-arm": "linux_arm64",
    "ubuntu-24.04": "ubuntu2404_amd64",
    "ubuntu-24.04-arm": "ubuntu2404_arm64",
    "windows-2025": "windows_amd64",
    "windows-11-arm": "windows_arm64",
    "macos-26": "macos_arm64",
    "macos-26-intel": "macos_amd64",
    "fedora-45-amd64": "fedora45_amd64",
    "fedora-45-arm64": "fedora45_arm64",
}
COMMON = {"BUILDINFO.txt", "cli.cdx.json", "desktop-go.cdx.json", "desktop-npm.cdx.json", "third-party-notices.tar.gz"}
SOURCE = "refs/heads/production"


def channel(version):
    if re.fullmatch(rf"{BASE}-(?:alpha|beta|rc)\.[1-9][0-9]*", version):
        return "preview"
    if re.fullmatch(BASE, version):
        return "stable"
    raise ValueError("Expected a stable version or an alpha, beta or rc version with an ordinal")


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def checked_files(root):
    files = set()
    for line in (root / "SHA256SUMS").read_text().splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([a-zA-Z0-9_.-]+)", line)
        if not match or match[2] in {".", "..", "SHA256SUMS"} or match[2] in files:
            raise ValueError("Invalid build checksum entry")
        path = root / match[2]
        if path.is_symlink() or not path.is_file() or digest(path) != match[1]:
            raise ValueError(f"Build checksum mismatch for {path}")
        files.add(match[2])
    if not files or files != {path.name for path in root.iterdir()} - {"SHA256SUMS"}:
        raise ValueError("Build manifest does not cover every file")
    return files


def gh(*args, **kwargs):
    return subprocess.run(["gh", *args], check=True, timeout=300, **kwargs)


def verify(path, workflow, sha, bundle):
    gh("attestation", "verify", str(path), "--repo", REPO, "--signer-workflow",
       f"{REPO}/.github/workflows/{workflow}", "--source-ref", SOURCE, "--source-digest", sha,
       "--signer-digest", sha, "--deny-self-hosted-runners", "--bundle", str(bundle),
       stdout=subprocess.DEVNULL)


def checked_run(run_id, workflow, sha):
    run = repo_api(f"actions/runs/{run_id}")
    if (run["path"] != f".github/workflows/{workflow}" or run["head_branch"] != "production"
            or run["head_sha"] != sha or run["conclusion"] != "success"
            or run["event"] not in {"push", "workflow_dispatch"}
            or run["head_repository"]["full_name"] != REPO):
        raise ValueError(f"{workflow} did not pass for the exact production commit")
    return run


def require_jobs(run_id, names):
    jobs = repo_api(f"actions/runs/{run_id}/jobs?per_page=100")["jobs"]
    passed = {job["name"] for job in jobs if job["conclusion"] == "success"}
    if not names <= passed:
        raise ValueError(f"Missing successful jobs: {sorted(names - passed)}")


def build_jobs():
    """CI job names whose success a release requires."""
    names = {"CI passed", "Vulnerability and workflow checks", "Attest preview artifacts"}
    for host, platform in PLATFORMS.items():
        if host.startswith("fedora-"):
            names.add(f"Fedora RPM packages ({platform.rsplit('_', 1)[1]})")
        else:
            names.add(f"Native tests ({host})")
    return names


def stable_jobs():
    """Every live acceptance job a stable release needs; require_jobs refuses a run where any is missing or failed."""
    desktops = [host for host in PLATFORMS if not host.startswith("fedora-")]
    return ({f"Native lifecycle ({host})" for host in PLATFORMS} | {f"Desktop click-through ({host})" for host in desktops}
            | {f"Recovery and upgrades ({host})" for host in ("macos-26", "macos-26-intel", "windows-2025", "windows-11-arm",
                                                              "fedora-45-amd64")}
            | {"Privilege and permissions", "Recovery and upgrades", "Shared restricted user",
               "Roles, audit and fleet operations", "Interactive CLI Manager"})


def evidence(version, build_id, codeql_id, acceptance_id, sha):
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("Invalid source commit")
    if repo_api("git/ref/heads/production")["object"]["sha"] != sha:
        raise ValueError("Production advanced. Rebuild and verify the new tip")
    checked_run(build_id, "ci.yml", sha)
    require_jobs(build_id, build_jobs())
    checked_run(codeql_id, "codeql.yml", sha)
    if channel(version) == "stable":
        if not acceptance_id:
            raise ValueError("Stable release requires an independently validated acceptance run")
        checked_run(acceptance_id, "stable-acceptance.yml", sha)
        require_jobs(acceptance_id, stable_jobs())
    elif acceptance_id:
        raise ValueError("The stable acceptance run applies only to stable releases")


def packages(platform, version):
    family, arch = platform.split("_")
    if family == "linux":
        return {f"ghrunner-{part}_{version}_{arch}.{ext}" for part in ("desktop", "cli") for ext in ("deb", "tar.gz")}
    if family.startswith("ubuntu"):
        return {f"ghrunner-{part}_{version}_{platform}.{ext}" for part in ("desktop", "cli") for ext in ("deb", "tar.gz")}
    if family.startswith("fedora"):
        return {f"ghrunner-{part}_{version}_{platform}.rpm" for part in ("desktop", "cli")}
    if family == "macos":
        return {f"ghrunner-desktop_{version}_{platform}.dmg", f"ghrunner-cli_{version}_{platform}.tar.gz"}
    archives = {f"ghrunner-portable_{version}_{platform}.zip", f"ghrunner-cli_{version}_{platform}.zip"}
    return archives | {f"ghrunner-desktop_{version}_{platform}.exe"}


def assemble(build, output, version, build_id, codeql_id, acceptance_id, sha):
    output.mkdir()
    bundle = build / "build-provenance" / "build-provenance.sigstore.json"
    if not bundle.is_file():
        raise ValueError("Build provenance bundle missing")
    records = []
    for host, platform in PLATFORMS.items():
        source = build / f"preview-binaries-{host}"
        names = checked_files(source)
        info = (source / "BUILDINFO.txt").read_text().splitlines()
        if info[:2] != [f"Commit {sha}", f"Version {version}"]:
            raise ValueError(f"Source or embedded release version mismatch for {platform}")
        installers = packages(platform, version)
        required = COMMON | installers
        if platform.startswith("windows"):
            required |= {"native-windows.cdx.json"}
        if platform.startswith("macos"):
            required |= {"native-sqlcipher.cdx.json"}
        if not required <= names:
            raise ValueError(f"Missing release artifacts for {platform}: {sorted(required - names)}")
        for name in sorted(required):
            path = source / name
            verify(path, "ci.yml", sha, bundle)
            label = name if name in installers else f"{platform}-{name}"
            shutil.copyfile(path, output / label)
            records.append({"name": label, "platform": platform, "size": path.stat().st_size,
                            "sha256": digest(path), "build_subject": name})
    shutil.copyfile(bundle, output / "build-provenance.sigstore.json")
    records.append({"name": "build-provenance.sigstore.json", "sha256": digest(bundle), "size": bundle.stat().st_size})
    manifest = {
        "schema": 1, "repository": REPO, "source_ref": SOURCE, "source_commit": sha,
        "tag": f"v{version}", "version": version, "channel": channel(version),
        "build_run": build_id, "codeql_run": codeql_id, "stable_acceptance_run": acceptance_id,
        "assets": sorted(records, key=lambda item: item["name"]),
    }
    (output / "release-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (output / "SHA256SUMS").write_text("".join(
        f"{digest(path)}  {path.name}\n" for path in sorted(output.iterdir())
    ))


def publish(output, version, sha):
    tag = f"v{version}"
    ref = repo_api(f"git/ref/tags/{tag}")["object"]
    if ref["type"] != "tag":
        raise ValueError("Expected a maintainer-created annotated tag")
    tagged = repo_api(f"git/tags/{ref['sha']}")["object"]
    if tagged["type"] != "commit" or tagged["sha"] != sha:
        raise ValueError("Tag points to a different commit")
    signed = output / "release-signatures.sigstore.json"
    for name in ("release-manifest.json", "SHA256SUMS", "manifest.cosign.bundle.json"):
        verify(output / name, "release.yml", sha, signed)
    expected = checked_files_for_publication(output, version, sha)
    preview = channel(version) == "preview"
    existing = json.loads(gh("release", "list", "--repo", REPO, "--limit", "100",
                             "--json", "tagName,isDraft", capture_output=True).stdout)
    if any(item["tagName"] == tag for item in existing):
        raise ValueError("Release version already exists. Preserve existing immutable releases and inspect any draft")
    options = ["--prerelease", "--latest=false"] if preview else ["--latest"]
    gh("release", "create", tag, "--repo", REPO, "--verify-tag", "--draft",
       "--title", f"GitHub Runner Manager {tag}", "--notes-file", "docs/release-notes.md" if preview else "docs/stable-release-notes.md", *options)
    files = [str(output / name) for name in sorted(expected)]
    for start in range(0, len(files), 12):
        gh("release", "upload", tag, "--repo", REPO, *files[start:start + 12])
    verify_uploaded(output, tag, expected)
    gh("release", "edit", tag, "--repo", REPO, "--draft=false", *options)
    published = repo_api(f"releases/tags/{tag}")
    if published["draft"] or not published["immutable"] or published["prerelease"] != preview:
        raise ValueError("Unexpected GitHub release publication settings")
    verify_uploaded(output, tag, expected)
    gh("release", "verify", tag, "--repo", REPO, stdout=subprocess.DEVNULL)


def checked_files_for_publication(output, version, sha):
    signed = output / "release-signatures.sigstore.json"
    manifest = json.loads((output / "release-manifest.json").read_text())
    if (manifest["repository"], manifest["tag"], manifest["source_commit"], manifest["channel"]) != (
        REPO, f"v{version}", sha, channel(version)
    ):
        raise ValueError("Signed release manifest does not match the selected release")
    expected = {"release-manifest.json", "SHA256SUMS", "manifest.cosign.bundle.json", signed.name}
    for entry in manifest["assets"]:
        name = entry["name"]
        if not re.fullmatch(r"[a-zA-Z0-9_.-]+", name) or name in expected | {".", ".."}:
            raise ValueError("Invalid or duplicate signed asset path")
        path = output / name
        if path.is_symlink() or not path.is_file() or path.stat().st_size != entry["size"] or digest(path) != entry["sha256"]:
            raise ValueError(f"Signed release digest mismatch: {name}")
        expected.add(name)
    if expected != {path.name for path in output.iterdir()}:
        raise ValueError("Release directory contains unsigned files")
    return expected


def verify_uploaded(output, tag, expected):
    with tempfile.TemporaryDirectory() as folder:
        gh("release", "download", tag, "--repo", REPO, "--pattern", "*", "--dir", folder)
        received = Path(folder)
        if {path.name for path in received.iterdir()} != expected:
            raise ValueError("GitHub Releases returned the wrong set of assets")
        for name in expected:
            if digest(output / name) != digest(received / name):
                raise ValueError(f"GitHub Releases digest differs for {name}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["check", "assemble", "publish"])
    parser.add_argument("version")
    parser.add_argument("--build-run", type=int)
    parser.add_argument("--codeql-run", type=int)
    parser.add_argument("--acceptance-run", type=int)
    args = parser.parse_args()
    channel(args.version)
    if args.mode == "check":
        if os.environ.get("GITHUB_REF") != SOURCE or os.environ.get("GITHUB_REPOSITORY") != REPO:
            raise ValueError("Versioned releases build only on production")
        return
    sha = os.environ["GITHUB_SHA"]
    evidence(args.version, args.build_run, args.codeql_run, args.acceptance_run, sha)
    if args.mode == "assemble":
        assemble(Path("native-build"), Path("release-assets"), args.version, args.build_run, args.codeql_run, args.acceptance_run, sha)
    else:
        publish(Path("release-assets"), args.version, sha)


if __name__ == "__main__":
    main()
