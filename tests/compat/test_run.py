import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import without_decky_faults  # noqa: E402

LOAD = {"args": ["Zip", "1.1.0"], "event": "loader/import_plugin"}
DONE = {"args": ["Zip"], "event": "loader/plugin_download_finish"}


def result(events, lifecycle, killed):
    return {"install": {"updated": {"events": events}}, "lifecycle": lifecycle, "log": {"killed_after_5s": killed}}


class DeckyFaults(unittest.TestCase):
    def test_what_decky_does_as_root_by_chance_is_left_out(self):
        decky = result([LOAD, LOAD, DONE], {"a": ["main"], "b": ["main", "unload"]}, 1)
        drl = result([LOAD, DONE], {"a": ["main", "unload"], "b": ["main", "unload"]}, 0)
        self.assertEqual(without_decky_faults(decky, drl), drl)
        self.assertEqual(decky["lifecycle"]["a"], ["main"], "the baseline itself is not changed")

    def test_the_same_faults_in_deckyreloaded_still_differ(self):
        decky = result([LOAD, DONE], {"a": ["main", "unload"]}, 0)
        self.assertEqual(without_decky_faults(decky, decky), decky)
        missed = result([LOAD, DONE], {"a": ["main"]}, 1)
        self.assertNotEqual(without_decky_faults(decky, missed), missed)
        # Decky killed one plugin, but DeckyReloaded's other plugin also lacks `_unload`
        decky = result([LOAD], {"a": ["main"], "b": ["main", "unload"]}, 1)
        drl = result([LOAD], {"a": ["main", "unload"], "b": ["main"]}, 0)
        self.assertNotEqual(without_decky_faults(decky, drl), drl)


if __name__ == "__main__":
    unittest.main()
