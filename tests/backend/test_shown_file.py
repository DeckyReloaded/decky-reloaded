import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))
from decky_loader.plugin.sandboxed_plugin import shown_file  # noqa: E402

REAL, SHOWN = "/home/.decky-reloaded/plugins", "/home/deck/homebrew/plugins"


class ShownFileTest(unittest.TestCase):
    def test_a_plugin_without_root_sees_the_decky_path(self):
        self.assertEqual(shown_file([], f"{REAL}/a/main.py", REAL, SHOWN), f"{SHOWN}/a/main.py")

    def test_a_root_plugin_and_a_file_elsewhere_keep_theirs(self):
        self.assertEqual(shown_file(["root"], f"{REAL}/a/main.py", REAL, SHOWN), f"{REAL}/a/main.py")
        self.assertEqual(shown_file([], "/tmp/a/main.py", REAL, SHOWN), "/tmp/a/main.py")


if __name__ == "__main__":
    unittest.main()
