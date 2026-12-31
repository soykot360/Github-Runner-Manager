import json
from pathlib import Path
import re
import subprocess
import unittest
from unittest.mock import patch

from dependency_maintenance import (
    BASE_IMAGES,
    CRATES_IO,
    REPO,
    RUNNER_FILE,
    Decision,
    assess,
    bot_pull,
    checks_pass,
    delete_merged_branch,
    release_pending,
    verified_bot_commit,
)


def npm(version, license_name="MIT", scripts=None, pw_digest=None):
    manifest = {"name": "app", "dependencies": {"library": version}}
    if pw_digest:
        manifest["devDependencies"] = {"@playwright/test": version}
        manifest["scripts"] = {
            "test:visual": (
                'docker run --rm --ipc=host -v "$PWD":/work -v /work/node_modules -w /work '
                f"-e PLAYWRIGHT_VISUAL=1 mcr.microsoft.com/playwright@sha256:{pw_digest} "
                "sh -c 'npm ci --ignore-scripts --no-audit --no-fund && npm run build && npx playwright test tests/visual.spec.ts \"$@\"' sh"
            )
        }
    pkg_entry = {
        "version": version,
        "license": license_name,
        "resolved": f"https://registry.npmjs.org/library/-/library-{version}.tgz",
        "integrity": "sha512-example",
    }
    if scripts:
        pkg_entry["scripts"] = scripts
    packages = {"": {k: v for k, v in manifest.items() if k != "scripts"}, "node_modules/library": pkg_entry}
    if pw_digest:
        packages["node_modules/@playwright/test"] = {
            "version": version,
            "license": "Apache-2.0",
            "resolved": f"https://registry.npmjs.org/@playwright/test/-/test-{version}.tgz",
            "integrity": "sha512-pw",
            "dev": True,
        }
    return json.dumps(manifest), json.dumps({"lockfileVersion": 3, "packages": packages})


def npm_change(before, after):
    return dict(zip(("desktop/ui/package.json", "desktop/ui/package-lock.json"), zip(before, after)))


class PolicyTests(unittest.TestCase):
    def test_npm_admits_compatible_updates_and_new_optional_subpackages_but_rejects_major_or_scripts(self):
        self.assertEqual(assess(npm_change(npm("1.1.0"), npm("1.2.0"))), Decision())
        self.assertTrue(assess(npm_change(npm("1.1.0"), npm("2.0.0"))).reason)
        self.assertTrue(assess(npm_change(npm("1.1.0"), npm("1.2.0", "GPL-3.0"))).reason)
        self.assertTrue(assess(npm_change(npm("1.1.0"), npm("1.2.0", scripts={"install": "unexpected"}))).reason)
        self.assertTrue(assess({"desktop/ui/src/main.tsx": ("old", "new")}).reason)

        # Adding a verified platform-specific optional transitive package (e.g. @typescript/typescript-android-arm64) passes.
        m_old, l_old = npm("1.1.0")
        m_new, l_new = npm("1.2.0")
        after_lock = json.loads(l_new)
        after_lock["packages"]["node_modules/@typescript/typescript-android-arm64"] = {
            "version": "7.1.2",
            "license": "Apache-2.0",
            "resolved": "https://registry.npmjs.org/@typescript/typescript-android-arm64/-/typescript-android-arm64-7.1.2.tgz",
            "integrity": "sha512-ts",
            "optional": True,
            "dev": True,
        }
        self.assertEqual(assess(npm_change((m_old, l_old), (m_new, json.dumps(after_lock)))), Decision())

    def test_npm_security_update_can_change_only_a_transitive_lock_entry(self):
        _, old = npm("1.1.0")
        _, new = npm("1.1.1")
        after = json.loads(new)
        after["packages"][""]["dependencies"]["library"] = "1.1.0"
        before = json.loads(old)
        for lock in (before, after):
            lock["packages"]["node_modules/parent/node_modules/transitive"] = lock["packages"]["node_modules/library"].copy()
            entry = lock["packages"]["node_modules/parent/node_modules/transitive"]
            entry["resolved"] = f"https://registry.npmjs.org/transitive/-/transitive-{entry['version']}.tgz"
        after["packages"]["node_modules/library"] = before["packages"]["node_modules/library"]
        self.assertEqual(assess({"desktop/ui/package-lock.json": (json.dumps(before), json.dumps(after))}), Decision())

    def test_playwright_moves_with_its_containers(self):
        d1, d2 = "a" * 64, "b" * 64
        old_npm, new_npm = npm("1.66.0", pw_digest=d1), npm("1.66.1", pw_digest=d2)
        files = npm_change(old_npm, new_npm)
        # Missing ci.sh Playwright container digest update is rejected.
        self.assertTrue(assess(files).reason)
        files[".github/scripts/ci.sh"] = (
            f"PLAYWRIGHT_IMAGE=mcr.microsoft.com/playwright@sha256:{d1}\n",
            f"PLAYWRIGHT_IMAGE=mcr.microsoft.com/playwright@sha256:{d2}\n",
        )
        self.assertEqual(assess(files), Decision(checks=(("playwright_image", "1.66.1", d2),)))

    def test_ci_script_admits_only_its_pins(self):
        path = Path(__file__).parent / "ci.sh"
        text = path.read_text()
        lines = [line for line in text.splitlines() if "_IMAGE=" in line and "@sha256:" in line]
        self.assertEqual(len(lines), 4)
        images = [(name, tag) for name, tag in BASE_IMAGES if f"_IMAGE={name}:{tag}@sha256:" in text]
        self.assertEqual(images, list(BASE_IMAGES))
        for name, tag in BASE_IMAGES:
            new = re.sub(rf"(={name}:{re.escape(tag)}@sha256:)[0-9a-f]{{64}}", rf"\g<1>{'b' * 64}", text)
            self.assertEqual(assess({".github/scripts/ci.sh": (text, new)}),
                             Decision(checks=(("base_image", name, tag, "b" * 64),)))
        for bad in (text.replace("=ubuntu:24.04@", "=ubuntu:26.04@"), text.replace("=fedora:45@", "=evil/fedora:45@"),
                    text.replace("set -euo pipefail", "set -eu", 1), text + "true\n"):
            self.assertTrue(assess({".github/scripts/ci.sh": (text, bad)}).reason)
    def test_cargo_admits_compatible_updates_and_rejects_tampering(self):
        def lock(*packages, source=CRATES_IO):
            own = '[[package]]\nname = "app"\nversion = "0.1.0"\n'
            return "version = 4\n" + own + "".join(
                f'[[package]]\nname = "{name}"\nversion = "{version}"\nsource = "{source}"\nchecksum = "{digit * 64}"\n' for name, version, digit in packages)

        def change(before, after, **files):
            return assess({"Cargo.lock": (before, after)} | {path.replace("__", "/") + "/Cargo.toml": pair for path, pair in files.items()})

        old = lock(("tool", "1.1.0", "a"), ("other", "0.61.2+wasi", "b"))
        good = change(old, lock(("tool", "1.2.0", "c"), ("other", "0.61.3+wasi", "d"), ("fresh", "3.0.0", "e")),
                      crates__core=('tool = { version = "1.1.0", features = ["x"] }\n', 'tool = { version = "1.2.0", features = ["x"] }\n'))
        self.assertEqual(good.reason, "")
        self.assertEqual(good.checks, (("crate", "tool", "1.2.0", "c" * 64), ("crate", "other", "0.61.3+wasi", "d" * 64), ("crate", "fresh", "3.0.0", "e" * 64)))
        for bad in (lock(("tool", "2.0.0", "c"), ("other", "0.61.2+wasi", "b")), lock(("tool", "1.1.0", "c"), ("other", "0.61.2+wasi", "b")),
                    lock(("tool", "1.0.9", "c"), ("other", "0.61.2+wasi", "b")), lock(("tool", "1.1.0", "a"), ("other", "0.62.0", "b")),
                    lock(("tool", "1.2.0", "c"), source="git+https://example.org/tool"), old, old.replace("0.1.0", "0.2.0"), "nonsense = ["):
            self.assertTrue(change(old, bad).reason, bad)
        fresh = lock(("tool", "1.2.0", "c"))
        for manifest in (('tool = "1.1.0"\n', 'tool = "2.0.0"\n'), ('tool = "1.1.0"\n', 'evil = "1.2.0"\n'), ('tool = "1.1.0"\n', 'tool = { git = "x" }\n'),
                         ('tool = "1.1.0"\n', 'tool = "1.2.0"\nevil = "1"\n')):
            self.assertTrue(change(old, fresh, crates__core=manifest).reason, manifest)
        self.assertEqual(assess({"Cargo.toml": ('rust-version = "1.100.1"\n', 'rust-version = "1.101.0"\n')}), Decision(checks=(("rust", "1.101.0"),)))
        self.assertTrue(assess({"Cargo.toml": ('panic = "abort"\n', 'panic = "unwind"\n')}).reason)

    def test_official_runner_moves_as_a_whole(self):
        text = (Path(__file__).parents[2] / RUNNER_FILE).read_text()
        version = re.search(r'VERSION: &str = "([\d.]+)"', text)[1]
        new = text.replace(f'VERSION: &str = "{version}"', 'VERSION: &str = "2.999.0"').replace(f"runner v{version} release", "runner v2.999.0 release")
        self.assertTrue(assess({RUNNER_FILE: (text, new)}).reason)
        new = re.sub(r'(-(?:x64|arm64)", )\d+(, ")[0-9a-f]{64}', rf"\g<1>7\g<2>{'c' * 64}", new)
        decision = assess({RUNNER_FILE: (text, new)})
        self.assertEqual((decision.reason, decision.checks[0][:2], len(decision.checks[0][2])), ("", ("runner", "2.999.0"), 6))

    def test_actions_and_pip_pins(self):
        prefix = "      - uses: github/codeql-action/init@"
        old = prefix + "a" * 40 + " # v4.39.5\n"
        new = prefix + "b" * 40 + " # v4.39.7\n"
        self.assertEqual(
            assess({".github/workflows/codeql.yml": (old, new)}),
            Decision(pins=(("github/codeql-action/init", "v4.39.7", "b" * 40),)),
        )
        self.assertTrue(assess({".github/workflows/ci.yml": (old, new + "        run: unexpected\n")}).reason)

        # Pip requirements with sha256 hashes.
        h1, h2 = "1" * 64, "2" * 64
        self.assertEqual(
            assess({"packaging/macos/requirements.txt": (
                f"ds-store==1.3.4 --hash=sha256:{h1}\n",
                f"ds-store==1.3.5 --hash=sha256:{h2}\n",
            )}),
            Decision(checks=(("pypi", "ds-store", "1.3.5", (h2,)),)),
        )

    def test_merged_branch_is_deleted_and_a_failure_does_not_stop_the_run(self):
        with patch("dependency_maintenance.subprocess.check_output", return_value=b"") as call:
            delete_merged_branch("dependabot/cargo/x")
        self.assertEqual(call.call_args.args[0], ["gh", "api", f"repos/{REPO}/git/refs/heads/dependabot/cargo/x",
                                                  "--method", "DELETE"])
        with patch("dependency_maintenance.subprocess.check_output",
                   side_effect=subprocess.CalledProcessError(1, "gh")):
            delete_merged_branch("dependabot/cargo/x")

    def test_merges_wait_for_a_release(self):
        def pending(releases, status):
            with patch("dependency_maintenance.repo_api", side_effect=[releases, {"workflow_runs": [{"status": status}]}]), \
                    patch("dependency_maintenance.Path.read_text", return_value="## GitHub Runner Manager 0.2.0-beta.1\n"):
                return release_pending()
        published = [{"tag_name": "v0.2.0-beta.1", "draft": False}]
        self.assertIn("v0.2.0-beta.1", pending([], "completed"))
        self.assertIn("v0.2.0-beta.1", pending([{**published[0], "draft": True}], "completed"))
        self.assertTrue(pending(published, "waiting"))
        self.assertEqual(pending(published, "completed"), "")

    def test_trusted_identities_and_exact_required_results(self):
        repo = "soykot360/Github-Runner-Manager"
        dep_pull = {
            "state": "open", "draft": False,
            "user": {"id": 49699333, "login": "dependabot[bot]", "type": "Bot"},
            "base": {"ref": "production", "repo": {"full_name": repo}},
            "head": {"ref": "dependabot/npm_and_yarn/example", "repo": {"full_name": repo}},
        }
        tc_pull = {
            "state": "open", "draft": False,
            "user": {"id": 41898282, "login": "github-actions[bot]", "type": "Bot"},
            "base": {"ref": "production", "repo": {"full_name": repo}},
            "head": {"ref": "ci/toolchain-15aab3b51e02", "repo": {"full_name": repo}},
        }
        self.assertTrue(bot_pull(dep_pull))
        self.assertTrue(bot_pull(tc_pull))
        self.assertTrue(verified_bot_commit(tc_pull, {
            "commit": {"verification": {"verified": True}},
            "author": {"id": 41898282},
            "committer": {"id": 19864447},
        }))
        dep_pull["head"]["repo"]["full_name"] = "someone/other"
        self.assertFalse(bot_pull(dep_pull))
        safe = [{"name": "CI passed", "state": "SUCCESS"}, {"name": "CodeQL", "state": "SUCCESS"}]
        self.assertTrue(checks_pass(safe))
        self.assertFalse(checks_pass(safe[:1]))
        self.assertFalse(checks_pass(safe + [{"name": "CodeQL", "state": "FAILURE"}]))


if __name__ == "__main__":
    unittest.main()
