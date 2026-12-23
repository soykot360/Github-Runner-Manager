"""Decide whether a CI run needs every platform or, for a pull request, Linux only."""
import os
from pathlib import Path
import re
import subprocess

PATHS = re.compile(r"\.github/|packaging/|scripts/|go\.(mod|sum)$|desktop/(?!ui/)|desktop/ui/[^/]+$|.*_(windows|darwin|unix)(_test)?\.go$")
PLATFORM_CODE = re.compile(r"//go:build|GOOS|windows|darwin|macos", re.IGNORECASE)


def needs_every_platform(path, text):
    return bool(PATHS.match(path) or path.endswith(".go") and PLATFORM_CODE.search(text))


def main():
    reason = "not a pull request"
    if os.environ["GITHUB_EVENT_NAME"] == "pull_request":
        # The checkout is GitHub's merge commit; its first parent is production.
        paths = subprocess.check_output(["git", "diff", "--name-only", "--no-renames", "-z", "HEAD^1", "HEAD"], text=True)
        reason = next((path for path in paths.split("\0") if path and needs_every_platform(
            path, Path(path).read_text(errors="replace") if path.endswith(".go") and Path(path).is_file() else "")), "")
    print(f"Every platform: {reason}" if reason else "Linux only: no platform-specific change")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        output.write(f"full={'true' if reason else 'false'}\n")


if __name__ == "__main__":
    main()
