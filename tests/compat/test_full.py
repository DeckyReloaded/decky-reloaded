"""The verdict logic of the full compatibility test (full.py); no plugin is run here."""

import hashlib
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import full  # noqa: E402
from full_probe import exceptions  # noqa: E402

ALIVE = {"loaded": {"backend": "alive", "plugins": [{"name": "X"}]}, "files": ["a", "b"]}


class Differences(unittest.TestCase):
    def test_reports_the_path_and_both_sides(self):
        a = {"x": {"y": 1, "z": 2}, "files": ["a", "b"]}
        b = {"x": {"y": 1, "z": 3}, "files": ["b", "c"]}
        self.assertEqual(full.differences(a, b), {"x.z": [2, 3], "files": [["a"], ["c"]]})

    def test_a_missing_part_is_a_difference(self):
        self.assertEqual(full.differences({"x": 1}, {}), {"x": [1, None]})


class Intended(unittest.TestCase):
    def test_only_the_intended_part_is_left_out(self):
        plugin = {"name": "X", "disabled": False}
        decky = {"events": ["a"], "disabled": {"plugins": [plugin], "running": False}}
        drl = {"events": ["a", "early"], "disabled": {"plugins": [{**plugin, "disabled": True}], "running": False}}
        self.assertEqual(full.unintended(decky, drl), {})
        self.assertIn("events", full.unintended(drl, decky))  # lost by DeckyReloaded
        self.assertIn("events", full.unintended(decky, {**drl, "events": ["a", "! loader/unload_plugin"]}))
        gone = {**drl, "disabled": {"plugins": [], "running": False}}
        self.assertIn("disabled.plugins", full.unintended(decky, gone))

    def test_programs_left_running(self):
        left, none = {"after_stop": ["mpv"]}, {"after_stop": []}
        self.assertEqual(full.unintended(left, none), {})
        self.assertIn("after_stop", full.unintended(none, left))

    def test_a_plugin_neither_can_install(self):
        decky = {"install": {"result": None}, "loaded": {"plugins": []}, "files": ["plugins", "plugins/x"]}
        drl = {"install": {"error": {"name": "InstallError"}}, "loaded": {"plugins": []}, "files": ["plugins"]}
        self.assertEqual(full.unintended(decky, drl), {})
        self.assertTrue(full.unintended(decky, {**drl, "files": ["plugins", "plugins/.drl-install-0"]}))
        self.assertTrue(full.unintended({**decky, "loaded": {"plugins": [{"name": "X"}]}}, drl))


class Repeats(unittest.TestCase):
    def run_with(self, *drl_runs):
        """Decky always answers ALIVE, DeckyReloaded the given results in turn."""
        answers = iter(drl_runs)
        with tempfile.TemporaryDirectory() as tmp:
            plugin = {"name": "X", "version": "1", "sha256": "0"}
            Path(tmp, "0.zip").write_bytes(b"zip")
            with mock.patch.object(full, "run_once", lambda p, loader, *_: ALIVE if loader == "decky" else next(answers)):
                return full.test_plugin(plugin, Path(tmp), Path(tmp), Path(tmp, "out"), Path(tmp))

    def test_same_result_needs_one_run(self):
        result = self.run_with(ALIVE)
        self.assertEqual((result["different"], len(result["runs"])), ({}, 1))

    def test_a_difference_in_every_run_counts(self):
        result = self.run_with(*[{**ALIVE, "files": ["a"]}] * 3)
        self.assertEqual(list(result["different"]), ["files"])

    def test_a_difference_that_goes_away_does_not(self):
        result = self.run_with({**ALIVE, "files": ["a"]}, ALIVE)
        self.assertEqual((result["different"], result["varies"]), ({}, ["files"]))

    def test_names_that_change_between_runs_do_not_count(self):
        result = self.run_with({**ALIVE, "files": ["a", "b", "c"]}, {**ALIVE, "files": ["a", "b", "d"]},
                               {**ALIVE, "files": ["a", "b", "e"]})
        self.assertEqual((result["different"], result["varies"]), ({}, ["files"]))

    def test_only_decky_killing_the_plugin_is_an_improvement(self):
        with mock.patch.dict(ALIVE, killed=True):
            result = self.run_with({**ALIVE, "killed": False, "files": ["a"]})
        self.assertEqual((result["different"], result["killed_by_decky"]), ({}, True))
        self.assertEqual(list(result["after_kill"]), ["files"])

    def test_deckyreloaded_killing_it_is_a_difference(self):
        with mock.patch.dict(ALIVE, killed=False):
            result = self.run_with(*[{**ALIVE, "killed": True}] * 3)
        self.assertEqual(list(result["different"]), ["killed"])


class Fetch(unittest.TestCase):
    def test_only_the_pinned_content_is_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp, "release.zip")
            source.write_bytes(b"zip")
            plugin = {"url": source.as_uri(), "sha256": hashlib.sha256(b"zip").hexdigest()}
            full.fetch(plugin, Path(tmp))
            self.assertEqual(Path(plugin["zip"]).read_bytes(), b"zip")
            with self.assertRaises(ValueError):
                full.fetch({**plugin, "sha256": "0" * 64}, Path(tmp))
            self.assertFalse(Path(tmp, "0" * 64 + ".zip").exists())


class Verdict(unittest.TestCase):
    def test_states(self):
        self.assertEqual(full.verdict(ALIVE), "works")
        self.assertEqual(full.verdict({"loaded": {"backend": "dead", "plugins": []}}), "broken at source")
        self.assertEqual(full.verdict({**ALIVE, "failed": ["Could not download remote binaries"]}),
                         "needs the network to install")
        self.assertEqual(full.verdict({"probe_error": "x"}), "not testable")


class Exceptions(unittest.TestCase):
    LOG = ("Traceback (most recent call last):\n  File \"/p/main.py\", line 1\n    x\njson.JSONDecodeError: bad\n"
           "Traceback (most recent call last):\n  File \"/loader.py\", line 1\nOSError: no network\n")

    def test_names_only(self):
        self.assertEqual(exceptions(self.LOG), ["OSError", "json.JSONDecodeError"])

    def test_only_the_plugins(self):
        self.assertEqual(exceptions(self.LOG, "/p/"), ["json.JSONDecodeError"])


if __name__ == "__main__":
    unittest.main()
