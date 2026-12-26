"""Check, collect and list what the Rust programs are built from.

rust_inventory.py notices FOLDER             check every licence and copy the texts
rust_inventory.py sbom PROGRAM FILE VERSION  write a CycloneDX list of one program's parts
"""

import json
from pathlib import Path
import re
import shutil
import subprocess
import sys

ALLOWED = {"0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "MIT", "MIT-0", "Unicode-3.0", "Unlicense", "Zlib"}
# Reviewed one by one; a new version with another licence is refused again.
REVIEWED = {
    # SQLite's blessing puts it in the public domain, the WTFPL part is a script that is not shipped.
    "sqlcipher-src": "MIT AND BSD-3-Clause AND blessing AND WTFPL",
    # Used unmodified; the notices say where its source is.
    "option-ext": "MPL-2.0",
}
PROGRAMS = {"ghrunner": ["ghrunner"], "ghrunner-desktop": ["ghrunner-desktop", "ghrunner-ui"]}
WASM = "wasm32-unknown-unknown"
TEXT = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.I)
CODE = {".rs", ".c", ".h", ".py", ".pl", ".pm", ".go", ".sh", ".toml", ".json"}


def allowed(expression):
    """Whether an SPDX expression can be met with the allowed licences alone."""
    tokens = re.findall(r"[()]|[\w.+-]+(?: WITH [\w.-]+)?", (expression or "").replace("/", " OR "))

    def either():
        met = both()
        while tokens and tokens[0] == "OR":
            tokens.pop(0)
            met |= both()
        return met

    def both():
        met = one()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            met &= one()
        return met

    def one():
        token = tokens.pop(0)
        if token != "(":
            return token in ALLOWED
        met = either()
        if tokens.pop(0) != ")":
            raise ValueError(expression)
        return met

    try:
        return either() and not tokens
    except (IndexError, ValueError):
        return False


def host():
    return re.search(r"^host: (\S+)$", subprocess.check_output(["rustc", "-vV"], text=True), re.M)[1]


def shipped(names):
    """The packages whose code ends up in these programs, by id."""
    found = {}
    for target, roots in ((host(), [n for n in names if n != "ghrunner-ui"]), (WASM, [n for n in names if n == "ghrunner-ui"])):
        if not roots:
            continue
        data = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target]))
        packages = {package["id"]: package for package in data["packages"]}
        nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
        todo = [package["id"] for package in packages.values() if package["name"] in roots and not package["source"]]
        if len(todo) != len(roots):
            raise SystemExit(f"Programs missing in the workspace: {roots}")
        while todo:
            key = todo.pop()
            if key in found:
                continue
            found[key] = packages[key]
            for dependency in nodes[key]["deps"]:
                kinds = {kind["kind"] for kind in dependency["dep_kinds"]}
                # Sources of C libraries come as build dependencies.
                if None in kinds or "build" in kinds and packages[dependency["pkg"]]["name"].endswith("-src"):
                    todo.append(dependency["pkg"])
    return sorted((package for package in found.values() if package["source"]), key=lambda package: (package["name"], package["version"]))


def refused(packages):
    return [f"{package['name']} {package['version']}: {package['license']}" for package in packages
            if not allowed(package["license"]) and REVIEWED.get(package["name"]) != package["license"]]


def link(package):
    return f"https://crates.io/crates/{package['name']}/{package['version']}"


def notices(output):
    packages = shipped(["ghrunner", "ghrunner-desktop", "ghrunner-ui"])
    if problems := refused(packages):
        raise SystemExit("Review these licences:\n" + "\n".join(problems))
    output.mkdir(parents=True)
    rows = ["name,version,license,source"]
    for package in packages:
        root = Path(package["manifest_path"]).parent
        target = output / f"{package['name']}-{package['version']}"
        texts = [path for path in sorted(root.rglob("*")) if path.is_file() and TEXT.match(path.name) and path.suffix.lower() not in CODE]
        for path in texts:
            copy = target / path.relative_to(root)
            copy.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, copy)
        if not any(path.parent == root for path in texts):
            # Its authors name the licence but ship no text; the texts are in the folder of the standard library.
            target.mkdir(exist_ok=True)
            authors = ", ".join(package["authors"]) or "its authors"
            (target / "LICENSE-NOTE.txt").write_text(
                f"{package['name']} {package['version']}, copyright {authors}\nLicense: {package['license']}\nSource: {link(package)}\n", encoding="utf-8")
        rows.append(f"{package['name']},{package['version']},{package['license'].replace(',', ' ')},{link(package)}")
    (output / "inventory.csv").write_text("\n".join(rows) + "\n", encoding="utf-8")
    documents = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()) / "share/doc"
    texts = [path for path in sorted(documents.rglob("*")) if path.is_file() and (TEXT.match(path.name) or path.parent.name == "licenses")]
    if not texts:
        raise SystemExit(f"The notices of the Rust standard library are not in {documents}")
    for path in texts:
        copy = output / "rust-standard-library" / path.relative_to(documents)
        copy.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, copy)


def sbom(program, output, version):
    parts = [{
        "type": "library", "bom-ref": f"pkg:cargo/{package['name']}@{package['version']}", "name": package["name"], "version": package["version"],
        "purl": f"pkg:cargo/{package['name']}@{package['version']}",
        "licenses": [{"expression": package["license"].replace(" / ", " OR ").replace("/", " OR ")}],
    } for package in shipped(PROGRAMS[program])]
    output.write_text(json.dumps({
        "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
        "metadata": {"component": {"type": "application", "name": program, "version": version}},
        "components": parts,
    }, indent=2) + "\n", encoding="utf-8")


def main():
    match sys.argv[1:]:
        case ["notices", folder]:
            notices(Path(folder))
        case ["sbom", program, file, version] if program in PROGRAMS:
            sbom(program, Path(file), version)
        case _:
            raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
