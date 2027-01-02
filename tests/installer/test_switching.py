"""The way to DeckyReloaded and back to Decky Loader, cut off after every change the script makes: a second run finishes, and
Decky Loader's folder is byte for byte what it was. With a change that fails instead, a loader runs afterwards. Also what
`state` tells the installer's window.

Linux only, no root, with the stand-ins of test_installer.py.
"""

import concurrent.futures
import hashlib
import os
import shutil
import stat
import subprocess
import unittest
from pathlib import Path

import test_installer
from test_installer import DECKY, DRL, SHORTCUT, WINDOW_SHORTCUT, Token

CHANGES = ("chown", "cp", "install", "ln", "mkdir", "mv", "rm", "rmdir", "tar", "touch")
# Runs the real program, then counts: at change CUT_AT everything is killed, as with kill -9 of the whole group. Change
# FAIL_AT does nothing and fails.
CUT = """#!/usr/bin/env bash
echo >>"$STUB_STATE/changes"
at="$(wc -l <"$STUB_STATE/changes")"
[ "$at" != "${FAIL_AT:-}" ] || { echo "$*" >"$STUB_STATE/failed-change"; echo "${0##*/}: cannot" >&2; exit 1; }
/usr/bin/"${0##*/}" "$@"
code=$?
[ "$at" != "${CUT_AT:-}" ] || kill -9 0
exit $code
"""


def fingerprint(folder: Path):
    """Everything about every file: content, owner, mode, time and links."""
    found = {}
    for path in [folder, *sorted(folder.rglob("*"))]:
        info = path.lstat()
        content = os.readlink(path) if path.is_symlink() else \
            hashlib.sha256(path.read_bytes()).hexdigest() if stat.S_ISREG(info.st_mode) else ""
        found[str(path.relative_to(folder))] = (info.st_mode, info.st_uid, info.st_gid, info.st_mtime_ns,
                                                info.st_nlink, content)
    return found


class Device(test_installer.InstallerTest):
    """One device; its own tests are in test_installer.py."""

    def __init__(self, decky=True):
        super().__init__("run_script")
        self.setUp()
        self.decky = decky
        if decky:
            self.install_decky()
            self.plugin(self.hb, "a", "Some plugin", "1.0")
            (self.hb / "plugins/a/bin").mkdir()
            (self.hb / "plugins/a/bin/tool").write_bytes(b"\0tool")
            (self.hb / "plugins/a/bin/tool").chmod(0o4755)
            (self.hb / "plugins/a").chmod(0o750)
            (self.hb / "plugins/linked").symlink_to("a")
            (self.hb / "data").symlink_to("/nowhere")
            (self.hb / ".hidden").write_text("x")
            os.link(self.hb / ".hidden", self.hb / "logs.txt")
            os.utime(self.hb / ".hidden", (1, 1))
        else:
            shutil.rmtree(self.hb)
        self.before = fingerprint(self.hb) if decky else None
        self.build(b"one", rescue=True)
        self.local = ["--file", str(self.program), "--python-file", str(self.python)]
        self.serve_token()
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "cut").write_text(CUT)
        (bin_dir / "cut").chmod(0o755)
        for name in CHANGES:
            (bin_dir / name).symlink_to("cut")
        (bin_dir / "sync").symlink_to("/usr/bin/true")

        stub = Path(self.env["DRL_SYSTEMCTL"])
        stub.write_text(stub.read_text() + 'code=$?\n[ -z "${CUT_AT:-}" ] || case "$cmd" in enable|disable|start|stop) '
                        'echo >>"$STUB_STATE/changes"; '
                        '[ "$(wc -l <"$STUB_STATE/changes")" != "$CUT_AT" ] || kill -9 0 ;; esac\nexit $code\n')
        self.env |= {"PATH": f"{bin_dir}:{self.env['PATH']}", "DRL_HEALTH_STEADY": "1"}

    def close(self):
        self.tearDown()

    def cut(self, at, *args):
        """Runs the script and kills it after change `at`; whether it came that far."""
        (self.state / "changes").unlink(missing_ok=True)
        done = subprocess.run(["bash", str(test_installer.SCRIPT), *args], env={**self.env, "CUT_AT": str(at)},
                              capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                              start_new_session=True)
        assert done.returncode in (0, -9), done.stdout + done.stderr
        return done.returncode != 0

    def fail(self, at, *args):
        """Runs the script with change `at` failing: how it ended, or None when it did not come that far."""
        (self.state / "changes").unlink(missing_ok=True)
        done = subprocess.run(["bash", str(test_installer.SCRIPT), *args], env={**self.env, "FAIL_AT": str(at)},
                              capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
        return done if (self.state / "failed-change").exists() else None

    def install_decky_over(self):
        """Decky Loader's own installer, while DeckyReloaded is in use."""
        (self.hb / "services").mkdir()
        (self.hb / "services/PluginLoader").write_bytes(b"decky")
        (self.hb / "services/PluginLoader").chmod(0o755)
        unit = self.root / "etc/systemd/system" / DECKY
        unit.unlink()
        unit.write_text("[Service]\nExecStart=decky\n")
        self.run_stub("disable", "--now", DRL)
        self.run_stub("enable", "--now", DECKY)

    def run_stub(self, *args):
        subprocess.run([self.env["DRL_SYSTEMCTL"], *args], env=self.env, check=True)

    def reboot(self):
        shutil.rmtree(self.state / "active", ignore_errors=True)
        (self.state / "active").mkdir()
        for unit in (DRL, DECKY):
            file = self.root / "etc/systemd/system" / unit
            if (self.state / "enabled" / unit).exists() and file.exists() and not file.is_symlink():
                (self.state / "active" / unit).touch()

    def look(self):
        done = self.run_script("state")
        assert done.returncode == 0 and not done.stderr, done.stderr
        return dict(line.split("=", 1) for line in done.stdout.splitlines())

    def run_well(self, *args):
        done = self.run_script(*args)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        return done.stdout

    def check_running(self):
        self.assertEqual((self.unit_state(DRL), self.unit_state(DECKY)), ((True, True), (False, False)))
        self.assertEqual(self.look()["drl"], "running")
        self.assertEqual((self.drl_dir / "app/drl-core").exists(), True)
        self.assertEqual(self.look()["decky"], "parked" if self.decky else "none")

    def check_back(self):
        """Decky Loader as it was before, and nothing of DeckyReloaded but its plugins and settings."""
        state = self.look()
        self.assertEqual((state["drl"], state["can_go_back"]), ("none", "no"))
        if self.decky:
            self.assertEqual(fingerprint(self.hb), self.before)
            self.assertEqual((state["decky"], self.unit_state(DECKY)), ("running", (True, True)))
            self.assertIn("ExecStart=", (self.root / "etc/systemd/system" / DECKY).read_text())
        else:
            self.assertEqual((state["decky"], self.hb.exists()), ("none", False))
            self.assertEqual([p for p in (self.home / ".steam/steam").iterdir()], [])
        left = [p for folder in ("etc", "var", "opt", "home") for p in (self.root / folder).rglob("*")
                if not p.is_dir() and p != self.root / "etc/systemd/system" / DECKY]
        self.assertEqual(left + list(self.home.glob("homebrew.*")) + list(self.home.glob("homebrew-decky*")), [])
        applications = self.home / ".local/share/applications"
        self.assertEqual(list(applications.iterdir()) if applications.exists() else [], [])


class SwitchingTest(unittest.TestCase):
    def every_cut(self, prepare, work, then, decky=True):
        """`work` cut off at each change on a fresh device, every other time with a restart of the device; `then` finishes."""
        def one(device, at):
            try:
                prepare(device)
                was_cut = device.cut(at, *work(device))
                if was_cut:
                    if at % 2:
                        device.reboot()
                    state = device.look()
                    if decky:  # never without a way out
                        self.assertTrue("running" in (state["drl"], state["decky"]) or state["can_go_back"] == "yes", state)
                    then(device)
                return was_cut
            except AssertionError as error:
                raise AssertionError(f"cut off after change {at}: {error}") from error
        self.each_change(one, decky)

    def every_failure(self, prepare, work, decky=True):
        """`work` with each of its changes failing: a loader runs afterwards, and going back gives Decky Loader's folder back."""
        def one(device, at):
            prepare(device)
            done = device.fail(at, *work(device))
            if done:
                state = device.look()
                told = f"change {at}, {(device.state / 'failed-change').read_text()}{done.stdout}{done.stderr}{state}"
                self.assertIn("running", (state["drl"], state["decky"]), told)
                self.assertEqual(state["drl"] == "running" and state["decky"] == "running", False, told)
                self.assertTrue(done.returncode == 0 or "Error: " in done.stderr or "cannot" in done.stderr, told)
                device.run_well("uninstall")
                self.assertEqual(fingerprint(device.hb), device.before, told)
                self.assertEqual(device.look()["decky"], "running", told)
            return bool(done)
        self.each_change(one, decky)

    def each_change(self, check, decky):
        def one(at):
            device = Device(decky)
            try:
                return check(device, at)
            finally:
                device.close()
        with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
            cuts, first = 0, 1
            while True:
                results = list(pool.map(one, range(first, first + 24)))
                cuts += sum(results)
                if not all(results):
                    break
                first += 24
        self.assertGreater(cuts, 10)

    @staticmethod
    def back(device):
        device.run_well("uninstall")
        device.check_back()

    @staticmethod
    def forth(device):
        device.run_well("install", *device.local)
        device.check_running()
        SwitchingTest.back(device)

    @staticmethod
    def installed(device):
        device.run_well("install", *device.local)

    @staticmethod
    def updated(device):
        device.run_well("install", *device.local)
        device.run_well(*SwitchingTest.update(device))

    @staticmethod
    def update(device):
        device.build(b"two", "python-2", "0.2.0", rescue=True)
        device.local[1], device.local[3] = str(device.program), str(device.python)
        return ["install", *device.local]

    def test_an_install_cut_off(self):
        for then in (self.back, self.forth):
            with self.subTest(then=then.__name__):
                self.every_cut(lambda device: None, lambda device: ["install", *device.local], then)

    def test_going_back_cut_off(self):
        for then in (self.back, self.forth):
            with self.subTest(then=then.__name__):
                self.every_cut(self.installed, lambda device: ["uninstall"], then)

    def test_an_update_cut_off(self):
        for then in (self.back, self.forth):
            with self.subTest(then=then.__name__):
                self.every_cut(self.installed, self.update, then)

    def test_a_switch_of_the_version_cut_off(self):
        for then in (self.back, self.forth):
            with self.subTest(then=then.__name__):
                self.every_cut(self.updated, lambda device: ["rollback"], then)

    def test_a_change_that_fails(self):
        for name, prepare, work in (("install", lambda device: None, lambda device: ["install", *device.local]),
                                    ("update", self.installed, self.update),
                                    ("rollback", self.updated, lambda device: ["rollback"])):
            with self.subTest(name):
                self.every_failure(prepare, work)

    def test_an_install_and_a_removal_without_decky_cut_off(self):
        self.every_cut(lambda device: None, lambda device: ["install", *device.local], self.forth, decky=False)
        self.every_cut(self.installed, lambda device: ["uninstall"], self.back, decky=False)


class StateTest(unittest.TestCase):
    def device(self, decky=True):
        device = Device(decky)
        self.addCleanup(device.close)
        return device

    def test_state(self):
        device = self.device()
        (device.hb / "services/.loader.version").write_text("v4.0.0\n")
        self.assertEqual(device.look(), {"drl": "none", "decky": "running", "can_go_back": "no", "decky_version": "4.0.0"})
        (device.state / "active" / DECKY).unlink()  # it is just off: no switch was cut off
        self.assertEqual((device.look()["decky"], device.look()["can_go_back"]), ("stopped", "no"))
        (device.state / "active" / DECKY).touch()
        everything = fingerprint(device.tmp / "home")
        # as the window asks: the script's text on stdin
        asked = subprocess.run(["bash", "-s", "state"], input=test_installer.SCRIPT.read_text(), env=device.env,
                               capture_output=True, text=True)
        self.assertIn("decky=running\n", asked.stdout)
        self.assertEqual((fingerprint(device.tmp / "home"), device.root.joinpath("var").exists()), (everything, False))
        device.run_well("install", *device.local)
        self.assertEqual(device.look(), {"drl": "running", "decky": "parked", "can_go_back": "yes", "drl_version": "0.1.0",
                                         "decky_version": "4.0.0"})
        device.run_well(*SwitchingTest.update(device))
        self.assertEqual(device.look()["kept_version"], "0.1.0")
        (device.state / "active" / DRL).unlink()
        self.assertEqual(device.look()["drl"], "stopped")

    def test_steps_and_error_codes_for_the_window(self):
        device = self.device()
        device.env["DRL_WINDOW"] = "1"

        def steps(text):
            return [line for line in text.splitlines() if line.startswith("@")]
        self.assertEqual(steps(device.run_well("install", *device.local)), [f"@step {n}/5" for n in range(1, 6)])
        SwitchingTest.update(device)
        device.run_well("install", *device.local)
        self.assertEqual(steps(device.run_well("rollback")), [f"@step {n}/3" for n in range(1, 4)])
        self.assertEqual(steps(device.run_well("uninstall")), [f"@step {n}/3" for n in range(1, 4)])
        device.env["DRL_FREE_KB"] = "1"
        shutil.rmtree(device.home / "homebrew-reloaded")
        done = device.run_script("install", *device.local)
        self.assertEqual((done.returncode, steps(done.stdout)), (1, ["@step 1/5", "@error no-space"]))
        self.assertIn("Error: not enough free space", done.stderr)
        self.assertNotIn("@", self.device().run_well("install", *device.local))

    def test_an_older_folder_is_never_in_the_way(self):
        device = self.device()
        device.run_well("install", *device.local)
        old = device.park("reloaded")
        old.mkdir()
        (old / "mine").write_text("old")
        self.assertEqual(device.look()["can_go_back"], "yes")
        self.assertIn("An older", device.run_well("uninstall"))
        device.check_back()
        [kept] = device.home.glob("homebrew-reloaded-20*")
        self.assertEqual((kept / "mine").read_text(), "old")
        self.assertTrue((old / "plugins/a/plugin.json").exists())

    def test_the_service_file_saved_at_the_install(self):
        """/etc and the rest of /var are gone after a system update, and Decky Loader's folder has no copy."""
        device = self.device()
        shutil.rmtree(device.hb / "services/.systemd")
        device.before = fingerprint(device.hb)
        unit = device.root / "etc/systemd/system" / DECKY
        text = unit.read_text()
        device.run_well("install", *device.local)
        shutil.rmtree(device.root / "etc")
        shutil.rmtree(device.root / "var")
        (device.root / "etc/systemd/system").mkdir(parents=True)
        self.assertEqual({key: device.look()[key] for key in ("drl", "decky", "can_go_back")},
                         {"drl": "none", "decky": "parked", "can_go_back": "yes"})
        device.run_well("uninstall")
        device.check_back()
        self.assertEqual(unit.read_text(), text)

    def test_told_before_the_change_that_decky_cannot_start(self):
        device = self.device()
        device.run_well("install", *device.local)
        (device.park("decky") / "services/PluginLoader").chmod(0o644)
        state = device.look()
        self.assertEqual((state["decky"], state["can_go_back"]), ("parked", "no"))
        self.assertIn("services/PluginLoader is missing", state["why_not"])
        done = device.run_script("uninstall")
        self.assertEqual(done.returncode, 1)
        self.assertIn("run: uninstall --anyway", done.stderr)
        self.assertEqual(device.unit_state(DRL), (True, True))
        device.run_well("uninstall", "--anyway")
        self.assertEqual((device.look()["drl"], device.look()["decky"]), ("none", "stopped"))
        self.assertTrue((device.hb / "services/PluginLoader").exists())

    def test_the_folder_in_use_deleted(self):
        """The loader begins a new ~/homebrew, without its marker, while Decky Loader's waits aside."""
        for then in ("uninstall", "install"):
            with self.subTest(then=then):
                device = self.device()
                device.run_well("install", *device.local)
                shutil.rmtree(device.hb)
                (device.hb / "services").mkdir(parents=True)
                self.assertEqual(device.look(), {"drl": "running", "decky": "parked", "can_go_back": "yes",
                                                 "drl_version": "0.1.0"})
                if then == "install":
                    device.run_well("install", *device.local)
                    device.check_running()
                    self.assertTrue((device.hb / "plugins/a/plugin.json").exists())
                device.run_well("uninstall")
                device.check_back()
                self.assertTrue((device.park("reloaded") / "plugins/a/plugin.json").exists())

    def test_the_folder_in_use_deleted_without_decky(self):
        for then in ("uninstall", "install"):
            with self.subTest(then=then):
                device = self.device(decky=False)
                device.run_well("install", *device.local)
                device.plugin(device.hb, "p", "Mine", "1.0")
                shutil.rmtree(device.hb)
                (device.hb / "settings").mkdir(parents=True)
                (device.hb / "plugins").symlink_to(device.beside / "plugins")
                self.assertEqual(device.look()["drl"], "running")
                if then == "install":
                    self.assertNotIn("Decky Loader's folder", device.run_well("install", *device.local))
                    device.check_running()
                device.run_well("uninstall")
                device.check_back()
                self.assertTrue((device.park("reloaded") / "plugins/p/plugin.json").exists())

    def test_a_python_deleted_half_way_is_not_taken_for_a_whole_one(self):
        device = self.device()
        device.run_well("install", *device.local)
        python = device.root / "opt/decky-reloaded/python-1"
        (python / "lib").mkdir()
        rm = device.tmp / "bin/rm"  # the power goes off after a part of it
        rm.unlink()
        rm.write_text('#!/bin/bash\nfor f; do [ ! -d "$f/python-1" ] || { /usr/bin/rm -r "$f/python-1/bin"; kill -9 0; }; done\n'
                      'exec /usr/bin/rm "$@"\n')
        rm.chmod(0o755)
        done = subprocess.run(["bash", str(test_installer.SCRIPT), "uninstall"], env=device.env, start_new_session=True,
                              capture_output=True, stdin=subprocess.DEVNULL)
        self.assertEqual(done.returncode, -9)
        rm.unlink()
        device.run_well("install", *device.local)
        self.assertTrue((python / "bin/python3.14").exists())
        device.run_well("uninstall")
        device.check_back()

    def test_no_write_through_a_link_in_the_users_folder(self):
        """Any program of the user can put one there, and the script runs as root."""
        device = self.device()
        other = device.tmp / "other"
        other.write_text("mine")
        settings = device.hb / "settings"
        (settings / "loader.json").write_text('{"branch": 1, "a": 2}')
        (settings / "loader.json.drl").symlink_to(other)
        device.before = fingerprint(device.hb)
        device.run_well("install", *device.local)
        self.assertEqual((settings / "loader.json").read_text().split(), ["{", '"a":', "2", "}"])
        (settings / ".drl-trusted.json").symlink_to(other)
        (device.drl_dir / "trusted.json").write_text("{}")
        device.run_well("uninstall")
        device.check_back()
        self.assertEqual(other.read_text(), "mine")
        kept = device.park("reloaded") / "settings/.drl-trusted.json"
        self.assertEqual((kept.is_symlink(), kept.read_text()), (False, "{}"))
        kept.rename(device.tmp / "kept")
        kept.symlink_to(device.tmp / "kept")
        device.run_well("install", *device.local)
        trusted = device.drl_dir / "trusted.json"
        self.assertEqual((trusted.is_symlink(), trusted.read_text()), (False, "{}"))

    def test_an_empty_service_file_is_a_lost_one(self):
        device = self.device()
        unit = device.root / "etc/systemd/system" / DECKY
        text = unit.read_text()
        device.run_well("install", *device.local)
        unit.unlink()
        unit.touch()
        device.run_well("install", *device.local)
        device.run_well("uninstall")
        device.check_back()
        self.assertEqual(unit.read_text(), text)

    def test_decky_does_not_start(self):
        """Nothing of DeckyReloaded goes; trying again works, and so does turning it on again, both without a network."""
        for then in ("uninstall", "rollback"):
            with self.subTest(then=then):
                device = self.device()
                device.run_well("install", *device.local)
                self.addCleanup(setattr, Token, "works", Token.works)
                Token.works = lambda: False
                device.env["DRL_HEALTH_TIMEOUT"] = "1"
                done = device.run_script("uninstall")
                Token.works = lambda: True
                device.env["DRL_HEALTH_TIMEOUT"] = "6"
                self.assertEqual(done.returncode, 1)
                self.assertIn("Error: Decky Loader is back in its place, but it does not start.", done.stderr)
                self.assertIn("uninstall --anyway", done.stderr)
                self.assertNotIn("Done.", done.stdout)
                self.assertTrue((device.drl_dir / "app/drl-core").exists())
                (device.state / "active" / DECKY).unlink()
                state = device.look()
                self.assertEqual((state["drl"], state["decky"], state["can_go_back"], state["kept_version"]),
                                 ("none", "stopped", "yes", "0.1.0"))
                device.run_well(then)
                if then == "rollback":
                    device.check_running()
                    device.run_well("uninstall")
                device.check_back()

    def test_neither_loader_starts(self):
        """Only a version that ran is offered to return to."""
        device = self.device()
        self.addCleanup(setattr, Token, "works", Token.works)
        Token.works = lambda: False
        device.env["DRL_HEALTH_TIMEOUT"] = "1"
        done = device.run_script("install", *device.local)
        self.assertEqual(done.returncode, 1)
        self.assertIn("Decky Loader is back in its place, but it does not start.", done.stderr)
        self.assertNotIn("rollback", done.stderr)
        self.assertNotIn("kept_version", device.look())
        Token.works = lambda: True
        device.run_well("uninstall")
        device.check_back()

    def test_removed_all_the_same_when_decky_does_not_start(self):
        device = self.device()
        device.run_well("install", *device.local)
        self.addCleanup(setattr, Token, "works", Token.works)
        Token.works = lambda: False
        device.env["DRL_HEALTH_TIMEOUT"] = "1"
        self.assertIn("Decky Loader does not start.", device.run_well("uninstall", "--anyway"))
        Token.works = lambda: True
        device.check_back()

    def test_decky_installed_later_keeps_the_folder_it_is_in(self):
        for again in (False, True):  # DeckyReloaded turned on again since
            with self.subTest(again=again):
                device = self.device(decky=False)
                device.run_well("install", *device.local)
                device.install_decky_over()
                if again:
                    device.run_well("install", *device.local)
                    self.assertEqual(device.look()["decky"], "stopped")
                self.assertEqual(device.look()["can_go_back"], "yes")
                device.run_well("uninstall")
                self.assertEqual((device.look()["drl"], device.look()["decky"]), ("none", "running"))
                self.assertTrue((device.hb / "services/PluginLoader").exists())
                self.assertFalse((device.hb / "plugins").is_symlink())

    def test_an_earlier_plugins_left_stays(self):
        device = self.device(decky=False)
        device.run_well("install", *device.local)
        device.plugin(device.beside, "a", "Some plugin", "1.0")
        (device.hb / "plugins").unlink()  # a real folder again, with a plugin that is there already
        device.plugin(device.hb, "a", "Some plugin", "0.9")
        (device.hb / "plugins.left/earlier").mkdir(parents=True)
        device.run_well("install", *device.local)
        self.assertTrue((device.hb / "plugins.left/earlier").is_dir())
        self.assertEqual(len(list(device.hb.glob("plugins.left-*/a/plugin.json"))), 1)

    def test_going_back_twice(self):
        device = self.device()
        device.run_well("install", *device.local)
        device.run_well("uninstall")
        (device.state / "active" / DECKY).unlink()
        self.assertIn("not installed", device.run_well("uninstall"))
        self.assertFalse(device.unit_state(DECKY)[1])  # off since: left off

    def test_the_shortcut_finds_a_copy_that_works(self):
        device = self.device()
        device.run_well("install", *device.local)
        places = device.home / ".local/share/applications"
        self.assertEqual(sorted(p.name for p in places.iterdir()), sorted([SHORTCUT, WINDOW_SHORTCUT]))
        for name, command in ((SHORTCUT, "rescue"), (WINDOW_SHORTCUT, "window")):
            [run] = [line[5:] for line in (places / name).read_text().splitlines() if line.startswith("Exec=")]
            self.assertTrue(run.startswith("bash -c '") and run.endswith("'") and "%" not in run, run)
            code = run[9:-1].replace("exec bash", "exec echo").replace("/var/lib", f"{device.root}/var/lib") \
                .replace("/home/.", f"{device.root}/home/.")

            def shortcut():
                tools = device.tmp / "tools"
                tools.mkdir(exist_ok=True)
                (tools / "kdialog").write_text('#!/bin/sh\necho "$@"\n')
                (tools / "kdialog").chmod(0o755)
                return subprocess.run(["bash", "-c", code], env={**device.env, "PATH": f"{tools}:{device.env['PATH']}"},
                                      stdin=subprocess.DEVNULL, capture_output=True, text=True).stdout
            app = device.drl_dir / "app-a/decky-reloaded.sh"
            text = app.read_text()
            self.assertEqual(shortcut(), f"{device.drl_dir}/app/decky-reloaded.sh {command}\n")
            app.write_text(text[:1000])  # not whole
            self.assertEqual(shortcut(), f"{device.beside}/decky-reloaded.sh {command}\n")
            if command == "window":  # 0.1.0, switched back to, is whole but has no window
                app.write_text(text.replace("cmd_window()", "cmd_none()"))
                self.assertEqual(shortcut(), f"{device.beside}/decky-reloaded.sh window\n")
            app.unlink()
            (device.beside / "decky-reloaded.sh").rename(device.tmp / "away")
            self.assertIn("Decky Loader", shortcut())
            (device.tmp / "away").rename(device.beside / "decky-reloaded.sh")
            app.write_text(text)

    def test_the_window_is_in_the_released_script(self):
        device = self.device()
        released = device.tmp / "released.sh"
        released.write_text(test_installer.SCRIPT.read_text() + "#WINDOW\n"
                            "import sys\nprint('window', sys.flags.isolated, *sys.argv[1:])\n")
        done = subprocess.run(["bash", str(released), "window"], env=device.env, capture_output=True, text=True)
        self.assertEqual((done.returncode, done.stdout), (0, f"window 1 {released}\n"), done.stderr)
        released.write_text(released.read_text() + "sys.exit(3)\n")
        terminal = device.tmp / "bin/konsole"
        terminal.write_text('#!/bin/sh\necho "terminal $*"\n')
        terminal.chmod(0o755)
        done = subprocess.run(["bash", str(released), "window"], env=device.env, capture_output=True, text=True,
                              stdin=subprocess.DEVNULL)
        self.assertIn('terminal -e bash -c bash "$0" menu', done.stdout)
        self.assertTrue(done.stdout.endswith(f"{released}\n"), done.stdout)


def load_tests(loader, _tests, _pattern):
    """Not Device's inherited tests, nor those of the module imported above."""
    return unittest.TestSuite(loader.loadTestsFromTestCase(case) for case in (SwitchingTest, StateTest))


if __name__ == "__main__":
    unittest.main()
