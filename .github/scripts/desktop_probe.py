import os, re, subprocess, sys, time, traceback
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import desktop_ui

app = subprocess.Popen(sys.argv[1:])
ui = None
try:
    ui = desktop_ui.connect(app.pid, timeout=90)
    print("CONNECTED")
    ui.click("button", "Add runner with a token")
    print("RADIO", [(n.role, n.name[:50]) for n in ui.tree().walk() if n.role == "radio"])
    ui.fill("Repository, organization or enterprise URL", "https://github.com/Nexping/ghrm-acceptance")
    print("ENTRIES", [(n.role, n.name[:60]) for n in ui.tree().walk() if n.role == "entry"])
    ui.click("button", "Next")
    ui.fill("Runner name", "probe-runner")
    print("NAME OK")
    ui.click("button", "Next")
    ui.wait_text("A new dedicated user")
    ui.click("button", "Next")
    ui.fill("Registration token", "AAAAABBBBBCCCCCDDDDDEEEEEFFFF", secret=True)
    node = ui.wait("button", "Set up runner")
    print("REVIEW OK", sorted({n.role for n in ui.tree().walk()}))
    print("RESULT=PASS")
except Exception:
    traceback.print_exc()
    if ui:
        try:
            print("TREE", ui.summary(ui.tree()))
        except Exception:
            traceback.print_exc()
    print("RESULT=FAIL")
finally:
    app.terminate()
