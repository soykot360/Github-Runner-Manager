#!/usr/bin/env python3
"""What a change breaks for others: published API descriptions, and database migrations. Reads files, runs nothing of them.

  contracts.py api BASE          OpenAPI (oasdiff), Protocol Buffers (buf), GraphQL schemas, against commit BASE
  contracts.py migrations BASE   migrations added or edited since BASE

Exit 1 on a breaking change or a destructive migration that is not approved. An approval is an entry of
.github/security-exceptions.json: scanner "api" or "migration", the id shown, scope = the file.
Only descriptions that exist are checked; none is written or changed. Not covered: AsyncAPI, code without a description.
Approved in its own words: "API-unchecked" is a description this could not compare safely.
Static rules know common mistakes, not your data: no finding does not mean no downtime or no data loss.
"""
import datetime
import importlib.util
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
VENDORED = re.compile(r"(^|/)(node_modules|vendor|dist|build|\.next|target|graphify-out)/")
sys.dont_write_bytecode = True


def git(*a, fine=(0,)):
    p = subprocess.run(["git", *a], capture_output=True)
    if p.returncode not in fine:
        sys.exit(f"✗ git {a[0]}: {p.stderr.decode(errors='replace').strip()[-200:]}")
    return p.stdout.decode(errors="surrogateescape")


def show(text):
    return re.sub(r"[^ -~]", "?", text)[:400]


def at(commit, path):
    return git("show", f"{commit}:{path}", fine=(0, 128))


def files(commit, *patterns):
    return [f for f in git("ls-tree", "-r", "-z", "--name-only", commit).split("\0") if f and not VENDORED.search(f) and re.search("|".join(patterns), f)]


def export(commit, folder, into, only=""):
    """The commit's files below folder (those matching only), without links."""
    os.makedirs(into)
    data = subprocess.run(["git", "archive", "--format=tar", commit, *([folder] if folder != "." else [])], capture_output=True, check=True).stdout
    with tempfile.TemporaryFile() as f:
        f.write(data)
        f.seek(0)
        with tarfile.open(fileobj=f) as tar:
            for m in tar:
                if m.isreg() and m.size < 20_000_000 and re.search(only, m.name) and not m.name.startswith("/") and ".." not in m.name.split("/"):
                    path = os.path.join(into, m.name)
                    os.makedirs(os.path.dirname(path), exist_ok=True)
                    with open(path, "wb") as out:
                        out.write(tar.extractfile(m).read())


def tool(name):
    p = subprocess.run([f"{HERE}/get-tool.sh", name], capture_output=True, text=True)
    if p.returncode:
        sys.exit(f"✗ {name} is needed for this check: {p.stderr.strip()[-200:]}")
    return p.stdout.strip()


def call(cmd, cwd):
    """No configuration of the machine or the repository, no credentials."""
    env = {"PATH": os.environ["PATH"], "HOME": cwd, "TMPDIR": cwd, "OASDIFF_CONFIG": "", "BUF_CACHE_DIR": cwd, "NO_COLOR": "1"}
    return subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, errors="replace", timeout=300)


def reach(root, start):
    """The files start refers to, also indirectly; None when a reference leads elsewhere or can't be read for sure."""
    seen, todo = set(), [start]
    while todo:
        f = todo.pop()
        if f in seen:
            continue
        seen.add(f)
        try:
            with open(f"{root}/{f}", encoding="utf-8") as fh:
                text = fh.read()
        except (OSError, ValueError):
            return None
        refs = re.findall(r"""\$ref["']?\s*:\s*["']?([^\s"'},]*)""", text)
        # Written any other way (escaped, as an alias, by a YAML tag) a reference could hide from the line above
        if len(refs) != len(re.findall(r"\$\s*ref\b", text)) or re.search(r"(?i)\\(u0*(24|72|65|66)|x(24|72|65|66)|\r?\n)|\0|!!|\$dynamicRef|externalValue", text):
            return None
        for r in refs:
            path = r.split("#")[0]
            if not path:
                continue
            target = os.path.normpath(os.path.join(os.path.dirname(f), path))
            if not re.fullmatch(r"[\w./-]+", path) or path.startswith("/") or target.startswith("..") or not re.search(r"\.(ya?ml|json)$", target):
                return None
            todo.append(target)
    return seen


def openapi(base):
    """(id, file, text); a text with id None is a note."""
    is_spec = re.compile(r"""^\s*\{?\s*["']?(openapi|swagger)["']?\s*:""", re.M)
    for f in files(base, r"\.(ya?ml|json)$"):
        if not is_spec.search(at(base, f)[:4000]):
            continue
        if not at("HEAD", f):
            yield ("API-removed", f, "the API description is gone")
            continue
        with tempfile.TemporaryDirectory() as t:
            export(base, ".", f"{t}/a", r"\.(ya?ml|json)$")
            export("HEAD", ".", f"{t}/b", r"\.(ya?ml|json)$")
            os.mkdir(f"{t}/cwd")
            old, new = reach(f"{t}/a", f), reach(f"{t}/b", f)
            paths = {f} | (old or set()) | (new or set())
            if not git("diff", "--name-only", base, "HEAD", "--", *paths).strip():
                continue
            if old is None or new is None:   # also: never let it fetch or open what a description names
                yield ("API-unchecked", f, "it refers to something outside the repository, or in an unusual way")
                continue
            p = call([tool("oasdiff"), "breaking", f"{t}/a/{f}", f"{t}/b/{f}", "--format", "json", f"--allow-external-refs={'true' if len(old | new) > 1 else 'false'}"], f"{t}/cwd")
        try:
            rows = json.loads(p.stdout or "[]") or []
            assert p.returncode == 0 and isinstance(rows, list)
        except (ValueError, AssertionError):
            yield ("API-unreadable", f, f"oasdiff could not compare it: {(p.stderr or p.stdout).strip()[-200:]}")
            continue
        for r in rows:
            yield (f"API-{r.get('id')}" if r.get("level") == 3 else None, f, f"{r.get('operation', '')} {r.get('path', '')}: {r.get('text', '')}")


def protobuf(base):
    protos = files(base, r"\.proto$")
    if not protos or not git("diff", "--name-only", base, "HEAD", "--", "*.proto").strip():
        return
    with tempfile.TemporaryDirectory() as t:
        export(base, ".", f"{t}/a")
        export("HEAD", ".", f"{t}/b")
        roots = sorted({os.path.dirname(f) or "." for f in files(base, r"(^|/)buf(\.work)?\.yaml$") if os.path.exists(f"{t}/b/{f}")})
        if not roots:
            roots = [os.path.commonpath([os.path.dirname(f) or "." for f in protos]) or "."] if not any("/" not in f for f in protos) else ["."]
        for r in roots:
            if not os.path.isdir(f"{t}/b/{r}"):
                yield ("API-removed", r, "the Protocol Buffers are gone")
                continue
            p = call([tool("buf"), "breaking", f"{t}/b/{r}", "--against", f"{t}/a/{r}", "--error-format", "json", "--disable-symlinks"], t)
            if p.returncode not in (0, 100):
                yield ("API-unchecked", r, f"buf could not read it (a buf.yaml names the import root): {(p.stderr or p.stdout).strip()[-160:]}")
                continue
            for line in p.stdout.splitlines():
                try:
                    m = json.loads(line)
                except ValueError:
                    continue
                yield (f"API-{m.get('type')}", os.path.relpath(m["path"], f"{t}/b") if m.get("path", "").startswith(t) else m.get("path") or r, m.get("message", ""))


def schema(commit):
    """GraphQL: type → (kind, {member: (type, {argument: type})}, file)"""
    out = {}
    for f in files(commit, r"\.(graphqls?|gql)$"):
        text = re.sub(r'"""(?:.|\n)*?"""|"(?:\\.|[^"\\\n])*"|#[^\n]*', " ", at(commit, f))
        while (flat := re.sub(r"([=:,\[(]\s*)\{[^{}]*\}", r"\g<1>0", text)) != text:   # objects as default values
            text = flat
        for kind, name, body in re.findall(r"\b(type|interface|input|enum)\s+(\w+)[^{}]*\{([^{}]*)\}", text):
            members = out.setdefault(name, (kind, {}, f))[1]
            if kind == "enum":
                members.update({v: ("", {}) for v in re.findall(r"(?<!@)\b[A-Za-z_]\w*\b", re.sub(r"@\w+(\([^)]*\))?", "", body))})
            else:
                for m, args, t, default in re.findall(r"(\w+)\s*(?:\(([^)]*)\))?\s*:\s*([\w\[\]!]+)\s*(=)?", body):
                    members[m] = (t + ("=" if default else ""), {a: v + ("=" if d else "") for a, v, d in re.findall(r"(\w+)\s*:\s*([\w\[\]!]+)\s*(=)?", args)})
        for name, body in re.findall(r"\bunion\s+(\w+)[^=]*=\s*([\w\s|]+?)(?=\n\s*\n|\n\s*\w+\s+\w+\s*[{=@(]|\Z)", text):
            out.setdefault(name, ("union", {}, f))[1].update({v: ("", {}) for v in re.findall(r"\w+", body)})
    return out


def graphql(base):
    if not git("diff", "--name-only", base, "HEAD", "--", "*.graphql", "*.graphqls", "*.gql").strip():
        return
    old, new = schema(base), schema("HEAD")
    for name, (kind, members, f) in old.items():
        if name not in new:
            yield ("API-graphql-type-removed", f, name)
            continue
        now = new[name][1]
        for m, (t, args) in members.items():
            if m not in now:
                yield ("API-graphql-member-removed", f, f"{name}.{m}")
                continue
            t2, args2 = now[m]
            softer = t2.rstrip("!=") == t.rstrip("!=") and (t2.count("!") <= t.count("!") if kind == "input" else t2.count("!") >= t.count("!"))
            if t2 != t and not softer:
                yield ("API-graphql-type-changed", f, f"{name}.{m}: {t} -> {t2}")
            for a, v in args.items():
                if a not in args2:
                    yield ("API-graphql-argument-removed", f, f"{name}.{m}({a})")
                elif args2[a].rstrip("!=") != v.rstrip("!=") or args2[a].count("!") > v.count("!"):
                    yield ("API-graphql-type-changed", f, f"{name}.{m}({a}): {v} -> {args2[a]}")
            for a, v in args2.items():
                if a not in args and v.endswith("!"):
                    yield ("API-graphql-required-added", f, f"{name}.{m}({a})")
        for m, (t, _) in now.items():
            if kind == "input" and m not in members and t.endswith("!"):
                yield ("API-graphql-required-added", f, f"{name}.{m}")


MIGRATION = (r"(^|/)(migrations?|migrate|drizzle|flyway|changelogs?|versions)/(.*/)?[^/]+\.(sql|php|py|rb|js|ts|cjs|mjs|cs|go)$", r"(^|/)V\d[\w.]*__[^/]+\.sql$")
NOT_ONE = re.compile(r"(^|/)(__init__\.py|env\.py|schema\.(rb|sql)|.*\.(test|spec)\.\w+|test_[^/]*|.*_test\.\w+|.*\.d\.ts|.*\.Designer\.cs|.*ModelSnapshot\.cs)$|(^|/)(tests?|__tests__)/")
DOWN_FILE = re.compile(r"(?i)(\.down\.sql|(^|/)(down|undo)\.sql|(^|/)U\d[\w.]*__[^/]*\.sql)$")
# Where the way back begins: from there on, dropping things is what it is for
DOWN = re.compile(r"(?im)^.*(function\s+down\s*\(|def\s+down(grade)?\b|exports\.down\b|\b(async\s+)?down\s*[(:]\s*(async\b|function\b|\(|queryInterface|knex|query)|void\s+Down\s*\(|--\s*\+goose\s+down|--\s*migrate:down|--\s*\+migrate\s+down|--\s*//@undo).*$")
UP = re.compile(r"(?im)^.*(function\s+up\s*\(|def\s+up(grade)?\b|exports\.up\b|void\s+Up\s*\(|--\s*\+goose\s+up|--\s*migrate:up|--\s*\+migrate\s+up).*$")
RULES = [
    ("MIG-drop-table", True, r"\bdrop\s+(table|schema|database)\b|Schema::(drop|dropIfExists|dropAllTables)\s*\(|\bdrop_table\b|\bDeleteModel\s*\(|\.dropTable(IfExists)?\s*\("),
    ("MIG-drop-column", True, r"\bdrop\s+column\b|\balter\s+table\s+[^;]*?\bdrop\s+(?!constraint|index|default|not\b|foreign|primary|key|check|partition|expression|identity)[\"`\[\w]|->dropColumn\s*\(|->dropSoftDeletes|->dropTimestamps|\bremove_columns?\b|\bRemoveField\s*\(|\bop\.drop_column|\.dropColumns?\s*\(|\.removeColumn\s*\("),
    ("MIG-empty-table", True, r"\btruncate\s+(table\s+)?[\"`\[\w]|->truncate\s*\(|\bdelete\s+from\s+[\"`\[\]\w.]+\s*(;|$|['\"])"),
    ("MIG-rename", True, r"\brename\s+(column|table|to)\b|->renameColumn\s*\(|Schema::rename\s*\(|\brename_(column|table)\b|\bRename(Field|Model)\s*\(|new_column_name\s*=|\.rename(Table|Column)\s*\("),
    ("MIG-required-column", True, r"\badd\s+(column\s+)?(if\s+not\s+exists\s+)?[\"`\[\]\w]+\s+[^,;]*\bnot\s+null\b(?![^,;]*\bdefault\b)(?<!default)"),
    ("MIG-type-change", False, r"\balter\s+column\s+\S+\s+(set\s+data\s+)?type\b|\bmodify\s+column\b|->change\s*\(\s*\)|\bchange_column\b(?!_default|_null)|\bAlterField\s*\(|\bop\.alter_column\([^)]*type_=|\.changeColumn\s*\("),
    ("MIG-index-lock", False, r"\bcreate\s+(unique\s+)?index\s+(?!concurrently)"),
]


def migrations(base):
    """(id, file, text, refuse)"""
    before = set(files(base, "(?i)" + "|".join(MIGRATION)))
    changed = git("diff", "--name-status", "--no-renames", "-z", base, "HEAD").split("\0")
    for status, f in zip(changed[::2], changed[1::2]):
        if VENDORED.search(f) or NOT_ONE.search(f) or DOWN_FILE.search(f) or not re.search("|".join(MIGRATION), f, re.I):
            continue
        old, text = at(base, f) if f in before else "", at("HEAD", f)
        # "versions", "migrate" and the like are ordinary folder names too
        if f.endswith((".py", ".js", ".ts", ".cjs", ".mjs", ".rb", ".php", ".cs", ".go")) and not re.search(r"Migration|migration|goose|\bop\.|\bknex\b|queryInterface|queryRunner|Schema::|create_table|\bdown_revision\b|\bsql`", old or text):
            continue
        if f in before:
            yield ("MIG-edited", f, "deleted" if status == "D" else "edited: databases that ran it keep the old version", True)
            if status == "D":
                continue
        down, up = DOWN.search(text), UP.search(text)
        code = text[:down.start()] + (text[up.start():] if up and up.start() > down.start() else "") if down else text
        code = re.sub(r"(?m)/\*(?:.|\n)*?\*/|--[^\n]*|^\s*(//|#)[^\n]*", " ", code)
        made = {x.lower() for x in re.findall(r"(?i)\bcreate\s+(?:temp(?:orary)?\s+)?table\s+(?:if\s+not\s+exists\s+)?[\"`\[]?([\w.]+)", code)}
        for rule, refuse, pattern in RULES:
            for m in re.finditer(pattern, code, re.I | re.S):
                on = re.search(r"(?i)\b(?:on|table(?:\s+if\s+exists)?|truncate|from)\s+[\"`\[]?([\w.]+)", code[m.start():m.end() + 60])
                if rule in ("MIG-drop-table", "MIG-empty-table", "MIG-index-lock") and on and on.group(1).lower() in made:
                    continue   # a table this migration made itself
                if f in before and m.group(0) in old:
                    continue
                yield (rule, f, " ".join(m.group(0).split())[:100], refuse)
                break
        if not down and not f.endswith((".sql", ".py", ".go")) or f.endswith(".py") and "downgrade" not in text and "op." in text:
            yield ("MIG-no-way-back", f, "no down step: plan how to undo it", False)


def accepted(scanner):
    spec = importlib.util.spec_from_file_location("exceptions", f"{HERE}/security-exceptions.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    valid = [e for e in m.load(datetime.date.today())[0] if e["scanner"] == scanner]
    return lambda i, f: any(e["id"] == i and m.covers(e["scope"], f) for e in valid)


def main():
    if len(sys.argv) != 3 or sys.argv[1] not in ("api", "migrations"):
        sys.exit(__doc__)
    os.chdir(git("rev-parse", "--show-toplevel").strip())
    base = git("rev-parse", "--verify", f"{sys.argv[2]}^{{commit}}").strip()
    if sys.argv[1] == "api":
        rows = [(i, f, t, i is not None) for part in (openapi, protobuf, graphql) for i, f, t in part(base)]
    else:
        rows = list(migrations(base))
    ok, bad = accepted(sys.argv[1].rstrip("s")), 0
    for i, f, text, refuse in rows:
        mark = "!" if not refuse else "approved:" if ok(i, f) else "✗"
        bad |= mark == "✗"
        print(f"{mark} {i + ' ' if i else ''}{show(f)}: {show(text)}")
    if bad:
        print('To approve one on purpose: .github/security-exceptions.json, scanner "' + sys.argv[1].rstrip("s") + '", the id above, scope = the file')
    elif not rows:
        print("no breaking change found" if sys.argv[1] == "api" else "no risky migration found")
    return int(bad)


if __name__ == "__main__":
    sys.exit(main())
