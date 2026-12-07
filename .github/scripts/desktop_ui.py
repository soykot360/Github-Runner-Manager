"""Drive the installed Desktop app the way assistive technology does: through the operating
system's accessibility API (AT-SPI on Linux, AX on macOS, UI Automation on Windows).

Only what a person can see and press is used: roles and accessible names, the same ones the
Playwright tests use against the browser build. Nothing reaches into the app's process.
"""

import re
import subprocess
import sys
import time


class NotFound(Exception):
    pass


class Node:
    __slots__ = ("role", "name", "ref", "children")

    def __init__(self, role, name, ref):
        self.role, self.name, self.ref, self.children = role, name or "", ref, []

    def walk(self):
        yield self
        for child in self.children:
            yield from child.walk()


def matches(node, role, name):
    if role and node.role != role:
        return False
    return bool(name.search(node.name)) if isinstance(name, re.Pattern) else node.name == name


class UI:
    """The parts every platform shares: waiting for what a person would look for."""

    def __init__(self, pid):
        self.pid = pid
        self.last_press = None  # Windows: the keyboard focus path to the last menu item pressed

    def close_menus(self):
        pass

    def find(self, role, name, within=None, root=None):
        scope = within or root or self.tree()
        return next((n for n in scope.walk() if matches(n, role, name)), None)

    def wait(self, role, name, within=None, timeout=60):
        deadline = time.monotonic() + timeout
        while True:
            try:
                root = self.tree()
            except NotFound:  # the window is not there yet
                if time.monotonic() > deadline:
                    raise
                time.sleep(1)
                continue
            scope = self.find(within[0], within[1], root=root) if within else root
            node = scope and self.find(role, name, within=scope)
            if node:
                return node
            if time.monotonic() > deadline:
                raise NotFound(f"no {role or 'element'} {name!r} after {timeout}s; on screen: {self.summary(root)}")
            time.sleep(1)

    def gone(self, role, name, timeout=60):
        deadline = time.monotonic() + timeout
        while self.find(role, name):
            if time.monotonic() > deadline:
                raise NotFound(f"{role} {name!r} is still shown after {timeout}s")
            time.sleep(1)

    def text(self):
        return "\n".join(n.name for n in self.tree().walk() if n.name)

    def wait_text(self, pattern, timeout=60, fail=None):
        """Wait until the window shows pattern; stop early when it shows fail instead."""
        deadline = time.monotonic() + timeout
        while True:
            text = self.text()
            if re.search(pattern, text):
                return text
            if fail and re.search(fail, text):
                raise NotFound(f"the app reported a failure: {re.search(fail, text).group(0)!r}; on screen: {text[-1500:]}")
            if time.monotonic() > deadline:
                raise NotFound(f"{pattern!r} not shown after {timeout}s; on screen: {text[-1500:]}")
            time.sleep(2)

    def click(self, role, name, within=None, timeout=60):
        """Press it once it is shown and enabled (a dialog's main button waits for its review)."""
        deadline = time.monotonic() + timeout
        node = self.wait(role, name, within, timeout)
        while not self.enabled(node):
            if time.monotonic() > deadline:
                raise NotFound(f"{role} {name!r} stayed disabled for {timeout}s; on screen: {self.text()[-1500:]}")
            time.sleep(1)
            node = self.wait(role, name, within, max(1, deadline - time.monotonic()))
        self.press(node)
        return node

    def fill(self, label, text, secret=False, timeout=60):
        node = self.wait("entry", label, timeout=timeout)
        self.type_into(node, text)
        if not secret:  # a password field never reads back
            end = time.monotonic() + 10  # a slow machine is still handling the last keystrokes
            while (shown := self.value(node)) is not None and shown != text and time.monotonic() < end:
                time.sleep(0.5)
            if shown is not None and shown != text:
                raise NotFound(f"{label!r} shows {shown!r} after typing {text!r}")

    def summary(self, root):
        return "; ".join(f"{n.role}:{n.name[:40]}" for n in root.walk() if n.name and n.role != "text")[:3000]


# Linux: AT-SPI for reading and pressing, xdotool for typing on the X display.

class Linux(UI):
    ROLES = {"push button": "button", "button": "button", "toggle button": "button", "heading": "heading",
             "entry": "entry", "password text": "entry", "radio button": "radio", "check box": "checkbox",
             "menu item": "menuitem", "page tab": "tab", "dialog": "dialog", "panel": "group", "grouping": "group", "section": "group",
             "table cell": "cell", "table row": "row", "label": "text", "static": "text", "paragraph": "text"}

    def __init__(self, pid):
        super().__init__(pid)
        import pyatspi
        self.atspi = pyatspi

    def app(self):
        for app in self.atspi.Registry.getDesktop(0):
            try:
                if app and app.get_process_id() == self.pid:
                    return app
            except Exception:
                continue
        raise NotFound(f"process {self.pid} is not on the accessibility bus")

    def tree(self):
        def build(acc, depth):
            try:
                role = self.ROLES.get(acc.getRoleName(), acc.getRoleName())
                name = acc.name
            except Exception:
                return None
            if not name and role not in ("entry", "application", "frame"):
                try:  # WebKitGTK keeps paragraph text in the Text interface, children as U+FFFC
                    name = acc.queryText().getText(0, -1).replace("\ufffc", " ")
                except Exception:
                    name = ""
            node = Node(role, name.strip(), acc)
            if depth < 80:
                for i in range(acc.childCount):
                    try:
                        child = build(acc.getChildAtIndex(i), depth + 1)
                    except Exception:
                        child = None
                    if child:
                        node.children.append(child)
            return node
        return build(self.app(), 0) or Node("app", "", None)

    def press(self, node):
        action = node.ref.queryAction()
        names = [action.getName(i) for i in range(action.nActions)]
        action.doAction(next((i for i, n in enumerate(names) if n in ("press", "click", "activate", "jump")), 0))

    def type_into(self, node, text):
        node.ref.queryComponent().grabFocus()
        time.sleep(0.3)
        subprocess.run(["xdotool", "key", "--clearmodifiers", "ctrl+a", "BackSpace"], check=True)
        # From stdin: a token never shows in the process list.
        subprocess.run(["xdotool", "type", "--delay", "15", "--file", "-"], input=text, text=True, check=True)
        time.sleep(0.3)

    def enabled(self, node):
        return node.ref.getState().contains(self.atspi.STATE_ENABLED)

    def value(self, node):
        try:
            return node.ref.queryText().getText(0, -1)
        except Exception:
            return None


# macOS: the AX API through PyObjC; keystrokes posted to the app's process.

class Mac(UI):
    ROLES = {"AXButton": "button", "AXHeading": "heading", "AXStaticText": "text", "AXTextField": "entry",
             "AXRadioButton": "radio", "AXCheckBox": "checkbox", "AXMenuItem": "menuitem", "AXGroup": "group",
             "AXCell": "cell", "AXRow": "row", "AXPopUpButton": "select", "AXComboBox": "combobox"}

    def __init__(self, pid):
        super().__init__(pid)
        import ApplicationServices as ax
        import Quartz
        self.ax, self.quartz = ax, Quartz
        if not ax.AXIsProcessTrusted():
            raise NotFound("this process may not use the accessibility API (System Settings > Privacy > Accessibility)")
        self.root = ax.AXUIElementCreateApplication(pid)

    def attr(self, element, name):
        err, value = self.ax.AXUIElementCopyAttributeValue(element, name, None)
        return value if err == 0 else None

    def tree(self):
        def build(element, depth):
            role = self.attr(element, "AXRole") or ""
            name = ""
            for key in ("AXTitle", "AXDescription", "AXValue" if role == "AXStaticText" else "AXPlaceholderValue"):
                value = self.attr(element, key)
                if isinstance(value, str) and value.strip():
                    name = value
                    break
            if role == "AXTextField" and not self.attr(element, "AXTitle"):
                label = self.attr(element, "AXTitleUIElement")
                name = (label is not None and self.attr(label, "AXValue")) or name
            node = Node(self.ROLES.get(role, role), str(name).strip(), element)
            if depth < 80:
                for child in self.attr(element, "AXChildren") or []:
                    if self.attr(child, "AXRole") != "AXMenuBar":  # the system menu bar, not the app's content
                        node.children.append(build(child, depth + 1))
            return node
        return build(self.root, 0)

    def press(self, node):
        err = self.ax.AXUIElementPerformAction(node.ref, "AXPress")
        if err:
            raise NotFound(f"pressing {node.role} {node.name!r} failed ({err})")

    def key(self, code=0, chars=None, command=False):
        q = self.quartz
        for down in (True, False):
            event = q.CGEventCreateKeyboardEvent(None, code, down)
            if chars:
                q.CGEventKeyboardSetUnicodeString(event, len(chars), chars)
            if command:
                q.CGEventSetFlags(event, q.kCGEventFlagMaskCommand)
            q.CGEventPostToPid(self.pid, event)
            time.sleep(0.01)

    def type_into(self, node, text):
        self.ax.AXUIElementSetAttributeValue(self.root, "AXFrontmost", True)
        self.ax.AXUIElementSetAttributeValue(node.ref, "AXFocused", True)
        time.sleep(0.3)
        self.key(0, command=True)  # Command-A, then type over the selection
        self.key(51)  # Delete
        for ch in text:
            self.key(chars=ch)
        time.sleep(0.3)

    def enabled(self, node):
        return self.attr(node.ref, "AXEnabled") is not False

    def value(self, node):
        value = self.attr(node.ref, "AXValue")
        return value if isinstance(value, str) else None


# Windows: UI Automation.

class Windows(UI):
    ROLES = {"ButtonControl": "button", "TextControl": "text", "EditControl": "entry", "RadioButtonControl": "radio",
             "CheckBoxControl": "checkbox", "MenuItemControl": "menuitem", "TabItemControl": "tab", "GroupControl": "group",
             "DataItemControl": "cell", "HeaderItemControl": "cell", "ComboBoxControl": "select"}

    def __init__(self, pid):
        super().__init__(pid)
        import uiautomation as auto
        self.auto = auto
        auto.SetGlobalSearchTimeout(5)

    def window(self):
        for control in self.auto.GetRootControl().GetChildren():
            try:
                if control.ProcessId == self.pid and control.ControlTypeName == "WindowControl":
                    return control
            except Exception:  # a window closing while the desktop is read
                continue
        raise NotFound(f"process {self.pid} has no window")

    def tree(self):
        def build(control, depth):
            try:  # an element that is going away (a closing menu) refuses to answer; leave it out
                role = self.ROLES.get(control.ControlTypeName, control.ControlTypeName)
                if role == "text" and control.LocalizedControlType == "heading":
                    role = "heading"
                node = Node(role, control.Name.strip(), control)
                children = control.GetChildren() if depth < 80 else []
            except Exception:
                return None
            node.children = [c for c in (build(child, depth + 1) for child in children) if c]
            return node
        return build(self.window(), 0) or Node("window", "", None)

    def press(self, node):
        if node.role == "menuitem":
            return self.press_menuitem(node.name)
        self.bring_to_front()  # Windows' own first-run windows can hold the keyboard focus
        control, errors = node.ref, []
        for pattern, act in ((self.auto.PatternId.InvokePattern, lambda p: p.Invoke()),
                             (self.auto.PatternId.SelectionItemPattern, lambda p: p.Select()),
                             (self.auto.PatternId.TogglePattern, lambda p: p.Toggle()),
                             (self.auto.PatternId.ExpandCollapsePattern, lambda p: p.Expand())):
            try:
                found = control.GetPattern(pattern)
                if found:
                    act(found)
                    return
            except Exception as err:  # Chromium can refuse one pattern (EVENT_E_ALL_SUBSCRIBERS_FAILED) and take the next
                errors.append(f"{pattern}: {err}")
        try:
            self.window().SetFocus()
            control.Click(simulateMove=False)
        except Exception as err:
            raise NotFound(f"pressing {node.role} {node.name!r} failed: {errors + [f'click: {err}']}") from err

    def bring_to_front(self):
        """Windows does not let a background process take the foreground; a click on the title bar does."""
        if self.focused_here():
            return
        try:
            self.window().Click(y=12, simulateMove=False)
            self.window().SetActive()
            time.sleep(0.5)
        except Exception:
            pass

    def focused_here(self):
        # Web content belongs to the WebView2 process; the window holding it is the app's.
        try:
            return self.auto.GetFocusedControl().GetTopLevelControl().ProcessId == self.pid
        except Exception:
            return False

    def press_menuitem(self, name):
        """Chromium's UIA menu items refuse Invoke and go stale; walk the open menu with the arrow keys instead."""
        if not self.focused_here():
            try:
                other = self.auto.GetFocusedControl().Name
            except Exception:
                other = "?"
            raise NotFound(f"the keyboard focus is in another window ({other!r}), not the app's menu")
        seen = []
        for _ in range(30):
            try:
                focused = self.auto.GetFocusedControl()
                current = focused.Name.strip() if focused else ""
            except Exception:
                current = ""
            if current == name:
                self.auto.SendKeys("{Enter}", waitTime=0.3)
                self.last_press = seen + [current]
                for _ in range(20):  # a menu item that took the key closes its menu, and focus leaves it
                    if not self.focus_in_menu():
                        return
                    time.sleep(0.25)
                raise NotFound(f"menu item {name!r} took Enter but its menu stayed open; focus went through {seen}")
            seen.append(current)
            self.auto.SendKeys("{Down}", waitTime=0.2)
        raise NotFound(f"menu item {name!r} never took focus; focus went through {seen}")

    def focus_in_menu(self):
        # Chromium keeps closed menu items in the UIA tree, so where the focus is says whether a menu is open.
        try:
            return self.auto.GetFocusedControl().ControlTypeName == "MenuItemControl"
        except Exception:
            return False

    def close_menus(self):
        if self.focus_in_menu():
            self.auto.SendKeys("{Esc}", waitTime=0.3)

    def type_into(self, node, text):
        node.ref.SetFocus()
        node.ref.GetValuePattern().SetValue(text)
        time.sleep(0.3)

    def enabled(self, node):
        return bool(node.ref.IsEnabled)

    def value(self, node):
        pattern = node.ref.GetPattern(self.auto.PatternId.ValuePattern)
        return pattern.Value if pattern else None


def connect(pid, timeout=60):
    """Wait for the app's window to appear in the accessibility tree."""
    ui = (Linux if sys.platform.startswith("linux") else Mac if sys.platform == "darwin" else Windows)(pid)
    ui.wait("button", "Runners", timeout=timeout)
    return ui
