from pathlib import Path
import re
import tempfile
import unittest
from unittest import mock

import release


class ReleaseTests(unittest.TestCase):
    def test_release_needs_its_own_notes(self):
        heading = (release.DOCS / "stable-release-notes.md").read_text().split("\n", 1)[0]
        self.assertEqual(release.notes(heading.rsplit(" ", 1)[1]).name, "stable-release-notes.md")
        for version in ("0.0.1", "0.0.1-beta.1"):
            with self.subTest(version=version), mock.patch.object(release, "repo_api") as api:
                with self.assertRaisesRegex(ValueError, "does not describe"):
                    release.evidence(version, 1, 2, "a" * 40)
                api.assert_not_called()

    def test_build_jobs_match_ci_job_names(self):
        workflow = (Path(__file__).parents[1] / "workflows" / "ci.yml").read_text()
        native, fedora = workflow.split("\n  fedora:\n", 1)
        entry = r"\{os: ([\w.-]+), arch: (\w+)\}"
        names = {f"Native tests ({os})" for os, _ in re.findall(entry, native)}
        names |= {f"Fedora RPM packages ({arch})" for _, arch in re.findall(entry, fedora.split("\n  security:\n", 1)[0])}
        self.assertIn("name: Native tests (${{ matrix.os }})", workflow)
        self.assertIn("name: Fedora RPM packages (${{ matrix.arch }})", workflow)
        self.assertEqual(release.build_jobs() - {"CI passed", "Vulnerability and workflow checks", "Attest preview artifacts"}, names)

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
