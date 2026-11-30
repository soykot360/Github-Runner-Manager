"""Report supported releases from official upstream sources without installing tools."""

import concurrent.futures
import json
from pathlib import Path
import re
from urllib.request import urlopen

from dependency_maintenance import VERSION, api


def upstream_json(url):
    with urlopen(url, timeout=20) as response:
        return json.load(response)


def release(repo):
    return api(f"repos/{repo}/releases/latest")["tag_name"]


def action_release(repo):
    tags = api(f"repos/{repo}/tags?per_page=100")
    stable = [(tuple(map(int, tag["name"][1:].split("."))), tag)
              for tag in tags if re.fullmatch("v" + VERSION, tag["name"])]
    _, tag = max(stable, key=lambda candidate: candidate[0])
    return f"{tag['name']} ({tag['commit']['sha']})"


def runner_images():
    releases = api("repos/actions/runner-images/releases?per_page=30")
    images = {}
    for item in releases:
        name = item["tag_name"].split("/", 1)[0]
        if not item["prerelease"] and "/" in item["tag_name"]:
            images.setdefault(name, item["tag_name"])
    return ", ".join(images.values())


def native_msys(name):
    response = upstream_json(f"https://packages.msys2.org/api/search?query={name}")
    for item in [response["results"]["exact"], *response["results"]["other"]]:
        if item.get("name") == "mingw-w64-" + name:
            return f"{item['version']} ({', '.join(item['repos'])})"
    raise ValueError(f"MSYS2 package missing for {name}")


def match(pattern, text):
    return re.search(pattern, text, re.M)[1]


def main():
    ci = Path(".github/workflows/ci.yml").read_text()
    module = Path("go.mod").read_text()
    toolchain = {
        "Go": (match(r"^go (\S+)", module), lambda: next(
            version["version"] for version in upstream_json("https://go.dev/dl/?mode=json") if version["stable"])),
        "Node.js LTS / npm": (match(r"NODE_VERSION: '([^']+)'", ci), lambda: next(
            f"{row['version']} / {row['npm']}" for row in upstream_json("https://nodejs.org/dist/index.json") if row["lts"])),
        "SQLCipher (macOS source)": (match(r"^version=(\S+)", Path("packaging/macos/build-sqlcipher.sh").read_text()),
                                    lambda: release("sqlcipher/sqlcipher")),
        "OpenSSL upstream": ("MSYS2 runtime", lambda: release("openssl/openssl")),
        "NSIS (MSYS2)": (match(r"x86_64-nsis ([^']+)'", Path("packaging/windows/build.ps1").read_text()), lambda: native_msys("nsis")),
        "SQLCipher (MSYS2)": (match(r"^version=(\S+)", Path("packaging/windows/install-sqlcipher.sh").read_text()),
                              lambda: native_msys("sqlcipher")),
        "pkgconf (Homebrew)": ("formula", lambda: upstream_json("https://formulae.brew.sh/api/formula/pkgconf.json")["versions"]["stable"]),
        "Runner images": ("matrix platform labels", runner_images),
        "Official runner": (match(r'Version\s*=\s*"([^"]+)"', Path("internal/runnerpkg/download.go").read_text()), lambda: release("actions/runner")),
    }
    for name, path, repo in (
        ("Gitleaks", "gitleaks/v8", "gitleaks/gitleaks"),
        ("actionlint", "cmd/actionlint", "rhysd/actionlint"),
        ("Go licenses", "go-licenses/v2", "google/go-licenses"),
        ("CycloneDX Go", "cmd/cyclonedx-gomod", "CycloneDX/cyclonedx-gomod"),
        ("govulncheck", "cmd/govulncheck", "golang/vuln"),
    ):
        provider = action_release if repo == "golang/vuln" else release
        toolchain[name] = (match(re.escape(path) + r"@(\S+)", ci),
                           lambda repo=repo, provider=provider: provider(repo))
    for file in sorted(Path(".github/workflows").glob("*.yml")):
        for repo, sha, version in re.findall(r"uses: ([\w/.-]+)@([0-9a-f]{40}) # (v[\d.]+)", file.read_text()):
            upstream = "/".join(repo.split("/")[:2])
            toolchain[upstream] = (f"{version} ({sha})", lambda repo=upstream: action_release(repo))
    print("| Component | Build selection | Stable upstream |\n| --- | --- | --- |")
    failed = False
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as workers:
        results = [(name, pin, workers.submit(check)) for name, (pin, check) in toolchain.items()]
        for name, pin, future in results:
            try:
                current = future.result()
            except Exception as error:
                failed = True
                current = "Unavailable (" + type(error).__name__ + ")"
            print(f"| {name} | {pin} | {current} |")
    if failed:
        raise SystemExit("An upstream check failed. See the report for details.")


if __name__ == "__main__":
    main()
