import json
import unittest

from dependency_maintenance import Decision, assess, bot_pull, checks_pass


def npm(version, license_name="MIT", scripts=None):
    manifest = {"name": "app", "dependencies": {"library": version}}
    if scripts:
        manifest["scripts"] = scripts
    package = {
        "version": version, "license": license_name,
        "resolved": f"https://registry.npmjs.org/library/-/library-{version}.tgz",
        "integrity": "sha512-example",
    }
    return json.dumps(manifest), json.dumps({"lockfileVersion": 3, "packages": {
        "": manifest, "node_modules/library": package,
    }})


def npm_change(before, after):
    return dict(zip(("desktop/ui/package.json", "desktop/ui/package-lock.json"), zip(before, after)))


class PolicyTests(unittest.TestCase):
    def test_npm_admits_compatible_updates_and_rejects_major_or_scripts(self):
        self.assertEqual(assess(npm_change(npm("1.1.0"), npm("1.2.0"))), Decision())
        self.assertTrue(assess(npm_change(npm("1.1.0"), npm("2.0.0"))).reason)
        self.assertTrue(assess(npm_change(npm("1.1.0"), npm("1.2.0", "GPL-3.0"))).reason)
        self.assertTrue(assess(npm_change(npm("1.1.0"), npm("1.2.0", scripts={"install": "unexpected"}))).reason)
        self.assertTrue(assess({"desktop/ui/src/main.tsx": ("old", "new")}).reason)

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

    def test_go_keeps_native_and_cryptography_updates_for_review(self):
        def change(module, version, extra=""):
            return {"go.mod": (
                f"module example.invalid/project\n\ngo 1.27.4\n\nrequire {module} v1.1.0\n",
                f"module example.invalid/project\n\ngo 1.27.4\n\nrequire {module} v{version}\n{extra}",
            ), "go.sum": (f"{module} v1.1.0 h1:old\n", f"{module} v{version} h1:new\n")}
        self.assertEqual(assess(change("example.org/tool", "1.1.1")), Decision())
        self.assertTrue(assess(change("golang.org/x/crypto", "1.1.1")).reason)
        self.assertTrue(assess(change("example.org/tool", "1.2.0", "\nreplace example.org/tool => ./other\n")).reason)
        changed = change("example.org/tool", "1.1.1")
        changed["go.sum"] = ("example.org/tool v1.1.0 h1:old\n",
                             "example.org/tool v1.1.0 h1:changed\nexample.org/tool v1.1.1 h1:new\n")
        self.assertTrue(assess(changed).reason)

    def test_actions_require_exact_pin_only_and_provenance(self):
        prefix = "      - uses: actions/setup-go@"
        old = prefix + "a"*40 + " # v7.1.0\n"
        new = prefix + "b"*40 + " # v7.1.1\n"
        self.assertEqual(assess({".github/workflows/ci.yml": (old, new)}),
                         Decision(pins=(("actions/setup-go", "v7.1.1", "b"*40),)))
        self.assertTrue(assess({".github/workflows/ci.yml": (old, new + "        run: unexpected\n")}).reason)

    def test_trusted_identity_and_exact_required_results(self):
        repo = "soykot360/Github-Runner-Manager"
        pull = {"state": "open", "draft": False, "user": {"id": 49699333, "login": "dependabot[bot]", "type": "Bot"},
                "base": {"ref": "production", "repo": {"full_name": repo}},
                "head": {"ref": "dependabot/npm_and_yarn/example", "repo": {"full_name": repo}}}
        self.assertTrue(bot_pull(pull))
        pull["head"]["repo"]["full_name"] = "someone/other"
        self.assertFalse(bot_pull(pull))
        safe = [{"name": "CI passed", "state": "SUCCESS"}, {"name": "CodeQL", "state": "SUCCESS"}]
        self.assertTrue(checks_pass(safe))
        self.assertFalse(checks_pass(safe[:1]))
        self.assertFalse(checks_pass(safe+[{"name": "CodeQL", "state": "FAILURE"}]))


if __name__ == "__main__":
    unittest.main()
