"""Keep local state and generated executables out of the source repository."""

from pathlib import PurePosixPath
import os
import subprocess
import sys


def forbidden(path):
    parts = path.parts
    name = path.name
    ignored_directories = {".local-development", ".codex", ".claude", "node_modules"}
    planning_files = {"AGENTS.MD", "CLAUDE.MD", "GEMINI.MD", "CODEX.MD"}
    internal_docs = {"CODEX_EXECUTION.MD", "IMPLEMENTATION_PLAN.MD", "IMPLEMENTATION_STATUS.MD"}
    forbidden_suffixes = {".db", ".sqlite", ".sqlite3", ".key", ".p12", ".pfx", ".exe", ".dll", ".so", ".dylib"}
    env_examples = {".env.example", ".env.sample", ".env.template"}
    return (
        any(part in ignored_directories for part in parts)
        or name.upper() in planning_files
        or (parts[0] == "docs" and name.upper() in internal_docs)
        or (len(parts) > 2 and parts[:2] == (".cursor", "rules") and "ai" in name.lower())
        or (name.startswith(".env") and name not in env_examples)
        or name.endswith(("-wal", "-shm"))
        or path.suffix.lower() in forbidden_suffixes
        or name in {"id_rsa", "id_ed25519", "id_ecdsa"}
    )


def main():
    raw = subprocess.check_output(["git", "ls-files", "--cached", "-z"])
    rejected = []
    for entry in filter(None, raw.split(b"\0")):
        path = PurePosixPath(os.fsdecode(entry))
        if forbidden(path) or os.lstat(path).st_size > 5 * 1024 * 1024:
            rejected.append(str(path))
    if rejected:
        for path in rejected:
            print(f"Tracked file violates repository policy: {path!r}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
