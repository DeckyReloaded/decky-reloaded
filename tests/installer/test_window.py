"""The installer's window (dist/installer-window.py) with a fake decky-reloaded.sh: no root, nothing installed.

The logic runs everywhere; WindowTest needs GTK 4 and a screen and is skipped without them:
    xvfb-run -s "-screen 0 1280x800x24" /usr/bin/python3 tests/installer/test_window.py
With DRL_SHOTS=<folder> it also saves a picture of every page there.
"""

import importlib.util
import os
import shutil
import signal
import string
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

WINDOW = Path(__file__).resolve().parents[2] / "dist" / "installer-window.py"
SOURCE = WINDOW.read_text()
spec = importlib.util.spec_from_file_location("installer_window", WINDOW)
assert spec
drl = importlib.util.module_from_spec(spec)
exec(compile(SOURCE, WINDOW, "exec"), drl.__dict__)

# `state` answers with the file `state`; an action runs the file `work`, which may change that answer.
FAKE = """#!/usr/bin/env bash
cd "@HERE@"
if [ "$1" = state ]; then cat state; exit; fi
echo "$* window=$DRL_WINDOW temporary=${DRL_TEMP_PASSWORD:-no}" >>calls
. ./work
"""
NOTHING = "drl=none\ndecky=none\ncan_go_back=no\nwhy_not=Decky Loader was not installed\n"
DECKY = "drl=none\ndecky=running\ndecky_version=3.3.1\ncan_go_back=no\n"
BOTH = "drl=running\ndrl_version=0.4.0\ndecky=parked\ndecky_version=3.3.1\nkept_version=0.3.2\ncan_go_back=yes\n"
STOPPED = BOTH.replace("drl=running", "drl=stopped")
ALONE = "drl=running\ndrl_version=0.4.0\ndecky=none\ncan_go_back=no\nwhy_not=Decky Loader was not installed\n"


def wait(until, seconds=10.0):
    end = time.monotonic() + seconds
    while not until():
        if time.monotonic() > end:
            raise AssertionError("waited too long")
        time.sleep(0.02)


class Case(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="drl-window-"))
        self.addCleanup(shutil.rmtree, self.tmp)
        self.script = self.tmp / "decky-reloaded.sh"
        self.script.write_text(FAKE.replace("@HERE@", str(self.tmp)))
        self.fake(DECKY)

    def fake(self, state, work=""):
        (self.tmp / "state").write_text(state)
        (self.tmp / "work").write_text(work)

    def calls(self):
        file = self.tmp / "calls"
        return file.read_text().splitlines() if file.exists() else []


class LogicTest(Case):
    def test_state(self):
        state = drl.read_state(BOTH + "new_key=1\nnonsense\n")
        self.assertEqual((state["drl"], state["drl_version"], state["decky"], state["kept_version"]),
                         ("running", "0.4.0", "parked", "0.3.2"))
        self.assertEqual(state["why_not"], "")
        self.assertEqual(len(drl.read_state(BOTH + f"kept_version={'9' * 400}\n")["kept_version"]), 32)
        for bad in ("", "Usage: ...", "drl=running\n", "drl=perhaps\ndecky=none\n"):
            self.assertIsNone(drl.read_state(bad), bad)

    def test_state_from_the_script(self):
        self.assertEqual(drl.ask_state(self.script.read_text())["decky"], "running")
        self.assertIsNone(drl.ask_state(""))

    def test_screen_for_state(self):
        for text, screen, running in (
                (NOTHING, "install", "now_none"), (DECKY, "install", "now_decky"),
                (DECKY.replace("running", "stopped"), "install", "now_none"),
                (BOTH, "manage", "now_drl"), (ALONE, "manage", "now_drl"),
                (STOPPED, "manage", "now_none"),
                # Decky Loader installed over DeckyReloaded
                ("drl=stopped\ndecky=running\ncan_go_back=yes\n", "manage", "now_decky"),
                # a switch cut off half way
                ("drl=none\ndecky=parked\ncan_go_back=yes\n", "manage", "now_none"),
                ("drl=none\ndecky=stopped\ncan_go_back=yes\n", "manage", "now_none"),
                ("", "trouble", "now_unknown")):
            state = drl.read_state(text)
            self.assertEqual((drl.screen_for(state), drl.running_now(state)), (screen, running), text)

    def test_lines(self):
        progress = drl.Progress()
        for line in ("@kind install", "@step 1/5", "==> Downloading", "@step x/y", "@step 3/5", "@step 1/3",
                     f"@step {'9' * 5000}/5", "Error: first", "noise", "@error no-space",
                     "Error: no space", "==> Report saved: /home/deck/a b.txt"):
            progress.feed(line)
        self.assertEqual((progress.kind, progress.step, progress.steps), ("install", 3, 5))
        self.assertEqual((progress.error, progress.code, progress.report), ("No space", "no_space", "/home/deck/a b.txt"))
        self.assertEqual(progress.result, "failed")  # it never said how it ended
        for lines, result in ((["@exit 0"], "done"), (["@exit 126"], "cancelled"), (["@exit 1"], "failed"),
                              (["@exit 127"], "failed"), (["@step 1/5", "@exit 126"], "failed"),
                              (["Error: no", "@exit 126"], "failed")):
            progress = drl.Progress()
            for line in lines:
                progress.feed(line)
            self.assertEqual(progress.result, result, lines)

    def test_way_to_root(self):
        self.assertEqual(drl.way_to_root("install", "deck NP 2026-01-01 0 99999 7 -1\n"), "temporary")
        self.assertEqual(drl.way_to_root("uninstall", "deck P 2026-01-01 0 99999 7 -1\n"), "desktop")
        self.assertEqual(drl.way_to_root("install", ""), "desktop")  # never a password without a sure answer
        self.assertEqual(drl.way_to_root("report", "deck NP"), "none")

    def test_language(self):
        for env, code in (({"LANG": "pl_PL.UTF-8"}, "pl"), ({"LANG": "de_DE.UTF-8"}, "en"), ({}, "en"),
                          ({"LANG": "en_US.UTF-8", "LANGUAGE": "xx:pl"}, "pl"), ({"LC_ALL": "C", "LANGUAGE": "pl"}, "en"),
                          ({"LC_ALL": "pl_PL", "LANG": "en_US"}, "pl")):
            self.assertEqual(drl.language(env), code, env)

    def test_polish_is_complete(self):
        english, polish = drl.TEXT["en"], drl.TEXT["pl"]
        self.assertEqual(english.keys(), polish.keys())

        def places(text):
            return {name for _, name, _, _ in string.Formatter().parse(text) if name}
        for key, text in english.items():
            if isinstance(text, list):
                self.assertEqual(len(text), len(polish[key]), key)
            else:
                self.assertEqual(places(text), places(polish[key]), key)


class WorkTest(Case):
    def finish(self, work):
        lines = []

        def ended():
            new, running = work.read()
            lines.extend(new)
            return not running
        wait(ended)
        return lines

    def test_run(self):
        self.fake(DECKY, 'echo "==> One"; echo "Error: two" >&2; printf "10%%\\r20%%\\n"; printf "no end"; exit 7')
        work = drl.Work(self.tmp / "log" / "w.log")
        with mock.patch.dict(os.environ, DRL_TEMP_PASSWORD="yes"):  # only the user's yes in the window counts
            work.start(self.script, "update", "install", ["--beta"])
        self.assertEqual(self.finish(work), ["@kind update", "==> One", "Error: two", "20%", "no end", "@exit 7"])
        work.start(self.script, "remove", "uninstall", temporary=True)
        self.assertEqual(self.finish(work)[0], "@kind remove")
        self.assertEqual(self.calls(), ["install --beta window=1 temporary=no", "uninstall window=1 temporary=yes"])

    def test_one_at_a_time(self):
        self.fake(DECKY, "while [ -e work ] && [ ! -e go ]; do sleep 0.05; done")
        work, other = drl.Work(self.tmp / "w.log"), drl.Work(self.tmp / "w.log")
        self.assertFalse(other.is_running())
        work.start(self.script, "install", "install")
        self.assertTrue(other.is_running())
        with self.assertRaises(BlockingIOError):
            other.start(self.script, "uninstall", "uninstall")
        (self.tmp / "go").touch()
        self.assertEqual(self.finish(work), ["@kind install", "", "@exit 0"])

    def test_program_left_behind(self):
        """It still holds the lock, but the script has ended."""
        self.fake(DECKY, "sleep 30 & echo $! >left")
        work = drl.Work(self.tmp / "w.log")
        work.start(self.script, "install", "install")
        self.assertEqual(self.finish(work), ["@kind install", "", "@exit 0"])
        self.addCleanup(os.kill, int((self.tmp / "left").read_text()), signal.SIGKILL)
        self.fake(DECKY, "echo two")
        work.start(self.script, "uninstall", "uninstall")
        self.assertEqual(self.finish(work), ["@kind uninstall", "two", "", "@exit 0"])

    def test_no_folder_for_the_log(self):
        (self.tmp / "file").touch()
        self.assertFalse(drl.Work(self.tmp / "file" / "w.log").is_running())

    def test_killed_script(self):
        self.fake(DECKY, "kill -9 $PPID $$")
        work = drl.Work(self.tmp / "w.log")
        work.start(self.script, "install", "install")
        self.assertEqual(self.finish(work), ["@kind install"])  # no @exit: failed

    def test_killed_window(self):
        """The script goes on to its end, and a new window finds it."""
        self.fake(DECKY, "echo '@step 1/3'; while [ -e work ] && [ ! -e go ]; do sleep 0.05; done; echo '==> Later'; touch end")
        # the program this test has loaded, not the file, which may have changed since
        (self.tmp / "window.py").write_text(SOURCE.rsplit('\nif __name__ == "__main__"', 1)[0] + "\n"
                                            "Work(sys.argv[1]).start(sys.argv[2], 'uninstall', 'uninstall')\n"
                                            "print('started', flush=True); time.sleep(60)")
        with open(self.tmp / "errors", "w+") as errors, \
                subprocess.Popen([sys.executable, self.tmp / "window.py", self.tmp / "w.log", self.script],
                                 stdout=subprocess.PIPE, stderr=errors, start_new_session=True) as window:
            assert window.stdout
            self.assertEqual(window.stdout.readline(), b"started\n", (self.tmp / "errors").read_text())
            os.killpg(window.pid, signal.SIGKILL)
        again = drl.Work(self.tmp / "w.log")
        self.assertTrue(again.is_running())
        (self.tmp / "go").touch()
        self.assertEqual(self.finish(again), ["@kind uninstall", "@step 1/3", "==> Later", "", "@exit 0"])
        self.assertTrue((self.tmp / "end").exists())

    def test_no_window_possible(self):
        env = {key: value for key, value in os.environ.items() if key not in ("DISPLAY", "WAYLAND_DISPLAY")}
        done = subprocess.run([sys.executable, WINDOW], env={**env, "XDG_RUNTIME_DIR": str(self.tmp)}, timeout=30,
                              capture_output=True)
        self.assertEqual(done.returncode, drl.NO_WINDOW)


@unittest.skipUnless(drl.Gtk and drl.Gdk.Display.get_default(), "needs GTK 4 and a screen")
class WindowTest(Case):
    """Clicks through every page."""

    @classmethod
    def setUpClass(cls):
        cls.app = drl.Gtk.Application()
        cls.app.register(None)

    def setUp(self):
        super().setUp()
        self.passwd = "deck P"
        self.online = True
        tools = self.tmp / "bin"
        tools.mkdir()
        (tools / "steamos-session-select").write_text("#!/bin/sh\n")
        (tools / "steamos-session-select").chmod(0o755)
        for patch in (mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": str(self.tmp),
                                                   "PATH": f"{tools}:{os.environ['PATH']}"}),
                      mock.patch.object(drl, "DOUBLE_TAP", 0),
                      mock.patch.object(drl, "passwd_status", lambda: self.passwd),
                      mock.patch.object(drl, "online", lambda: self.online)):
            patch.start()
            self.addCleanup(patch.stop)

    def open(self, state, work="", shot=""):
        self.fake(state, work)
        self.ui = drl.Window(self.app, self.script)
        self.addCleanup(self.ui.window.destroy)
        self.at("install_title" if drl.screen_for(drl.read_state(state)) == "install" else None,
                shot)

    def widgets(self, kind, parent=None):
        child = (parent or self.ui.window).get_first_child()
        while child:
            if isinstance(child, kind):
                yield child
            yield from self.widgets(kind, child)
            child = child.get_next_sibling()

    def title(self):
        return next((w.get_label() for w in self.widgets(drl.Gtk.Label) if w.has_css_class("title")), "")

    def until(self, ready):
        context = drl.GLib.MainContext.default()

        def turn():
            while context.iteration(False):
                pass
            return ready()
        wait(turn)

    def at(self, title, shot=""):
        """Waits for the page; every button on it is big enough."""
        self.until(lambda: self.title() == self.ui.say(title) if title else self.title() != self.ui.words["loading"])
        self.settle()
        # a slow machine shows a page before it gives the buttons their size
        self.until(lambda: all(b.get_width() for b in self.widgets(drl.Gtk.Button) if b.get_mapped()))
        for button in self.widgets(drl.Gtk.Button):
            if button.get_mapped():
                self.assertGreaterEqual(min(button.get_width(), button.get_height()), 48,
                                        (button.get_label(), button.get_width(), button.get_height()))
        # 1280x800 at 150 %, the smallest screen
        self.assertLessEqual(self.ui.window.measure(drl.Gtk.Orientation.HORIZONTAL, -1)[0], 854, self.title())
        self.assertLessEqual(sum(1 for _ in self.widgets(drl.Gtk.Button, self.ui.actions)), 2, self.title())
        if folder := os.environ.get("DRL_SHOTS"):
            window = self.ui.window
            snapshot = drl.Gtk.Snapshot()
            drl.Gtk.WidgetPaintable(widget=window).snapshot(snapshot, window.get_width(), window.get_height())
            name = f"{shot or title or 'manage'}-{drl.language(os.environ)}.png"
            window.get_renderer().render_texture(snapshot.to_node(), None).save_to_png(f"{folder}/{name}")

    def settle(self, seconds=0.15):
        end = time.monotonic() + seconds
        self.until(lambda: time.monotonic() > end)

    def click(self, word):
        text = self.ui.say(word)
        for button in self.widgets(drl.Gtk.Button):
            if text in (button.get_label(), *(w.get_label() for w in self.widgets(drl.Gtk.Label, button))):
                self.assertTrue(button.get_sensitive(), word)
                button.emit("clicked")
                return
        self.fail(f"no button {text!r} on {self.title()!r}")

    def labels(self, parent=None):
        return [w.get_label() for w in self.widgets(drl.Gtk.Label, parent) if w.get_mapped()]

    def says(self, word):
        self.assertIn(self.ui.say(word), self.labels())

    def test_install(self):
        self.open(DECKY, "for n in 1 2 3; do echo \"@step $n/5\"; echo \"==> Part $n\"; done\n"
                         "while [ -e work ] && [ ! -e go ]; do sleep 0.05; done\n"
                         f"cat >state <<<'{BOTH}'")
        self.online = False
        self.click("install")
        self.at("offline_title")
        self.assertEqual(self.calls(), [])
        self.online, self.passwd = True, "deck NP"
        self.click("retry")
        self.at("password_title")
        self.assertEqual(self.calls(), [])
        self.click("password_yes")
        self.until(lambda: self.ui.progress.step == 3)
        self.at("work_install")
        self.says("is_changing")
        self.ui.window.close()
        self.settle()
        self.assertTrue(self.ui.window.get_visible())
        next(self.widgets(drl.Gtk.Expander)).set_expanded(True)
        self.at("work_install", "work_install_details")
        (self.tmp / "go").touch()
        self.at("done_install")
        self.says("way_back")
        self.assertEqual(self.calls(), ["install window=1 temporary=yes"])

    def test_new_device(self):
        self.open(NOTHING, shot="install_new")

    def test_beta(self):
        self.open(DECKY, "exit 1")
        self.click("install_beta")
        self.at("beta_title")
        self.says("beta_2")
        self.assertEqual(self.calls(), [])
        self.click("install_beta")
        self.at("failed_install")
        self.assertEqual(self.calls(), ["install --beta window=1 temporary=no"])

    def test_slow_connection_check(self):
        """Cancelled while it looks for the internet: the answer changes nothing any more."""
        self.open(DECKY)
        with mock.patch.object(drl, "online", lambda: time.sleep(0.5) or True):
            self.click("install")
            self.at("network_check")
            self.click("cancel")
            self.at("install_title")
            self.settle(0.6)
        self.assertEqual((self.title(), self.calls()), (self.ui.words["install_title"], []))

    def test_second_tap(self):
        self.open(BOTH)
        with mock.patch.object(drl, "DOUBLE_TAP", 60):
            self.ui.confirm_leaving()
            self.click("go_back")
            self.settle()
        self.at("back_title")
        self.assertEqual(self.calls(), [])

    def test_go_back(self):
        self.open(BOTH, "echo '@step 2/3'; while [ -e work ] && [ ! -e go ]; do sleep 0.05; done\n"
                        f"cat >state <<<'{DECKY}'; rm decky-reloaded.sh")
        self.online = False  # not needed for this
        self.click("go_back")
        self.at("back_title")
        self.click("cancel")
        self.ui.window.set_focus_visible(True)
        self.at("manage_running", "manage_focus")
        self.click("go_back")
        self.at("back_title")
        self.click("go_back")
        self.until(lambda: self.ui.progress.step == 2)
        self.at("work_uninstall")
        (self.tmp / "go").touch()
        self.at("done_uninstall")
        self.assertEqual(self.ui.state["drl"], "none")  # asked although the script went with DeckyReloaded
        self.assertEqual(self.calls(), ["uninstall window=1 temporary=no"])

    def test_decky_not_back(self):
        """The script says that all went well: the window looks for itself."""
        for after, title, shot in ((DECKY.replace("running", "stopped"), "done_off", ""),
                                   (NOTHING, "failed_uninstall", "failed_not_back"),
                                   ("", "failed_uninstall", "failed_unknown")):
            with self.subTest(title=shot or title):
                self.open(BOTH, f"cat >state <<<'{after}'")
                self.click("go_back")
                self.click("go_back")
                self.at(title, shot)

    def test_remove(self):
        self.open(ALONE, f"cat >state <<<'{NOTHING}'")
        self.at("manage_running", "manage_alone")
        self.click("remove")
        self.at("remove_title")
        self.click("remove")
        self.at("done_remove")

    def test_go_back_not_possible(self):
        self.open(BOTH.replace("can_go_back=yes", "can_go_back=no\nwhy_not=/home/deck/homebrew-reloaded already "
                                                  "exists. Move it away and open the installer again."))
        self.at("manage_running", "manage_blocked")
        self.click("go_back")
        self.at("blocked_title")
        self.fake(BOTH)
        self.click("check_again")
        self.at("manage_running")
        self.says("go_back_text")

    def test_go_back_all_the_same(self):
        self.open(BOTH.replace("can_go_back=yes", "can_go_back=no\nwhy_not=Decky Loader cannot start again."),
                  f"echo Only here: Foo; cat >state <<<'{DECKY.replace('running', 'stopped')}'")
        self.click("go_back")
        self.at("blocked_title")
        self.click("anyway")
        self.at("done_off")
        self.says("details")  # the plugins that Decky Loader does not have
        self.assertEqual(self.calls(), ["uninstall --anyway window=1 temporary=no"])

    def test_decky_does_not_start(self):
        """The version of DeckyReloaded that was in use is still there, also offline."""
        off = "drl=none\ndecky=stopped\ncan_go_back=yes\nkept_version=0.4.0\n"
        self.open(BOTH, f"cat >state <<<'{off}'; echo 'Error: Decky Loader does not start.'; exit 1")
        self.click("go_back")
        self.click("go_back")
        self.at("failed_uninstall", "failed_decky_off")
        self.online = False
        self.fake(off, f"cat >state <<<'{BOTH}'")
        self.click("return")
        self.at("done_install", "done_return")
        self.assertEqual(self.calls()[1:], ["rollback window=1 temporary=no"])

    def test_use_it_again(self):
        """Not running, and no other version is kept: the button turns on the one in use."""
        same = STOPPED.replace("kept_version=0.3.2", "kept_version=0.4.0")
        for state in (same, "drl=none\ndecky=stopped\ncan_go_back=yes\nkept_version=0.4.0\n"):
            self.open(state, f"cat >state <<<'{BOTH}'")
            self.click("return")
            self.at("done_install", "done_return")
        self.open(same, "exit 1")
        self.click("return")
        self.at("failed_return")
        self.open(STOPPED, f"cat >state <<<'{BOTH}'")
        self.click("rollback")
        self.at("rollback_title")
        self.click("rollback_yes")
        self.at("done_rollback")

    def test_install_again(self):
        with mock.patch.dict(os.environ, {"HOME": str(self.tmp)}):
            self.open(DECKY)
            self.says("install_over")
            (self.tmp / "homebrew-reloaded").mkdir()
            self.open(DECKY, shot="install_again")
            self.says("install_again")

    def test_password_window(self):
        self.open(BOTH, "while [ -e work ] && [ ! -e go ]; do sleep 0.05; done; exit 126")
        self.click("update")
        self.at("work_update", "work_password")
        self.says("work_password")
        (self.tmp / "go").touch()
        self.at("manage_running", "manage_cancelled")
        self.says("cancelled")

    def test_failures(self):
        self.open(BOTH, "echo '@step 5/5'; echo '@error not-started'; "
                        "echo 'Error: DeckyReloaded v0.5.0 did not start.'; sed -i s/drl=running/drl=stopped/ state; exit 1")
        self.click("update")
        self.at("failed_update", "failed_stopped")
        self.says("error_not_started")
        self.click("go_back")
        self.at("back_title")
        self.click("cancel")
        self.at("manage_stopped")
        self.fake(BOTH, "echo 'Error: could not reach GitHub.'; exit 1")
        self.click("rollback")
        self.at("rollback_title")
        self.click("rollback_yes")
        self.at("failed_rollback")
        self.says("from_installer")
        self.fake(BOTH, "echo 'no path'")
        self.click("report")
        self.at("failed_report")
        self.fake(BOTH, "echo '==> Report saved: /home/deck/homebrew/logs/report-2026-12-25 12.00.00.txt'")
        self.click("retry")
        self.at("done_report")
        self.click("done")
        self.at("manage_running")

    def test_done(self):
        self.open(BOTH)
        self.click("update")
        self.at("done_update")
        self.ui.home()
        self.at("manage_running")
        self.click("rollback")
        self.click("rollback_yes")
        self.at("done_rollback")

    def test_never_locked(self):
        """No news for long, and an error of the window itself: it can be closed."""
        self.open(BOTH, "while [ -e work ] && [ ! -e go ]; do sleep 0.05; done")
        with mock.patch.object(drl, "QUIET", 0.3):
            self.click("update")
            self.until(lambda: self.ui.quiet)
            self.at("work_update", "work_quiet")
            self.assertTrue(self.ui.window.get_deletable())
        with mock.patch.object(drl.Progress, "feed", side_effect=RuntimeError("broken")), \
                mock.patch.object(drl.traceback, "print_exc"):
            (self.tmp / "go").touch()
            self.at("failed_update", "failed_window")
        self.assertFalse(self.ui.busy)

    def test_gaming_mode(self):
        self.open(BOTH)
        (self.tmp / "bin" / "steamos-session-select").write_text("#!/bin/sh\nexit 1\n")
        self.click("update")
        self.at("done_update")
        self.click("gaming")
        self.until(lambda: self.ui.say("gaming_failed") in self.labels())
        self.at("done_update", "gaming_failed")

    def test_interrupted_switch(self):
        self.open("drl=none\ndecky=parked\ndecky_version=3.3.1\ncan_go_back=yes\n")
        self.at("manage_waiting")

    def test_no_state(self):
        self.script.rename(self.tmp / "away")
        self.open("broken")
        self.at("no_state")
        (self.tmp / "away").rename(self.script)
        self.fake(BOTH)
        self.click("retry")
        self.at("manage_running")

    def test_finds_the_work_of_a_killed_window(self):
        slow = f"echo '@step 1/3'; while [ -e work ] && [ ! -e go ]; do sleep 0.05; done; cat >state <<<'{NOTHING}'"
        self.fake(ALONE, slow)
        work = drl.Work(drl.log_folder() / "installer.log")
        work.start(self.script, "remove", "uninstall")
        self.open(ALONE, slow)
        self.at("work_remove", "found_again")
        self.says("is_changing")
        (self.tmp / "go").touch()
        self.at("done_remove", "found_again_done")
        self.assertFalse(work.is_running())

    def test_crash_at_start(self):
        with mock.patch.object(drl, "Window", side_effect=RuntimeError("broken")), \
                mock.patch.object(drl.traceback, "print_exc"):
            self.assertEqual(drl.main([str(self.script)]), drl.NO_WINDOW)


if __name__ == "__main__":
    unittest.main()
