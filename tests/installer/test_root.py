"""The installer for real: as root, with systemd, sudo and a user without a password. It installs into this system (/var/lib,
/opt, /home, /etc) and removes everything again, so it runs only on request, on a machine without any loader:

    sudo DRL_ROOT_TEST=1 python3.14 tests/installer/test_root.py
"""

import os
import re
import shutil
import signal
import subprocess
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from test_installer import DECKY, DRL, SCRIPT, packed, program  # noqa: E402
from test_switching import fingerprint  # noqa: E402

USER = "drltest"
HOME = Path("/home") / USER
WORK = "decky-reloaded-work.service"
PLACES = [Path(p) for p in ("/var/lib/decky-reloaded", "/opt/decky-reloaded", "/home/.decky-reloaded",
                            f"/etc/systemd/system/{DRL}", f"/etc/systemd/system/{DECKY}")]
LOADER = b"""#!/usr/bin/python3
import http.server
class Token(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200); self.end_headers()
    log_message = lambda *_: None
http.server.ThreadingHTTPServer(("127.0.0.1", 1337), Token).serve_forever()
"""


def run(*args, **options):
    return subprocess.run(args, capture_output=True, text=True, **options)


def active(unit):
    return run("systemctl", "is-active", unit).stdout.strip() == "active"


@unittest.skipUnless(os.environ.get("DRL_ROOT_TEST") and os.geteuid() == 0, "changes this system: see the top of the file")
class RootTest(unittest.TestCase):
    def setUp(self):
        taken = [str(p) for p in (*PLACES, HOME) if p.exists()]
        self.assertEqual(taken, [], "not on a machine with a loader")
        self.addCleanup(self.clean)
        subprocess.run(["useradd", "-m", USER], check=True)
        subprocess.run(["passwd", "-d", USER], check=True, stdout=subprocess.DEVNULL)
        Path("/etc/sudoers.d/drltest").write_text(f"{USER} ALL=(ALL) ALL\n")
        self.script = HOME / "decky-reloaded.sh"
        shutil.copy(SCRIPT, self.script)
        (HOME / "program.tar.gz").write_bytes(program(LOADER, rescue=True))
        (HOME / "python-1-x86_64.tar.gz").write_bytes(packed({"bin/python3.14": b"python"}))
        self.install = ("install", "--file", "program.tar.gz", "--python-file", "python-1-x86_64.tar.gz")
        services = HOME / "homebrew/services"
        services.mkdir(parents=True)
        (services / "PluginLoader").write_bytes(LOADER)
        (services / "PluginLoader").chmod(0o755)
        (HOME / "homebrew/plugins/a").mkdir(parents=True)
        (HOME / "homebrew/plugins/a/plugin.json").write_text('{"name": "a"}')
        (HOME / "homebrew/plugins/a").chmod(0o555)
        subprocess.run(["chown", "-R", f"{USER}:{USER}", str(HOME)], check=True)
        subprocess.run(["chown", "-R", "root:root", str(services)], check=True)
        PLACES[-1].write_text(f"[Service]\nExecStart={services}/PluginLoader\n[Install]\nWantedBy=multi-user.target\n")
        subprocess.run(["systemctl", "daemon-reload"], check=True)
        subprocess.run(["systemctl", "enable", "-q", "--now", DECKY], check=True)
        self.before = fingerprint(HOME / "homebrew")

    def clean(self):
        for unit in (WORK, DRL, DECKY):
            run("systemctl", "disable", "--now", unit)
            run("systemctl", "stop", unit)
        for path in PLACES:
            run("rm", "-rf", str(path))
        run("rm", "-rf", "/run/decky-reloaded-work", "/etc/sudoers.d/drltest")
        run("systemctl", "daemon-reload")
        run("systemctl", "reset-failed", DRL, DECKY)
        run("pkill", "-9", "-u", USER)
        run("userdel", "-r", USER)

    def start(self, *args, **env):
        env = {"DRL_WINDOW": "1", "DRL_TEMP_PASSWORD": "yes", **env}
        return subprocess.Popen(["runuser", "-u", USER, "--", "env", "-u", "SUDO_USER", f"HOME={HOME}", *(f"{k}={v}" for k, v in env.items()),
                                 "bash", str(self.script), *args], cwd=HOME, stdin=subprocess.DEVNULL, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)

    def finish(self, process, code=0):
        output = process.communicate(timeout=200)[0]
        self.assertEqual(process.returncode, code, output)
        return output

    def wait(self, ready, seconds=60.0):
        end = time.monotonic() + seconds
        while not ready():
            self.assertLess(time.monotonic(), end, "waited too long")
            time.sleep(0.05)

    def password(self):
        return run("passwd", "-S", USER).stdout.split()[1]

    def assert_no_password(self):
        self.assertEqual((self.password(), (HOME / ".decky-reloaded-password").exists()), ("NP", False))

    def assert_back(self):
        self.assertEqual(fingerprint(HOME / "homebrew"), self.before)
        self.assertTrue(active(DECKY))
        self.assertEqual([str(p) for p in PLACES if p.exists()], [str(PLACES[-1])])
        self.assert_no_password()

    def children(self, pid):
        found = [int(p) for p in run("pgrep", "-P", str(pid)).stdout.split()]
        return [q for p in found for q in (p, *self.children(p))]

    def test_there_and_back_whatever_is_killed(self):
        output = self.finish(self.start(*self.install))
        self.assertEqual(re.findall(r"@step \d/5", output), [f"@step {n}/5" for n in range(1, 6)], output)
        self.assertIn("Temporary password removed", output)
        self.assertTrue(active(DRL))
        self.assert_no_password()
        for number in range(12):  # each process between the user's script and the service, then all of them
            process = self.start("uninstall")
            self.wait(lambda: active(WORK))
            busy = self.start("uninstall", DRL_TEMP_PASSWORD="")
            pids = [process.pid, *self.children(process.pid)]
            names = [Path(f"/proc/{pid}/cmdline").read_bytes()[:60] for pid in pids]
            for pid in pids if number == len(pids) else pids[number:number + 1]:
                os.kill(pid, signal.SIGKILL)
            process.communicate()
            self.wait(lambda: not active(WORK))
            with self.subTest(killed=names[number:number + 1] or "all"):
                self.assert_back()
                busy.communicate()
            if number == len(pids):
                break
            self.finish(self.start(*self.install))
        self.assertGreater(number, 5)

    def test_the_work_itself_is_killed(self):
        self.finish(self.start(*self.install))
        process = self.start("uninstall")
        self.wait(lambda: active(WORK))
        second = self.start("rollback")
        self.assertIn("@error busy", self.finish(second, 1))
        run("systemctl", "kill", "-s", "KILL", WORK)
        self.assertIn("Error: the work stopped before its end", self.finish(process, 1))
        self.assert_no_password()
        self.finish(self.start("uninstall"))
        self.assert_back()

    def test_the_work_before_still_forgets_its_password(self):
        note = HOME / ".decky-reloaded-password"
        subprocess.run(["systemd-run", "--quiet", "--collect", f"--unit={WORK}", "-p",
                        f"ExecStopPost=/bin/sh -c 'sleep 3; passwd -d {USER}; rm -f {note}'", "/bin/true"], check=True)
        self.wait(lambda: run("systemctl", "is-active", WORK).stdout.strip() == "deactivating")
        self.finish(self.start(*self.install))
        self.assertTrue(active(DRL))
        self.assert_no_password()

    def test_ctrl_c_stops_the_work(self):
        process = self.start(*self.install)
        self.wait(lambda: active(DRL))
        os.killpg(process.pid, signal.SIGINT)
        process.communicate(timeout=60)
        self.assertFalse(active(WORK))
        self.assert_no_password()
        self.finish(self.start("uninstall"))
        self.assert_back()

    def test_a_password_left_by_a_power_cut(self):
        self.finish(self.start(*self.install))
        subprocess.run(["chpasswd"], input=f"{USER}:Decky!\n", text=True, check=True)
        (HOME / ".decky-reloaded-password").touch()
        self.finish(self.start("uninstall", DRL_TEMP_PASSWORD=""))
        self.assert_back()

    def test_a_password_of_the_users_own_stays(self):
        """Set after a power cut, where sudo asks for none; and set while the work runs."""
        Path("/etc/sudoers.d/drltest").write_text(f"{USER} ALL=(ALL) NOPASSWD: ALL\n")
        subprocess.run(["chpasswd"], input=f"{USER}:my-own\n", text=True, check=True)
        (HOME / ".decky-reloaded-password").touch()
        process = self.start("install", "--file", "missing", DRL_WINDOW="", DRL_TEMP_PASSWORD="")
        self.assertIn("missing not found", self.finish(process, 1))
        self.assertEqual((self.password(), (HOME / ".decky-reloaded-password").exists()), ("P", False))
        Path("/etc/sudoers.d/drltest").write_text(f"{USER} ALL=(ALL) ALL\n")
        subprocess.run(["passwd", "-d", USER], check=True, stdout=subprocess.DEVNULL)
        process = self.start(*self.install)
        self.wait(lambda: active(DRL))
        subprocess.run(["chpasswd"], input=f"{USER}:my-own\n", text=True, check=True)
        self.assertNotIn("password removed", self.finish(process))
        self.assertEqual((self.password(), (HOME / ".decky-reloaded-password").exists()), ("P", False))

    def test_root_writes_through_no_link_of_the_user(self):
        secret = Path("/etc/drltest-secret")
        secret.write_text("root's")
        secret.chmod(0o600)
        self.addCleanup(secret.unlink)
        settings = HOME / "homebrew/settings"
        settings.mkdir()
        (settings / "loader.json").write_text('{"branch": 1}')  # root's, as Decky Loader leaves it
        (settings / "loader.json.drl").symlink_to(secret)
        subprocess.run(["chown", "-h", f"{USER}:{USER}", str(settings), str(settings / "loader.json.drl")], check=True)
        self.before = fingerprint(HOME / "homebrew")
        self.finish(self.start(*self.install))
        self.assertEqual((settings / "loader.json").read_text().strip(), "{}")
        Path("/var/lib/decky-reloaded/trusted.json").write_text('{"a": 1}')
        (settings / ".drl-trusted.json").symlink_to(secret)
        self.finish(self.start("uninstall"))
        self.assert_back()
        self.assertEqual((secret.read_text(), secret.stat().st_mode & 0o777), ("root's", 0o600))
        kept = HOME / "homebrew-reloaded/settings/.drl-trusted.json"
        self.assertEqual((kept.read_text(), kept.owner()), ('{"a": 1}', USER))
        kept.unlink()
        kept.symlink_to(secret)
        self.finish(self.start(*self.install))
        self.assertFalse(Path("/var/lib/decky-reloaded/trusted.json").exists())
        self.finish(self.start("uninstall"))
        self.assert_back()

    def test_root_runs_only_the_file_it_was_asked_for(self):
        [code] = re.findall(r"^ROOT_START='(.*?)'$", self.script.read_text(), re.MULTILINE | re.DOTALL)
        done = run("bash", "-c", code, "start", str(self.script), "0" * 64 + "  -", "1", "", "uninstall")
        self.assertEqual((done.returncode, "Error: the installer was changed" in done.stdout), (3, True), done)
        self.assertEqual(os.listdir("/run/decky-reloaded-work"), [])
        self.assertEqual(os.stat("/run/decky-reloaded-work").st_mode & 0o777, 0o700)
        self.assertTrue(active(DECKY))


if __name__ == "__main__":
    unittest.main()
