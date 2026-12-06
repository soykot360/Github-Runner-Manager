import re
import unittest

import desktop_ui
from desktop_ui import Node


class Fake(desktop_ui.UI):
    """A window whose content changes as the test presses things."""

    def __init__(self):
        super().__init__(0)
        self.pressed, self.typed, self.ready = [], {}, False

    def tree(self):
        root = Node("app", "", None)
        group = Node("group", "Actions for r1", None)
        group.children = [Node("button", "Actions", "r1-actions")]
        other = Node("group", "Actions for r2", None)
        other.children = [Node("button", "Actions", "r2-actions")]
        root.children = [Node("button", "Actions", "page-actions"), other, group,
                         Node("entry", "Runner name", "name"), Node("button", "Set up runner", "apply"),
                         Node("text", "Setup didn’t finish" if self.typed.get("name") == "bad" else "", None)]
        return root

    def press(self, node):
        self.pressed.append(node.ref)

    def enabled(self, node):
        return node.ref != "apply" or self.ready

    def type_into(self, node, text):
        self.typed[node.ref] = text

    def value(self, node):
        return self.typed.get(node.ref)


class DriverTests(unittest.TestCase):
    def test_a_button_is_found_within_its_named_group(self):
        ui = Fake()
        ui.click("button", "Actions", within=("group", "Actions for r1"))
        self.assertEqual(ui.pressed, ["r1-actions"])

    def test_patterns_and_fills_read_back(self):
        ui = Fake()
        ui.fill("Runner name", "dl1t")
        self.assertEqual(ui.typed["name"], "dl1t")
        self.assertIsNotNone(ui.find("group", re.compile("^Actions for r")))

    def test_a_disabled_button_is_not_pressed(self):
        ui = Fake()
        with self.assertRaises(desktop_ui.NotFound):
            ui.click("button", "Set up runner", timeout=1)
        self.assertEqual(ui.pressed, [])
        ui.ready = True
        ui.click("button", "Set up runner")
        self.assertEqual(ui.pressed, ["apply"])

    def test_a_reported_failure_ends_the_wait_early(self):
        ui = Fake()
        ui.fill("Runner name", "bad")
        with self.assertRaisesRegex(desktop_ui.NotFound, "reported a failure"):
            ui.wait_text("set up and connected", timeout=300, fail="Setup didn’t finish")


if __name__ == "__main__":
    unittest.main()
