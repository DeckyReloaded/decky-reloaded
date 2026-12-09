"""loader.json is written by the core and the backend: neither may overwrite the other's change with an old copy.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))


class SharedSettings(unittest.TestCase):
    def test_changes_from_the_core_are_seen_and_kept(self):
        with tempfile.TemporaryDirectory() as home:
            os.environ["UNPRIVILEGED_PATH"] = home
            from decky_loader.settings import SharedSettingsManager

            settings_dir = os.path.join(home, "settings")
            settings = SharedSettingsManager("loader", settings_dir)
            settings.setSetting("disabled_plugins", [])
            path = os.path.join(settings_dir, "loader.json")

            # the core writes another key meanwhile
            with open(path, "w", encoding="utf-8") as f:
                json.dump({"disabled_plugins": [], "store": 2}, f, indent=4)

            self.assertEqual(settings.getSetting("store", 0), 2)
            settings.setSetting("disabled_plugins", ["A"])
            with open(path, encoding="utf-8") as f:
                self.assertEqual(json.load(f), {"disabled_plugins": ["A"], "store": 2})


if __name__ == "__main__":
    unittest.main()
