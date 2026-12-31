import unittest

import rust_inventory
from rust_inventory import allowed, refused


class InventoryTests(unittest.TestCase):
    def test_licences(self):
        for good in ("MIT", "MIT/Apache-2.0", "GPL-3.0 OR MIT", "(MIT OR Apache-2.0) AND Unicode-3.0", "Apache-2.0 WITH LLVM-exception OR GPL-2.0",
                     "ISC AND (Apache-2.0 OR ISC) AND Apache-2.0"):
            self.assertTrue(allowed(good), good)
        for bad in (None, "", "GPL-3.0", "MIT AND GPL-3.0", "(MIT OR ISC) AND MPL-2.0", "MIT OR", "(MIT", "MIT) OR ISC", "MIT ISC", "Apache-2.0 WITH Other"):
            self.assertFalse(allowed(bad), bad)

    def test_an_exception_is_for_one_package_and_licence(self):
        package = {"name": "option-ext", "version": "0.2.0", "license": "MPL-2.0"}
        self.assertEqual(refused([package]), [])
        self.assertEqual(len(refused([package | {"name": "other"}, package | {"license": "GPL-3.0"}])), 2)
        self.assertFalse(set(rust_inventory.REVIEWED.values()) & rust_inventory.ALLOWED)


if __name__ == "__main__":
    unittest.main()
