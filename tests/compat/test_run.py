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
        decky = result([LOAD, LOAD, DONE], {"a": ["main"], "b": ["main", "main", "unload", "uninstall"]}, 2)
        drl = result([LOAD, DONE], {"a": ["main", "unload"], "b": ["main", "unload", "uninstall", "main", "unload"]}, 0)
        expected, compared = without_decky_faults(decky, drl)
        self.assertEqual(expected, compared)
        self.assertEqual(decky["lifecycle"]["a"], ["main"], "the baseline itself is not changed")

    def test_the_same_faults_in_deckyreloaded_still_differ(self):
        decky = result([LOAD, DONE], {"a": ["main", "unload"]}, 0)
        self.assertEqual(without_decky_faults(decky, decky), (decky, decky))
        missed = result([LOAD, DONE], {"a": ["main"]}, 1)
        self.assertNotEqual(*without_decky_faults(decky, missed))
        # Decky killed a plugin, and DeckyReloaded killed two
        decky = result([LOAD], {"a": ["main"]}, 1)
        self.assertNotEqual(*without_decky_faults(decky, result([LOAD], {"a": ["main"]}, 2)))
        # Decky killed a plugin, but DeckyReloaded started another one twice
        self.assertNotEqual(*without_decky_faults(decky, result([LOAD], {"a": ["main", "main", "unload"]}, 0)))
