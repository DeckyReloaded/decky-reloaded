"""The Python host with real plugin processes; this test is the core.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

try:
    import pwd
    from fcntl import LOCK_EX, LOCK_NB, flock
except ImportError:  # Windows: skipped
    pass

BACKEND = Path(__file__).resolve().parents[2] / "backend"

PLUGIN = """
import asyncio, atexit, importlib.util, multiprocessing, os, signal, sys, time
import decky
from settings import SettingsManager
atexit.register(lambda: print("atexit", file=open(decky.DECKY_PLUGIN_RUNTIME_DIR + "/atexit", "w")))

class Plugin:
    async def probe(self):
        return {"name": __name__, "executable": os.path.basename(sys.executable), "argv": sys.argv[1:],
                "library_path": [os.environ["LD_LIBRARY_PATH"], os.environ["LD_LIBRARY_PATH_ORIG"]],
                "channel": os.environ.get("DRL_HOST_SOCKET"), "plugin": decky.DECKY_PLUGIN_NAME, "drl": os.environ.get("DRL_VERSION"), "decky": os.environ.get("DECKY_VERSION"), "cwd": os.getcwd(),
                "handlers": signal.getsignal(signal.SIGCHLD) == signal.SIG_DFL,
                "program": os.system("true"), "huge_pages": "THP_enabled:\t1" in open("/proc/self/status").read(),
                "memory_back": [h._callback.__name__ for h in asyncio.get_running_loop()._scheduled].count("give_memory_back"), "own_host_module": importlib.util.find_spec("host") is None, "settings": SettingsManager.__name__}
    async def child(self):
        context = multiprocessing.get_context("spawn")
        process = context.Process(target=time.sleep, args=[0])
        process.start()
        process.join(20)
        return process.exitcode
    async def programs(self):
        import subprocess
        with_it = subprocess.Popen(["sleep", "60"])
        apart = subprocess.Popen(["sleep", "60"], start_new_session=True)
        return [with_it.pid, apart.pid]
    async def fail(self):
        raise ValueError("no luck")
    async def unsendable(self):
        return {1, 2}
    async def old_file_name(self):
        return "caf\\udce9.iso"
    async def fail_with_old_file_name(self):
        raise ValueError("caf\\udce9.iso")
    async def not_a_number(self):
        return float("nan")
    async def hang(self):
        time.sleep(60)
    async def crash(self):
        os._exit(7)
    async def _unload(self):
        import subprocess
        with open(decky.DECKY_PLUGIN_RUNTIME_DIR + "/unloaded", "w") as f:
            print(subprocess.Popen(["sleep", "60"]).pid, file=f)
"""


@unittest.skipUnless(hasattr(os, "fork"), "processes are forked")
class ForkHost(unittest.TestCase):
    def setUp(self, homebrew=None, backend=BACKEND, user=True):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.home = homebrew or Path(self.tmp.name) / "homebrew"
        if homebrew is None:
            self.home.mkdir()
        listener = socket.socket(socket.AF_UNIX)
        self.addCleanup(listener.close)
        path = str(Path(self.tmp.name) / "core.sock")
        listener.bind(path)
        listener.listen()
        # the socket first, as under the core: setproctitle looks for the process title next to the first variable
        env = {"DRL_HOST_SOCKET": path, **os.environ, "UNPRIVILEGED_PATH": str(self.home), "PRIVILEGED_PATH": str(self.home),
               "UNPRIVILEGED_USER": pwd.getpwuid(os.getuid()).pw_name}
        env.pop("LD_LIBRARY_PATH", None)
        if not user:
            del env["UNPRIVILEGED_USER"]
        self.log = Path(self.tmp.name) / "log"
        with self.log.open("w") as log:
            self.host = subprocess.Popen([sys.executable, str(backend / "drl_host.py")], env=env, stderr=log)
        self.addCleanup(self.host.wait)
        self.addCleanup(self.host.terminate)  # not killed: that would leave the plugins running
        listener.settimeout(20)
        self.core, _ = listener.accept()
        self.addCleanup(self.core.close)
        self.core.settimeout(20)
        self.lines = self.core.makefile("r", encoding="utf-8")
        self.addCleanup(self.lines.close)
        hello = self.read()
        self.assertEqual((hello["type"], hello["protocol"], hello["python"]), ("hello", 4, sys.version.split()[0]))

    def read(self):
        return json.loads(self.lines.readline())

    def send(self, **msg):
        self.core.sendall(json.dumps(msg).encode() + b"\n")

    def start(self, name, source=PLUGIN, **more):
        folder = self.home / "plugins" / name
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "main.py").write_text(source)
        for kind in ("settings", "data", "logs"):
            (self.home / kind / name).mkdir(parents=True, exist_ok=True)
        self.send(type="start", id=1, name=name, flags=[], file=str(folder / "main.py"), folder=name,
                  plugins=str(folder.parent), version="1.0", author="x", api_version=1, **more)
        started = self.read()
        self.assertEqual((started["type"], started["name"], started["label"]), ("plugin_started", name, f"{name} (v1.0)"))
        return started

    def call(self, started, method, message=None):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(30)
            for _ in range(200):
                try:
                    s.connect(started["socket"])
                    break
                except OSError:
                    time.sleep(0.05)
            s.sendall(json.dumps(message or {"method": method, "args": [], "id": "1"}).encode() + b"\n")
            if message:
                with s.makefile("r", encoding="utf-8") as lines:
                    return json.loads(lines.readline())
            if method in ("hang", "crash"):
                time.sleep(0.3)
                return None
            with s.makefile("r", encoding="utf-8") as lines:
                return json.loads(lines.readline())["res"]

    def test_a_backend_in_rust_takes_the_place_of_the_process(self):
        backend = self.home / "plugins" / "R" / "bin" / "b"
        backend.parent.mkdir(parents=True)
        out = self.home / "data" / "R" / "env"
        # any program stands in for one built from Rust: the core checks that it is one for the device
        backend.write_text(f"#!{sys.executable}\nimport json, os\njson.dump(dict(os.environ, status=open('/proc/self/status').read()), open({str(out)!r}, 'w'))\n")
        backend.chmod(0o644)  # as unpacked: without root nobody makes it a program
        r = self.start("R", backend=str(backend), protocol=1)
        self.assertTrue(r["native"])
        self.assertEqual(self.read(), {"type": "plugin_exited", "name": "R", "pid": r["pid"], "code": 0, "expected": False})
        env = json.loads(out.read_text())
        self.assertEqual((env["DECKY_PLUGIN_NAME"], env["DRL_PLUGIN_SOCKET"], env["DRL_PLUGIN_PROTOCOL"]), ("R", r["socket"], "1"))
        self.assertIn("THP_enabled:\t0", env["status"])
        self.assertRegex(env["DRL_VERSION"], r"^(dev|unknown|\d+\.\d+\.\d+.*)$")  # no "v", unlike DECKY_VERSION

    def test_plugins_run_apart_and_end_when_asked(self):
        a, b = self.start("A"), self.start("B")
        probe = self.call(a, "probe")
        self.assertIsNone(probe.pop("drl"), "Python plugins get Decky's environment only")
        self.assertEqual(probe.pop("decky"), "dev", "from source, as Decky from source")
        self.assertEqual(probe.pop("cwd"), str(self.home / "services"), "Decky's working folder, made when it is missing")
        self.assertEqual(probe, {
            "name": "_", "executable": os.path.basename(sys.executable), "argv": [], "library_path": ["", ""], "channel": None,
            "plugin": "A", "handlers": True, "program": 0, "huge_pages": False, "memory_back": 1, "own_host_module": True, "settings": "SettingsManager"})
        self.assertTrue(Path(f"/proc/{a['pid']}/cmdline").read_text().startswith(f"A ({self.home}/plugins/A/main.py)\0"))
        self.assertEqual(self.call(a, "child"), 0)
        self.send(type="something newer")
        self.send(type="stop", pid=a["pid"])
        self.assertEqual(self.read(), {"type": "plugin_exited", "name": "A", "pid": a["pid"], "code": 0, "expected": True})
        self.assertTrue((self.home / "data/A/unloaded").exists())
        self.assertTrue((self.home / "data/A/atexit").exists())
        self.assertEqual(self.call(b, "probe")["plugin"], "B")
        self.send(type="stop", pid=a["pid"])  # gone: nothing happens, also not to another process with its number
        self.call(b, "crash")
        self.assertEqual(self.read(), {"type": "plugin_exited", "name": "B", "pid": b["pid"], "code": 7, "expected": False})

    def test_a_failed_method_leaves_its_traceback_and_always_an_answer(self):
        started = self.start("A")
        for method, text in [("fail", "no luck"), ("unsendable", "set is not JSON serializable"),
                             ("old_file_name", "can't encode character"), ("fail_with_old_file_name", "caf\\udce9.iso"),
                             ("not_a_number", "not JSON compliant")]:
            answer = self.call(started, method, {"method": method, "args": [], "id": "1"})
            self.assertEqual((answer["success"], answer["id"]), (False, "1"))
            self.assertIn(text, answer["res"])
        log = self.log.read_text()
        self.assertIn("Method fail of A (v1.0) failed!\nTraceback (most recent call last):", log)
        self.assertRegex(log, r'main\.py", line \d+, in fail')

    def test_a_packed_build_tells_plugins_the_decky_it_was_compared_with(self):
        packed = Path(self.tmp.name) / "packed"
        packed.mkdir()
        (packed / "drl_host.py").write_bytes((BACKEND / "drl_host.py").read_bytes())
        (packed / "decky_loader").symlink_to(BACKEND / "decky_loader")
        (packed / "build.json").write_text('{"DECKY_VERSION": "v9.8.7"}')  # scripts/pack.sh writes it
        host = ForkHost()
        self.addCleanup(host.doCleanups)
        host.setUp(backend=packed)
        self.assertEqual(host.call(host.start("A"), "probe")["decky"], "v9.8.7")

    def test_a_stop_right_after_the_start_is_not_lost(self):
        slow = Path(self.tmp.name) / "slow"
        shutil.copytree(BACKEND, slow, ignore=shutil.ignore_patterns("static", "__pycache__"))
        code = (slow / "decky_loader/forkhost.py").read_text(encoding="utf-8")
        first = "            signal.set_wakeup_fd(-1)\n"  # of the plugin's process, which still has the host's handlers here
        self.assertEqual(code.count(first), 1)
        (slow / "decky_loader/forkhost.py").write_text(code.replace(first, f"            __import__('time').sleep(1)\n{first}"),
                                                       encoding="utf-8")
        host = ForkHost()
        self.addCleanup(host.doCleanups)
        host.setUp(backend=slow)
        a = host.start("A")
        host.send(type="stop", pid=a["pid"])
        ended = host.read()
        self.assertEqual((ended["code"], ended["expected"]), (-signal.SIGTERM, True))
        b = host.start("B")  # a plugin is still told to end
        host.call(b, "probe")
        host.send(type="stop", pid=b["pid"])
        self.assertEqual(host.read()["code"], 0)

    def test_a_plugin_that_does_not_end_is_killed(self):
        a = self.start("A")
        self.call(a, "hang")
        asked = time.monotonic()
        self.send(type="stop", pid=a["pid"])
        ended = self.read()
        self.assertEqual((ended["code"], ended["expected"]), (-signal.SIGKILL, True))
        self.assertTrue(4.5 < time.monotonic() - asked < 8)

    def running(self, pid):
        try:
            return Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()[0] != "Z"
        except OSError:
            return False

    def test_programs_a_plugin_leaves_running_end_unless_they_are_apart(self):
        # asked to end: the core says whether its programs end too; after a crash they always do
        for way, ends in (("clean", True), ("stop", False), ("crash", True)):
            with self.subTest(way):
                a = self.start("A")
                with_it, apart = self.call(a, "programs")
                for pid in (with_it, apart):
                    self.addCleanup(lambda pid=pid: self.running(pid) and os.kill(pid, signal.SIGKILL))
                if way == "crash":
                    self.call(a, "crash")
                else:
                    self.send(type="stop", pid=a["pid"], clean=way == "clean")
                self.assertEqual(self.read()["type"], "plugin_exited")
                time.sleep(0.5)
                self.assertEqual((self.running(with_it), self.running(apart)), (not ends, True))
                if way != "crash":  # started by `_unload`: the plugin's own clean-up
                    cleaning = int((self.home / "data/A/unloaded").read_text())
                    self.assertTrue(self.running(cleaning))
                    os.kill(cleaning, signal.SIGKILL)

    def test_one_broken_plugin_does_not_stop_the_others(self):
        self.send(type="start", id=5, name="No file")
        self.assertEqual(self.read(), {"type": "start_failed", "id": 5, "name": "No file", "error": "KeyError: 'flags'"})
        broken = self.start("Broken", "import no_such_module")
        self.assertEqual(self.read(), {"type": "plugin_exited", "name": "Broken", "pid": broken["pid"], "code": 0, "expected": False})
        self.assertEqual(self.call(self.start("A"), "probe")["plugin"], "A")

    def test_plugins_start_only_after_those_of_the_host_before_have_ended(self):
        slow = PLUGIN.replace("        import subprocess\n        with open(", "        time.sleep(1.5)\n        import subprocess\n        with open(")
        self.assertNotEqual(slow, PLUGIN)
        self.call(self.start("A", slow), "probe")
        self.lines.close()
        self.core.close()  # as when the core is killed
        homebrew, second = self.home, ForkHost()
        self.addCleanup(second.doCleanups)
        second.setUp(homebrew)  # until its hello
        self.assertTrue((self.home / "data/A/unloaded").exists())
        self.assertEqual(self.host.wait(10), 0)

    def test_a_home_unlocked_after_the_start_gives_plugins_the_systems_paths_and_the_lock(self):
        # below the user's own home: without UNPRIVILEGED_USER, as in the unit, the user is the one whose home it is in
        with tempfile.TemporaryDirectory(dir=pwd.getpwuid(os.getuid()).pw_dir) as tmp:
            home = Path(tmp) / "home"
            home.write_text("")  # nothing can be made in it yet
            host = ForkHost()
            self.addCleanup(host.doCleanups)
            host.setUp(home / "homebrew", user=False)  # until its hello
            home.unlink()
            (home / "homebrew").mkdir(parents=True)
            source = "import sys\nclass Plugin:\n    async def path(self):\n        return [p for p in sys.path if 'homebrew' not in p]\n"
            paths = [host.call(host.start(name, source), "path") for name in ("A", "B")]
            system = subprocess.check_output(["python3", "-c", "import sys; print(*filter(None, sys.path), sep='\\n')"], env={}, text=True)
            self.assertLessEqual(set(system.split("\n")) - {""}, set(paths[0]))
            self.assertEqual(paths[0], paths[1])
            folder = os.open(home / "homebrew", os.O_RDONLY)
            self.addCleanup(os.close, folder)
            with self.assertRaises(BlockingIOError):
                flock(folder, LOCK_EX | LOCK_NB)
            host.doCleanups()

    def test_plugins_end_with_the_core_and_with_the_host(self):
        for way in ("core", "host"):
            with self.subTest(way):
                if way == "host":
                    self.doCleanups()
                    self.setUp()
                a = self.start("A")
                self.call(a, "probe")
                if way == "core":
                    self.lines.close()
                    self.core.close()
                else:
                    self.host.terminate()
                self.assertEqual(self.host.wait(10), 0)
                self.assertTrue((self.home / "data/A/unloaded").exists())
                with self.assertRaises(ProcessLookupError):
                    os.kill(a["pid"], 0)


if __name__ == "__main__":
    unittest.main()
