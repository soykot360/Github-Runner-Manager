"""Apply dependency policy to a GitHub-verified Dependabot pull request."""

import argparse
import base64
from dataclasses import dataclass
import json
import os
import re
import subprocess


REPO = "soykot360/Github-Runner-Manager"
BOT = {"id": 49699333, "login": "dependabot[bot]", "type": "Bot"}
WORKFLOWS = {"ci.yml", "codeql.yml"}
CI_FILES = {f".github/workflows/{name}" for name in WORKFLOWS}
ACTIONS = {"actions/checkout", "actions/setup-go", "actions/setup-node", "actions/upload-artifact",
           "actions/download-artifact", "actions/dependency-review-action"}
GO_REVIEW = (
    "github.com/sigstore/", "github.com/theupdateframework/", "github.com/in-toto/",
    "github.com/wailsapp/", "github.com/zalando/go-keyring", "github.com/danieljoos/wincred",
    "github.com/godbus/", "github.com/go-ole/", "github.com/ebitengine/purego", "github.com/gofrs/flock",
    "golang.org/x/crypto", "golang.org/x/sys", "golang.org/x/term",
)
NPM_REVIEW = ("@wailsio/", "@ibm/plex-")
NPM_FILES = {"desktop/ui/package.json", "desktop/ui/package-lock.json"}
NPM_SECTIONS = {"dependencies", "devDependencies", "optionalDependencies", "peerDependencies"}
NPM_LICENSES = {"0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "MIT", "OFL-1.1"}
VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
SHA = re.compile(r"[0-9a-f]{40}")
USE = re.compile(rf"(\s*(?:- )?uses: )(\S+)@([0-9a-f]{{40}}) # (v{VERSION})")
GO_REQUIRE = re.compile(r"^(\s*(?:require\s+)?)([\w./-]+)(\s+)(v[^\s]+)(\s*(?:// indirect)?)$")


@dataclass(frozen=True)
class Decision:
    reason: str = ""
    pins: tuple = ()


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


def npm_manifest(before, after):
    edited = set()
    if before.keys() != after.keys():
        raise ValueError("npm manifest fields changed")
    for key in before:
        if before[key] == after[key]:
            continue
        if key not in NPM_SECTIONS or before[key].keys() != after[key].keys():
            raise ValueError("npm manifest changes exceed existing dependency pins")
        for name, value in before[key].items():
            if value != after[key][name]:
                if name.startswith(NPM_REVIEW) or not compatible(value, after[key][name]):
                    raise ValueError("npm sensitive or incompatible update")
                edited.add(name)
    return edited


def npm_updates(files):
    edited = set()
    if "desktop/ui/package.json" in files:
        edited = npm_manifest(*(json.loads(data, object_pairs_hook=unique_fields)
                                for data in files["desktop/ui/package.json"]))
    old, new = (json.loads(data, object_pairs_hook=unique_fields)
                for data in files["desktop/ui/package-lock.json"])
    known = set()
    if {k: v for k, v in old.items() if k != "packages"} != {k: v for k, v in new.items() if k != "packages"}:
        raise ValueError("npm lockfile metadata changed")
    if old["packages"].keys() != new["packages"].keys():
        raise ValueError("npm dependency graph membership changed")
    roots = [lock["packages"][""] for lock in (old, new)]
    if npm_manifest(*roots) != edited:
        raise ValueError("npm manifest and lockfile disagree")
    for path, package in old["packages"].items():
        newer = new["packages"][path]
        if not path or package == newer:
            continue
        name = path.rsplit("node_modules/", 1)[-1]
        if name.startswith(NPM_REVIEW) or not compatible(package["version"], newer["version"]):
            raise ValueError("npm lock includes a sensitive or incompatible update")
        if package.get("license") not in NPM_LICENSES:
            raise ValueError("npm package license needs review")
        metadata = lambda item: {k: v for k, v in item.items() if k not in {"version", "resolved", "integrity"}}
        if metadata(package) != metadata(newer) or not newer.get("integrity", "").startswith("sha512-"):
            raise ValueError("npm package license, metadata, or integrity format changed")
        tarball = f"https://registry.npmjs.org/{name}/-/{name.split('/')[-1]}-{newer['version']}.tgz"
        if newer.get("resolved") != tarball:
            raise ValueError("npm updated tarball does not match the official registry")
        known.add(name)
    if not known or not edited.issubset(known):
        raise ValueError("npm lock does not include the manifest updates")


def go_updates(files):
    before, after = (data.splitlines() for data in files["go.mod"])
    changed = {}
    for old, new in zip(before, after, strict=True):
        if old == new:
            continue
        previous, candidate = GO_REQUIRE.fullmatch(old), GO_REQUIRE.fullmatch(new)
        if not previous or not candidate or previous.groups()[:3] != candidate.groups()[:3] or previous[5] != candidate[5]:
            raise ValueError("Go change exceeds existing module version pins")
        module = candidate[2]
        old_version, new_version = previous[4], candidate[4]
        if module.startswith(GO_REVIEW) or not compatible(old_version[1:], new_version[1:]):
            raise ValueError("Go sensitive or incompatible update")
        changed[module] = (old_version, new_version)
    if not changed:
        raise ValueError("Go update contains no supported version change")
    old, new = ({tuple(line.split()[:2]): line.split()[2] for line in text.splitlines()}
                for text in files["go.sum"])
    for key, digest in new.items():
        if key in old and old[key] != digest:
            raise ValueError("Go existing module checksum changed")
        module, version = key
        if key not in old and (module not in changed or changed[module][1] != version.removesuffix("/go.mod")):
            raise ValueError("Go new transitive checksum requires review")
    for key in old.keys() - new.keys():
        module, version = key
        if module not in changed or changed[module][0] != version.removesuffix("/go.mod"):
            raise ValueError("Go transitive checksum removal requires review")
    if any((module, versions[1]) not in new for module, versions in changed.items()):
        raise ValueError("Go updated module checksum missing")


def action_updates(files):
    pins = set()
    for original, updated in files.values():
        for old, new in zip(original.splitlines(), updated.splitlines(), strict=True):
            if old == new:
                continue
            before, after = USE.fullmatch(old), USE.fullmatch(new)
            if not before or not after or before.groups()[:2] != after.groups()[:2]:
                raise ValueError("workflow changes exceed an existing pinned action reference")
            action, sha, version = after.groups()[1:]
            if action not in ACTIONS or not compatible(before[4][1:], version[1:]) or before[3] == sha:
                raise ValueError("action or version requires maintainer review")
            pins.add((action, version, sha))
    if not pins:
        raise ValueError("no verifiable action change")
    return tuple(sorted(pins))


def assess(files):
    try:
        if "desktop/ui/package-lock.json" in files and files.keys() <= NPM_FILES:
            npm_updates(files)
        elif files.keys() == {"go.mod", "go.sum"}:
            go_updates(files)
        elif files and files.keys() <= CI_FILES:
            return Decision(pins=action_updates(files))
        else:
            return Decision("unexpected or mixed files")
    except (AttributeError, TypeError, IndexError, KeyError, json.JSONDecodeError):
        return Decision("invalid dependency data")
    except ValueError as error:
        return Decision(str(error))
    return Decision()


def bot_pull(pull):
    base, head, author = pull["base"], pull["head"], pull["user"]
    return (pull["state"] == "open" and not pull["draft"] and all(author.get(key) == value for key, value in BOT.items())
            and base["ref"] == "production" and base["repo"]["full_name"] == REPO
            and head["ref"].startswith("dependabot/") and (head["repo"] or {}).get("full_name") == REPO)


def checks_pass(checks):
    return {"CI passed", "CodeQL"} <= {item["name"] for item in checks} and all(
        item["state"] == "SUCCESS" for item in checks
    )


def api(path, *args):
    output = subprocess.check_output(["gh", "api", path, *args], timeout=45)
    return json.loads(output) if output else None


def repo_api(path, *args):
    return api(f"repos/{REPO}/{path}", *args)


def base_tip():
    return repo_api("git/ref/heads/production")["object"]["sha"]


def latest_runs(sha):
    runs = {}
    for workflow in sorted(WORKFLOWS):
        result = repo_api(f"actions/workflows/{workflow}/runs?branch=production&head_sha={sha}&per_page=30")
        runs[workflow] = [run for run in result["workflow_runs"] if run["head_sha"] == sha
                          and run["event"] in {"push", "workflow_dispatch", "schedule"}]
    return runs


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
    if contents.get("type") != "file" or contents.get("encoding") != "base64" or contents["size"] > 1_000_000:
        raise ValueError("unexpected dependency file")
    return base64.b64decode(contents["content"]).decode()


def review(number, base, dry_run):
    pull = repo_api(f"pulls/{number}")
    if not bot_pull(pull):
        return "not a same-repository Dependabot pull request targeting production"
    if pull["mergeable_state"] != "clean" or pull["base"]["sha"] != base:
        return "waiting for a clean, up-to-date pull request"
    head = pull["head"]["sha"]
    if not SHA.fullmatch(head) or pull["commits"] != 1:
        return "expected a single, verified Dependabot commit"
    commit = repo_api(f"commits/{head}")
    if (not commit["commit"]["verification"]["verified"] or (commit["author"] or {}).get("id") != BOT["id"]
            or (commit["committer"] or {}).get("id") != 19864447
            or [parent["sha"] for parent in commit["parents"]] != [base]):
        return "head commit identity or ancestry needs review"
    allowed = CI_FILES | NPM_FILES | {"go.mod", "go.sum"}
    if pull["changed_files"] > len(allowed):
        return "change exceeds the dependency file allowlist"
    changed = repo_api(f"pulls/{number}/files?per_page=100")
    if len(changed) != pull["changed_files"] or any(
        item["filename"] not in allowed or item["status"] != "modified" for item in changed
    ):
        return "unexpected files or change type"
    tree_sha = commit["commit"]["tree"]["sha"]
    tree = repo_api(f"git/trees/{tree_sha}?recursive=1")
    regular_files = {entry["path"] for entry in tree["tree"] if entry["type"] == "blob" and entry["mode"] == "100644"}
    if tree["truncated"] or not {item["filename"] for item in changed} <= regular_files:
        return "dependency changes must be ordinary non-executable files"
    decision = assess({item["filename"]: (read_blob(item["filename"], base), read_blob(item["filename"], head))
                       for item in changed})
    if decision.reason:
        return decision.reason
    for action, version, sha in decision.pins:
        release = api(f"repos/{action}/releases/tags/{version}")
        if release["draft"] or release["prerelease"] or api(f"repos/{action}/commits/{version}")["sha"] != sha:
            return "action pin does not match an official stable release"
    check_query = subprocess.run(["gh", "pr", "checks", str(number), "--repo", REPO, "--required",
                                  "--json", "name,state"], capture_output=True, timeout=45)
    if check_query.returncode != 0 or not checks_pass(json.loads(check_query.stdout)):
        return "required CI or CodeQL results are incomplete or unsuccessful"
    for workflow in sorted(WORKFLOWS):
        runs = repo_api(f"actions/workflows/{workflow}/runs?event=pull_request&head_sha={head}&per_page=30")
        matching = [run for run in runs["workflow_runs"] if run["head_sha"] == head
                    and run["head_branch"] == pull["head"]["ref"] and run["event"] == "pull_request"]
        if not matching or matching[0]["conclusion"] != "success":
            return "the exact pull-request validation run is incomplete or unsuccessful"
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
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--apply", action="store_true", help="merge an eligible verified pull request")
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
        if result is None:
            break
        print(f"#{number}: {result}")


if __name__ == "__main__":
    main()
