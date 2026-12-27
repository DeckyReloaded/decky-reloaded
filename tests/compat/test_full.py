"""The full compatibility test (full.py): its verdicts, and a whole run of two of the contract test's plugins.

The run needs the core and the contract test's Rust backend (scripts/dev/README.md) and user namespaces; without them it
is skipped, unless DRL_REQUIRE_RUST_BACKEND is set (CI and compat.sh).
"""

import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import urllib.error
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import full  # noqa: E402
import full_probe  # noqa: E402
from full_probe import exceptions  # noqa: E402
from run import RUST_BACKEND, host_user, prepare  # noqa: E402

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


    def test_a_backend_in_rust_is_no_program_of_its_plugin(self):
        name = f"backend-{full.platform.machine()}"
        decky, drl = {"loaded": {"programs": [name]}}, {"loaded": {"programs": []}}
        self.assertEqual(full.unintended(decky, drl), {})
        self.assertIn("loaded.programs", full.unintended({"loaded": {"programs": ["mpv"]}}, drl))
        self.assertIn("loaded.programs", full.unintended(drl, decky))


class Backends(unittest.TestCase):
    def test_which_process_is_the_plugins(self):
        plugins = Path("/h/plugins")
        mine = "/h/plugins/My Plugin/bin/backend-x86_64"
        for name, processes, backend, programs in (
            ("Python", {5: (1, "My Plugin (/h/plugins/My Plugin/main.py)"), 6: (5, mine)}, {5}, {6: "My"}),
            ("a relay on Decky", {5: (1, f"{mine} relay"), 6: (5, mine)}, {5}, {6: "My"}),
            ("DeckyReloaded", {4: (1, "My Plugin (plugin host)"), 5: (4, mine)}, {5}, {}),
        ):
            with self.subTest(name), mock.patch.object(full_probe, "processes", lambda p=processes: p):
                self.assertEqual(full_probe.backends(plugins), backend)
                self.assertEqual(full_probe.others(plugins), programs)


class Settle(unittest.IsolatedAsyncioTestCase):
    async def settle(self, *looks):
        """The plugin's processes at each look; the last ones stay."""
        looks = [set(), *looks]  # the first is for the old process
        with mock.patch.object(full_probe, "SETTLE", 0.4), mock.patch.object(full_probe, "others", lambda _: {}), \
                mock.patch.object(full_probe, "backends", lambda _: looks.pop(0) if len(looks) > 1 else looks[0]):
            return (await full_probe.settle(Path("/h/plugins"), set()))[0]

    async def test_a_process_that_is_not_seen_once_is_alive_and_one_that_ended_dead(self):
        self.assertEqual(await self.settle({5}, set(), {5}), "alive")
        self.assertEqual(await self.settle({5}, set()), "dead")
        self.assertEqual(await self.settle({5}, set(), set(), {6}), "dead")
        self.assertEqual(await self.settle({5}, {6}), "dead")
        self.assertEqual(await self.settle(set()), "dead")


class Known(unittest.TestCase):
    def run_all(self, **results):
        """main() with stored results: each plugin's `different`, or an error of its test."""
        def test_plugin(plugin, *_):
            result = results[plugin["name"]]
            if isinstance(result, Exception):
                raise result
            return {"name": plugin["name"], "decky": "works", "different": result, "varies": []}

        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "list.json").write_text(json.dumps([{"name": name, "root": False, "source": "x", "sha256": "0"} for name in results]))
            said = io.StringIO()
            with mock.patch.multiple(full, LIST=Path(tmp, "list.json"), CORE=Path(__file__), KNOWN={"Old": ["files", "loaded.backend"]},
                                     test_plugin=test_plugin, prepare_stage=lambda _: None), \
                    mock.patch.object(full.decky_release, "describe", lambda: ""), \
                    mock.patch.object(sys, "argv", ["full.py", "--out", tmp + "/out", "--zips", tmp]), contextlib.redirect_stdout(said):
                return full.main(), said.getvalue()

    def test_a_known_difference_does_not_fail(self):
        failed, said = self.run_all(Old={"files": [["a"], []]}, Same={})
        self.assertFalse(failed, said)
        self.assertIn("known differences: 1, Old", said)
        self.assertIn("IDENTICAL (2 plugins)", said)

    def test_a_known_plugin_may_be_the_same(self):
        self.assertFalse(self.run_all(Old={})[0])

    def test_another_field_or_plugin_fails(self):
        for results in ({"Old": {"files": [["a"], []], "events": [["x"], []]}}, {"New": {"files": [["a"], []]}},
                        {"Old": {"loaded.backend": ["alive", "dead"]}}):
            with self.subTest(results):
                failed, said = self.run_all(**results)
                self.assertTrue(failed)
                self.assertIn(f"DIFFERENT: 1: {next(iter(results))}", said)

    def test_a_release_taken_down_is_counted_and_a_changed_one_fails(self):
        gone = urllib.error.HTTPError("https://x", 404, "Not Found", None, None)  # pyright: ignore[reportArgumentType]
        self.addCleanup(gone.close)
        failed, said = self.run_all(Gone=gone, Same={})
        self.assertFalse(failed, said)
        self.assertIn("no longer published: 1", said)
        self.assertIn("IDENTICAL (1 plugins)", said)
        for nothing in ({"Gone": gone}, {}):
            failed, said = self.run_all(**nothing)
            self.assertTrue(failed, said)
            self.assertNotIn("IDENTICAL", said)
        self.assertTrue(self.run_all(Changed=ValueError("SHA-256 differs"))[0])

    def test_plugins_that_could_not_be_tested_are_never_identical(self):
        refused = urllib.error.HTTPError("https://x", 500, "error", None, None)  # pyright: ignore[reportArgumentType]
        self.addCleanup(refused.close)
        failed, said = self.run_all(X=refused)
        self.assertTrue(failed)
        self.assertNotIn("IDENTICAL", said)


class Kept(unittest.TestCase):
    def test_a_result_is_used_again_only_for_the_same_loaders(self):
        runs = []
        core = [b"one"]

        def test_plugin(plugin, stage, work, folder, zips, tested):
            runs.append(plugin["name"])
            folder.mkdir(exist_ok=True)
            result = {"name": plugin["name"], "tested": tested, "decky": "works", "different": {}, "varies": []}
            (folder / "result.json").write_text(json.dumps(result))
            return result

        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()), \
                mock.patch.multiple(full, LIST=Path(tmp, "list.json"), CORE=Path(__file__), test_plugin=test_plugin,
                                    prepare_stage=lambda stage: (stage / "drl-core").write_bytes(core[0])), \
                mock.patch.object(full.decky_release, "describe", lambda: ""), \
                mock.patch.object(sys, "argv", ["full.py", "--out", tmp + "/out", "--zips", tmp]):
            full.LIST.write_text(json.dumps([{"name": "A", "root": False, "source": "x", "sha256": "0"}]))
            self.assertFalse(full.main() or full.main())
            self.assertEqual(runs, ["A"], "an interrupted run goes on")
            core[0] = b"two"
            self.assertFalse(full.main())
            self.assertEqual(runs, ["A", "A"])


class Repeats(unittest.TestCase):
    def run_with(self, *drl_runs):
        """Decky always answers ALIVE, DeckyReloaded the given results in turn."""
        answers = iter(drl_runs)
        with tempfile.TemporaryDirectory() as tmp:
            plugin = {"name": "X", "version": "1", "sha256": "0"}
            Path(tmp, "0.zip").write_bytes(b"zip")
            with mock.patch.object(full, "run_once", lambda p, loader, *_: ALIVE if loader == "decky" else next(answers)):
                return full.test_plugin(plugin, Path(tmp), Path(tmp), Path(tmp, "out"), Path(tmp), "")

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
        failed_call = "[ERROR]: Method x of P (v1.0) failed!\nTraceback (most recent call last):\n  File \"/p/a.py\"\nKeyError: 1\n"
        self.assertEqual(exceptions(failed_call + self.LOG), ["OSError", "json.JSONDecodeError"])

    def test_the_end_of_deckys_socket_is_no_error(self):
        said = ("Traceback (most recent call last):\n  File \"/media/stage/{}/backend/decky_loader/plugin/sandboxed_plugin.py\", line 193, "
                "in on_new_message\n    data = loads(message)\n  File \"/python/json/decoder.py\", line 363, in raw_decode\n"
                "json.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)\n")
        self.assertEqual(exceptions(said.format("decky") + "Traceback (most recent call last):\n  File \"/p/a.py\"\nKeyError: 1\n"), ["KeyError"])
        self.assertEqual(exceptions(said.format("drl")), ["json.decoder.JSONDecodeError"])

    def test_only_the_plugins(self):
        self.assertEqual(exceptions(self.LOG, "/p/"), ["json.JSONDecodeError"])


@unittest.skipUnless(sys.platform == "linux", "Linux only")
class Run(unittest.TestCase):
    def test_plugins_in_python_and_in_rust_are_the_same_on_both(self):
        missing = [str(p) for p in (full.CORE, RUST_BACKEND) if not p.is_file()]
        if not missing and subprocess.run(["unshare", "--user", "--map-root-user", "--mount", "true"], capture_output=True).returncode:
            missing = ["user namespaces"]
        if missing:
            (self.fail if os.environ.get("DRL_REQUIRE_RUST_BACKEND") else self.skipTest)(f"missing: {', '.join(missing)}")
        with tempfile.TemporaryDirectory(prefix="drl-full-") as tmp:
            stage, work, home = (Path(tmp, name) for name in ("stage", "work", "home"))
            for folder in (stage, work, home):
                folder.mkdir()
            full.prepare_stage(stage)
            prepare(home, host_user())
            for folder, name in (("compat-v1", "DRL Compat V1"), ("compat-rust", "DRL Compat Rust")):
                with self.subTest(name):
                    archive = Path(tmp, folder + ".zip")
                    with zipfile.ZipFile(archive, "w") as z:
                        for path in (home / "plugins" / folder).rglob("*"):
                            if path.is_file():
                                z.write(path, path.relative_to(home / "plugins"))
                    plugin = {"name": name, "version": "1.0.0", "zip": str(archive)}
                    decky, drl = (full.run_once(plugin, loader, stage, work, Path(tmp), 3) for loader in ("decky", "drl"))
                    self.assertEqual(full.verdict(decky), "works", decky)
                    self.assertEqual(full.unintended(decky, drl), {})
            shutil.rmtree(stage)


if __name__ == "__main__":
    unittest.main()
