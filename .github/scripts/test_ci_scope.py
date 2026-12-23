import unittest

from ci_scope import needs_every_platform


class ScopeTests(unittest.TestCase):
    def test_platform_changes_run_everywhere(self):
        for path in (".github/workflows/ci.yml", "packaging/macos/build.sh", "go.mod", "desktop/main.go", "desktop/branding/icon.rc",
                     "desktop/ui/package-lock.json", "internal/runners/host_windows.go", "internal/runners/share_unix_test.go"):
            with self.subTest(path=path):
                self.assertTrue(needs_every_platform(path, ""))
        self.assertTrue(needs_every_platform("internal/runners/setup.go", 'if runtime.GOOS == "windows" {'))

    def test_shared_changes_run_on_linux(self):
        for path in ("README.md", "docs/usage.md", "CHANGELOG.md", "desktop/ui/src/Runners.tsx", "desktop/ui/tests/runners.spec.ts"):
            with self.subTest(path=path):
                self.assertFalse(needs_every_platform(path, "windows"))
        self.assertFalse(needs_every_platform("internal/vault/vault.go", "package vault"))


if __name__ == "__main__":
    unittest.main()
