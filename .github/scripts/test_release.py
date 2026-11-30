from pathlib import Path
import tempfile
import unittest

import release


class ReleaseTests(unittest.TestCase):
    def test_strict_versions(self):
        self.assertEqual(release.channel("0.1.0-alpha.1"), "preview")
        self.assertEqual(release.channel("1.0.0"), "stable")
        for version in ("0.1.0-dev.68", "0.01.0-alpha.1", "1.0.0+build", "0.1.0-alpha.0", "0.1.0\n"):
            with self.subTest(version=version), self.assertRaises(ValueError):
                release.channel(version)

    def test_hashes_cover_every_regular_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "package.deb").write_bytes(b"package")
            (root / "SHA256SUMS").write_text(f"{release.digest(root / 'package.deb')}  package.deb\n")
            self.assertEqual(release.checked_files(root), {"package.deb"})
            (root / "extra.deb").write_bytes(b"unlisted")
            with self.assertRaises(ValueError):
                release.checked_files(root)
            (root / "extra.deb").unlink()
            (root / "package.deb").write_bytes(b"tampered")
            with self.assertRaises(ValueError):
                release.checked_files(root)

    def test_path_escape_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "SHA256SUMS").write_text("0" * 64 + "  ../untrusted\n")
            with self.assertRaises(ValueError):
                release.checked_files(root)
