from pathlib import Path
import re
import tempfile
import unittest

import release


class ReleaseTests(unittest.TestCase):
    def test_stable_needs_desktop_click_through_everywhere_and_stays_closed_without_enterprise(self):
        jobs = release.stable_jobs()
        for host in ("ubuntu-26.04", "ubuntu-26.04-arm", "windows-2025", "windows-11-arm", "macos-26", "macos-26-intel"):
            self.assertIn(f"Desktop click-through ({host})", jobs)
        self.assertNotIn("Desktop click-through (fedora-45-amd64)", jobs)
        self.assertTrue({"Shared restricted user", "Enterprise acceptance"} <= jobs)
        workflow = (Path(__file__).parents[1] / "workflows" / "stable-acceptance.yml").read_text()
        # The job only names the missing enterprise access and fails, so stable publishing stays gated.
        job = workflow[workflow.index("name: Enterprise acceptance"):]
        self.assertIn("exit 1", job)
        self.assertNotIn("secrets.", job)

    def test_stable_job_names_match_the_acceptance_matrix(self):
        workflow = (Path(__file__).parents[1] / "workflows" / "stable-acceptance.yml").read_text()
        # As YAML reads a flow mapping: an unquoted value ends at the first comma.
        named = {m.strip('"') for m in re.findall(r'name: ("[^"]*"|[^,}\n]*)', workflow)}
        suites = {j for j in release.stable_jobs() if not j.startswith(("Native lifecycle", "Desktop click-through"))}
        self.assertEqual(suites - named, set())

    def test_build_jobs_match_ci_job_names(self):
        workflow = (Path(__file__).parents[1] / "workflows" / "ci.yml").read_text()
        matrix = re.findall(r"\{os: ([\w.-]+), arch: (\w+)\}", workflow)
        names = {f"Native tests ({os})" for os, _ in matrix[:6]}
        names |= {f"Fedora RPM packages ({arch})" for _, arch in matrix[6:]}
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
