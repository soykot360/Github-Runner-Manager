import unittest

import acceptance


class RedactTests(unittest.TestCase):
    def test_tokens_and_keys_never_reach_the_transcript(self):
        key = "-----BEGIN RSA PRIVATE KEY-----\nMIIEow\nabc\n-----END RSA PRIVATE KEY-----"
        text = (f"ghs_{'a' * 36} github_pat_{'B1_' * 10} {'A' * 29} {key} "
                "runner ga12r ok exit 0 ghr-ga12r 2.338.2")
        out = acceptance.redact(text)
        for secret in (f"ghs_{'a' * 36}", f"github_pat_{'B1_' * 10}", "A" * 29, "MIIEow"):
            self.assertNotIn(secret, out)
        self.assertIn("runner ga12r ok exit 0 ghr-ga12r 2.338.2", out)


if __name__ == "__main__":
    unittest.main()


@unittest.skipUnless(hasattr(__import__("os"), "fork"), "pseudo-terminals are POSIX only")
class TerminalTests(unittest.TestCase):
    """The manager driver against a stand-in program in a real pseudo-terminal."""

    def test_picks_by_label_after_the_header_was_matched(self):
        import io, sys, tempfile, textwrap
        from pathlib import Path
        with tempfile.TemporaryDirectory() as folder:
            fake = Path(folder) / "fake"
            fake.write_text("#!" + sys.executable + " -I\n" + textwrap.dedent("""\
                print("\\n== GitHub Runner Manager · account octo ==")
                print("  1  Runners on this computer — status")
                print("  2  Add a runner — with a saved account")
                print("  3  Add a runner here (unavailable)")
                choice = input("Number, /search, b back, q quit: ")
                answer = input("Runner name: ")
                print("chose " + choice + " " + answer + "\\nBye.")
                """))
            fake.chmod(0o700)
            driver = type("D", (), {"log": io.StringIO(), "note": lambda self, text: None})()
            t = acceptance.Terminal(driver, str(fake))
            t.expect("· account ")
            t.pick("Add a runner")
            t.answer("Runner name", "r1")
            t.expect("chose 2 r1")
            self.assertEqual(t.close(), 0)
