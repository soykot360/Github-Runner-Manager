"""The operator of the Windows standard-account acceptance step: answers one real UAC credential prompt.

Runs as SYSTEM on the Winlogon secure desktop (Sysinternals PsExec -s -i SESSION -x), the only place a
program can reach the prompt. Usage: uac_approver.py PASSWORD_FILE ADMIN_NAME LOG_FILE
The password file is readable only by SYSTEM and Administrators; the password is never logged.
"""
import sys
import time
import traceback

import uiautomation as auto

password_file, admin, log_file = sys.argv[1:4]
log = open(log_file, "a", encoding="utf-8")


def note(*parts):
    print(*parts, file=log, flush=True)


def prompt():
    for window in auto.GetRootControl().GetChildren():
        if window.ClassName == "Credential Dialog Xaml Host":
            return window
    return None


try:
    deadline = time.monotonic() + 90
    while not (dialog := prompt()):
        if time.monotonic() > deadline:
            raise SystemExit(note("no UAC prompt appeared") or 2)
        time.sleep(1)
    controls = [c for c, _ in auto.WalkControl(dialog, maxDepth=15)]
    texts = [c.Name for c in controls if c.ControlTypeName == "TextControl"]
    note("prompt:", [t for t in texts if t and len(t) < 90])
    # The prompt offers one administrator; answer only for the throwaway one this test created.
    if not any(t.lower().endswith("\\" + admin) or t.lower() == admin for t in texts):
        raise SystemExit(note(f"the prompt does not offer {admin}") or 3)
    field = next(c for c in controls if c.ControlTypeName == "EditControl" and c.AutomationId.startswith("PasswordField"))
    field.SetFocus()
    with open(password_file, encoding="utf-8") as handle:
        field.GetValuePattern().SetValue(handle.read())
    next(c for c in controls if c.ControlTypeName == "ButtonControl" and c.AutomationId == "OkButton").GetInvokePattern().Invoke()
    note(f"entered {admin}'s password and pressed Yes")
    for _ in range(30):
        if not prompt():
            note("the prompt closed")
            break
        time.sleep(1)
    else:
        raise SystemExit(note("the prompt stayed open: wrong password?") or 4)
except SystemExit:
    raise
except Exception:
    note(traceback.format_exc())
    raise SystemExit(1)
