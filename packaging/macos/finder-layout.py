"""Write deterministic Finder window preferences for the mounted image."""

from pathlib import Path
import sys

from ds_store import DSStore


def main():
    root = Path(sys.argv[1])
    with DSStore.open(str(root / ".DS_Store"), "w+") as store:
        store["."]["vstl"] = ("type", b"icnv")
        store["."]["bwsp"] = {
            "WindowBounds": "{{180, 150}, {570, 320}}",
            "ShowToolbar": False, "ShowSidebar": False,
            "ShowStatusBar": False, "ShowPathbar": False,
        }
        store["."]["icvp"] = {
            "viewOptionsVersion": 1, "iconSize": 104.0, "textSize": 12.0,
            "arrangeBy": "none", "labelOnBottom": True, "showItemInfo": False,
        }
        store["GitHub Runner Manager.app"]["Iloc"] = (145, 125)
        store["Applications"]["Iloc"] = (425, 125)
        store["Installation.txt"]["Iloc"] = (285, 245)


if __name__ == "__main__":
    main()
