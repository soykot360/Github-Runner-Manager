from pathlib import Path
import re
import tempfile
import unittest
from unittest import mock

import release


class ReleaseTests(unittest.TestCase):
    def test_stable_needs_desktop_click_through_everywhere(self):
        jobs = release.stable_jobs()
        for host in ("ubuntu-26.04", "ubuntu-26.04-arm", "ubuntu-24.04", "ubuntu-24.04-arm", "windows-2025", "windows-11-arm",
                     "macos-26", "macos-26-intel"):
            self.assertIn(f"Desktop click-through ({host})", jobs)
            self.assertIn(f"Native lifecycle ({host})", jobs)
        self.assertNotIn("Desktop click-through (fedora-45-amd64)", jobs)
        self.assertIn("Shared restricted user", jobs)
        for host in ("ubuntu-26.04", "macos-26", "macos-26-intel", "windows-2025", "windows-11-arm", "fedora-45-amd64"):
            self.assertIn("Recovery and upgrades" + ("" if host == "ubuntu-26.04" else f" ({host})"), jobs)

    def test_enterprise_scope_is_gone_from_the_gate(self):
        # GitHub Enterprise Cloud enterprises and GHES are no longer supported: no job, no
        # placeholder, and no job may fail without failing the run.
        workflow = (Path(__file__).parents[1] / "workflows" / "stable-acceptance.yml").read_text()
        self.assertNotIn("Enterprise acceptance", release.stable_jobs())
        self.assertNotRegex(workflow.lower(), r"enterprise|ghes")
        self.assertNotIn("continue-on-error", workflow)

    def test_a_missing_or_failed_acceptance_job_blocks_stable(self):
        names = release.stable_jobs()
        passing = [{"name": name, "conclusion": "success"} for name in sorted(names)]
        with mock.patch.object(release, "repo_api", return_value={"jobs": passing}):
            release.require_jobs(1, names)
        for name in sorted(names):
            missing = [job for job in passing if job["name"] != name]
            for conclusion in ("failure", "cancelled", "skipped", None):
                failed = [dict(job, conclusion=conclusion) if job["name"] == name else job for job in passing]
                for jobs in (missing, failed):
                    with self.subTest(name=name, conclusion=conclusion), \
                            mock.patch.object(release, "repo_api", return_value={"jobs": jobs}), self.assertRaises(ValueError):
                        release.require_jobs(1, names)

    def test_stable_job_names_match_the_acceptance_matrix(self):
        workflow = (Path(__file__).parents[1] / "workflows" / "stable-acceptance.yml").read_text()
        # As YAML reads a flow mapping: an unquoted value ends at the first comma.
        named = {m.strip('"') for m in re.findall(r'name: ("[^"]*"|[^,}\n]*)', workflow)}
        suites = {j for j in release.stable_jobs() if not j.startswith(("Native lifecycle", "Desktop click-through"))}
        self.assertEqual(suites - named, set())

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
