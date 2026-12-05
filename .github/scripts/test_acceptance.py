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
