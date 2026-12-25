import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import installed_layout, leftovers, without_decky_faults  # noqa: E402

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


@unittest.skipUnless(sys.platform == "linux", "Linux only")
class InstalledLayout(unittest.TestCase):
    def test_a_plugin_is_found_both_ways_and_finds_its_settings(self):
        with tempfile.TemporaryDirectory() as tmp:
            home, beside = Path(tmp, "homebrew"), Path(tmp, "beside")
            for folder in ("plugins/x", "settings/x"):
                (home / folder).mkdir(parents=True)
            plugins = installed_layout(home, beside)
            self.assertFalse(plugins.is_relative_to(home))
            self.assertTrue((plugins / "x").samefile(home / "plugins/x"))
            self.assertTrue(Path(f"{plugins}/x/../../settings/x").samefile(home / "settings/x"))


@unittest.skipUnless(sys.platform == "linux", "Linux only")
class Leftovers(unittest.TestCase):
    def test_a_plugin_program_that_outlived_the_loader_is_named(self):
        home = Path(tempfile.mkdtemp(prefix="drl-left-"))
        child = subprocess.Popen(["sleep", "30"], env={**os.environ, "DECKY_HOME": str(home)})
        other = subprocess.Popen(["sleep", "30"], env={**os.environ, "DECKY_HOME": f"{home}-other"})
        try:
            self.assertEqual(leftovers(home, seconds=0.3), ["sleep"])
        finally:
            for p in (child, other):
                p.kill()
                p.wait()
        self.assertEqual(leftovers(home, seconds=0.3), [])
