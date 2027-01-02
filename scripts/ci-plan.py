#!/usr/bin/env python3
"""What a pull request has to check, from the files it changes. In doubt, everything.

  ci-plan.py [BASE]        GitHub job outputs (quality, images, skip_dirs, reason) on stdout, for $GITHUB_OUTPUT.
                           BASE: the commit to compare with; none (a push, a schedule, by hand) = everything
  ci-plan.py graph         projects of this repository and which of them use which (JSON)
  ci-plan.py boundaries    the "boundaries" of .project-setup.json, and circles between projects; exit 1 on a violation

Security and code scanning are not planned: they always run. A change to CI, the checks, the kit's answers or a file that
belongs to no single project runs everything. Documentation (Markdown in the root, docs/ and .github/, README and the like)
runs neither tests nor image builds. A project that changes takes along every project that refers to it: by a relative
path in any of its files, or by its package name in a manifest. skip_dirs lists only folders certain not to be affected.
"""
import json
import os
import re
import subprocess
import sys

MARKERS = re.compile(r"^(package\.json|package-lock\.json|pnpm-lock\.yaml|yarn\.lock|bun\.lock|deno\.jsonc?|composer\.(json|lock)|phpunit\.xml|go\.mod|Cargo\.(toml|lock)|pyproject\.toml|requirements.*\.txt|Pipfile|pom\.xml|"
                     r"build\.gradle(\.kts)?|.*\.(cs|fs|vb)proj|pubspec\.yaml|Package\.swift|Gemfile|Chart\.yaml|kustomization\.ya?ml|.*\.(tf|tofu)|(.*\.)?Dockerfile(\..*)?|Containerfile|mkdocs\.yml|conf\.py)$")
MANIFEST = re.compile(r"^(package\.json|composer\.json|go\.mod|Cargo\.toml|pyproject\.toml|requirements.*\.txt|pubspec\.yaml|pom\.xml|build\.gradle(\.kts)?|.*\.(cs|fs|vb)proj|Gemfile|Chart\.yaml)$")
VENDORED = re.compile(r"(^|/)(node_modules|vendor|dist|build|public/build|\.next|target|graphify-out)/")
# These decide what runs, or how: no shortcut
ALL = re.compile(r"^(\.github/(workflows|actions|scripts|rulesets)/|\.github/(actionlint\.yaml|security-exceptions\.json|license-policy\.json)|\.githooks/|(\.github/)?scripts/(local-ci\.sh|ci-plan\.py|ci-dind\.sh|get-tool\.sh|tool-versions\.env|[\w-]+-check\.(sh|py)|security-exceptions\.py|licenses\.py)|"
                 r"\.project-setup\.json$|\.local-ci-exclude$|\.gitmodules$|\.gitattributes$)")
DOC = re.compile(r"(?i)^((docs?/|\.github/)(.*/)?[^/]+\.(md|rst|adoc|txt|png|jpe?g|gif|svg|webp)|[^/]+\.(md|rst|adoc)|(readme|changelog|contributing|authors|license|licence|notice)(\.txt)?|(.*/)?(readme|changelog|contributing|code_of_conduct|support|security|authors|license|licence|notice)\.(md|rst|adoc)|\.github/(issue_template|pull_request_template)[^/]*(/.*)?)$")
# Build tools that link folders by names or rules of their own, which this doesn't read
OWN_LINKS = re.compile(r"(^|/)(pom\.xml|(settings|build)\.gradle(\.kts)?|BUILD(\.bazel)?|WORKSPACE(\.bazel)?|MODULE\.bazel|CMakeLists\.txt|meson\.build|pants\.toml|[^/]+\.slnx?|Directory\.Build\.(props|targets))$")
SAFE = re.compile(r"[\w./@+ -]{1,200}")


def git(*a, fine=(0,)):
    p = subprocess.run(["git", *a], capture_output=True)
    if p.returncode not in fine:
        raise RuntimeError(p.stderr.decode(errors="replace").strip()[-200:])
    return p.stdout.decode(errors="surrogateescape")


def read(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read(1_000_000)
    except OSError:
        return ""


def parent(path):
    return os.path.dirname(path) or "."


def inside(path, folder):
    return folder == "." or path == folder or path.startswith(folder + "/")


def loose(name):
    return "[-_.]+".join(re.escape(p) for p in name.split("-"))


class Projects:
    def __init__(self):
        self.files = [f for f in git("ls-files", "-z").split("\0") if f and not VENDORED.search(f)]
        self.dirs = {parent(f) for f in self.files if MARKERS.match(os.path.basename(f))}
        self.wide = set()   # refer to a whole folder above them
        self.sure = {d: set() for d in self.dirs}   # without names that may just be words: for rules that refuse something
        self.uses = self._uses()

    def of(self, path):
        """The innermost project a file belongs to, or None."""
        d = parent(path)
        while True:
            if d in self.dirs:
                return d
            if d == ".":
                return None
            d = parent(d)

    def names(self):
        """package name → its project"""
        out = {}
        for f in self.files:
            b, t = os.path.basename(f), None
            if b in ("package.json", "composer.json"):
                try:
                    t = json.loads(read(f)).get("name")
                except (ValueError, AttributeError):
                    pass
            elif b == "go.mod":
                t = (re.search(r"(?m)^module\s+(\S+)", read(f)) or [None, None])[1]
            elif b in ("Cargo.toml", "pyproject.toml"):
                t = (re.search(r'(?ms)^\[(?:package|project|tool\.poetry)\][^\[]*?^name\s*=\s*["\']([^"\']+)', read(f)) or [None, None])[1]
            elif b == "pubspec.yaml":
                t = (re.search(r"(?m)^name:\s*(\S+)", read(f)) or [None, None])[1]
            if isinstance(t, str) and len(t) > 1:
                out.setdefault(t, []).append(parent(f))
        return out

    def _uses(self):
        uses = {d: set() for d in self.dirs}
        # any "../x" in any tracked text file: imports, Cargo paths, go replace, file: and path repositories, project references, COPY.
        # A path that only begins before it ("./a/../x", "$DIR/../x") is read both ways. Alone, ".." means all that is up there.
        hits = git("grep", "-zIoE", r"[A-Za-z0-9_./\\@-]*\.\.[/\\][A-Za-z0-9_./\\@-]*", "--", ".", fine=(0, 1))   # 1: no match at all
        hits += git("grep", "-zIoE", r"(^|[^.A-Za-z0-9_/\\])\.\.($|[^.A-Za-z0-9_/\\])", "--", ".", fine=(0, 1))
        for line in hits.split("\n"):
            f, _, ref = line.partition("\0")
            if not ref or VENDORED.search(f):
                continue
            mine, ref = self.of(f), ref.replace("\\", "/").strip() if "/" in ref or "\\" in ref else ".."
            for r in {ref.lstrip("/"), ref[ref.index(".."):]}:
                target = os.path.normpath(os.path.join(os.path.dirname(f), r))
                if target.startswith("..") or not mine:
                    continue
                theirs = target if target in self.dirs else self.of(f"{target}/x")
                if mine != "." and inside(mine, target) and mine != target and not DOC.match(f):
                    self.wide.add(mine)
                elif theirs and mine != theirs and not inside(mine, theirs):
                    uses[mine].add(theirs)
                    if not DOC.match(f):
                        self.sure[mine].add(theirs)
        # An image built from the repository root (local-ci.sh, images) can hold any file of it
        self.wide |= {parent(f) for f in self.files if parent(f) in self.dirs and "Dockerfile" in os.path.basename(f) and "Build context: the repository root" in read(f)}
        known: dict[str, list] = {}   # Python, for one, takes my_lib and my-lib for the same
        for name, where in self.names().items():
            known.setdefault(re.sub(r"[-_.]+", "-", name).lower(), []).extend(where)
        for f in self.files:
            if MANIFEST.match(os.path.basename(f)) and (mine := self.of(f)):
                text = read(f)
                for name, where in known.items():
                    if any(w != mine for w in where) and re.search(rf"(?<![\w@./-]){loose(name)}(?![\w-])", text, re.I):
                        uses[mine] |= {w for w in where if w != mine}
                        n = loose(name)
                        if re.search(rf"""(?m)["']{n}["'\[ <>=!~@;]|^\s*(?:require\s+)?{n}\s*(?:[=:<>!~\[@;]|v\d|$)""", text):
                            self.sure[mine] |= {w for w in where if w != mine}
        return uses

    def affected(self, changed):
        """Every project a change in these files can reach; None = all of them."""
        if any(OWN_LINKS.search(f) for f in self.files):
            return None
        hit = set(self.wide)
        for f in changed:
            p = self.of(f)
            if p is None or p == ".":
                return None
            hit |= {p} | {d for d in self.dirs if inside(d, p)}   # a project's own files may configure what is below it
        while True:
            more = {d for d, u in self.uses.items() if u & hit} | {d for d in self.dirs if any(inside(h, d) for h in hit)}
            if more <= hit:
                return hit
            hit |= more


def is_doc(path, projects):
    """Documentation, unless it is the source of a site or package of its own (docs/ with a manifest)."""
    if not DOC.match(path) or os.path.basename(path).lower() in ("requirements.txt", "robots.txt"):
        return False
    p = projects.of(path)
    return p in (None, ".") or bool(re.match(r"(?i)(readme|changelog|contributing|code_of_conduct|support|security|authors|licen[cs]e|notice)\b", os.path.basename(path)))


def plan(base):
    try:
        images = str(any(re.match(r"^Dockerfile(\..*)?$", os.path.basename(f)) for f in git("ls-files", "-z").split("\0"))).lower()
    except (RuntimeError, OSError):
        images = "true"
    every = {"quality": "true", "images": images, "skip_dirs": [], "reason": ""}   # no Dockerfile: no job for nothing
    if not base:
        return {**every, "reason": "not a pull request: everything"}
    try:
        base = git("rev-parse", "--verify", "--quiet", f"{base}^{{commit}}").strip()
        # -M off: both names of a renamed file count
        changed = [f for f in git("diff", "--name-only", "--no-renames", "-z", base, "HEAD").split("\0") if f]
        projects = Projects()
    except (RuntimeError, OSError) as e:
        return {**every, "reason": f"changes unknown ({e}): everything"}
    if not changed:
        return {**every, "reason": "no change found: everything"}
    for f in changed:
        if ALL.match(f):
            return {**every, "reason": f"{f if SAFE.fullmatch(f) else 'CI'} decides what runs: everything"}
    code = [f for f in changed if not is_doc(f, projects)]
    if not code:
        return {"quality": "false", "images": "false", "skip_dirs": [], "reason": f"{len(changed)} documentation file(s): no tests, no image builds"}
    hit = projects.affected(code)
    docker = {parent(f) for f in projects.files if re.match(r"^Dockerfile(\..*)?$", os.path.basename(f))}
    if hit is None:
        return {**every, "images": str(bool(docker)).lower(), "reason": "a file that concerns every project changed, or a build tool links them its own way: everything"}
    return {"quality": "true", "images": str(bool(docker & hit)).lower(), "skip_dirs": sorted(d for d in projects.dirs - hit if SAFE.fullmatch(d)),
            "reason": f"{len(hit)} of {len(projects.dirs)} project(s) affected"}


def circles(uses):
    """Groups of projects that depend on each other in a circle."""
    def reach(d):
        seen, todo = set(), [d]
        while todo:
            for n in uses.get(todo.pop(), ()):
                if n not in seen:
                    seen.add(n)
                    todo.append(n)
        return seen
    far = {d: reach(d) for d in uses}
    groups = {frozenset({d} | {x for x in far[d] if d in far.get(x, ())}) for d in uses if d in far[d]}
    return sorted(sorted(g) for g in groups)


def boundaries():
    try:
        with open(".project-setup.json", encoding="utf-8") as f:
            rules = json.load(f).get("boundaries", [])
    except FileNotFoundError:
        rules = []
    p, bad = Projects(), 0
    for r in rules:
        for d, used in sorted(p.sure.items()):
            for u in sorted(used):
                if inside(d, r["from"]) and inside(u, r["not"]):
                    print(f"✗ {d} uses {u}, against the rule \"{r['from']}\" not \"{r['not']}\"{': ' + r['why'] if r.get('why') else ''}")
                    bad = 1
    for g in circles(p.sure):
        print(f"! projects that use each other in a circle: {', '.join(g)} (reported, not refused)")
    for name, where in sorted(p.names().items()):
        if len(set(where)) > 1:
            print(f"! {len(set(where))} projects are called {name}: {', '.join(sorted(set(where)))}")
    if not bad:
        print(f"{len(rules)} boundary rule(s), {len(p.dirs)} project(s): none broken")
    return bad


def main():
    if sys.argv[1:] == ["graph"]:
        print(json.dumps({d: sorted(u) for d, u in sorted(Projects().uses.items())}, indent=2))
    elif sys.argv[1:] == ["boundaries"]:
        return boundaries()
    else:
        r = plan(sys.argv[1] if len(sys.argv) > 1 else "")
        print(f"quality={r['quality']}\nimages={r['images']}\nskip_dirs={json.dumps(r['skip_dirs'])}\nreason={re.sub(r'[^ -~]', ' ', r['reason'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
