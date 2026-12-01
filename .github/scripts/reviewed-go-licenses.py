"""Verify and ship the exact upstream notices the automatic detector cannot classify."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

# Package paths and original LICENSE files were reviewed as Apache-2.0.
LICENSES = {
    "github.com/cyberphone/json-canonicalization": (
        "v0.0.0-20241213102144-19d51d7fe467",
        "6821faaddedf2d78c95bb6d98b127e9e616097afd2f6bcc34389f000d13ab12d",
    ),
    "github.com/in-toto/attestation": (
        "v1.2.0", "b3a6ac899861c2c28a1abd5c7ea8733fefaed6938d730e099c42671386032aeb",
    ),
    "github.com/in-toto/in-toto-golang": (
        "v0.11.0", "b5c26c8a2ad6dd7cac6646e470a32ee42d23c36124caac4e66c989b6545b2a44",
    ),
}


def main():
    output = Path(sys.argv[1])
    output.mkdir()
    for module, (version, expected) in LICENSES.items():
        code = json.loads(subprocess.check_output(["go", "list", "-m", "-json", module]))
        path = Path(code["Dir"]) / "LICENSE"
        if code["Version"] != version or hashlib.sha256(path.read_bytes()).hexdigest() != expected:
            raise SystemExit(f"Review the new upstream license for {module} before packaging")
        dest = output / module
        dest.mkdir(parents=True)
        shutil.copyfile(path, dest / "LICENSE")
        print(f"{module},https://{module},Apache-2.0")


if __name__ == "__main__":
    main()
