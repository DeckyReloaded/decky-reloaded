"""drl-plugin's main.py (the shim) under a stand-in for Decky Loader, with the contract test's backend in Rust.

Needs that backend built for Linux: cargo build --release -p compat-rust-backend --target <cpu>-unknown-linux-musl.
Without it the tests are skipped, unless DRL_REQUIRE_RUST_BACKEND is set (CI and compat.sh).
"""

import asyncio
import fcntl
import importlib.util
import json
import multiprocessing
import os
import platform
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import types
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
BACKEND = REPO / "target" / f"{platform.machine()}-unknown-linux-musl" / "release" / "compat-rust-backend"


class Sandbox:
    """What decky.emit closes over in Decky: SandboxedPlugin, which knows whether the stop is an uninstall."""

    def __init__(self):
        self.uninstalling = False


def fake_decky(log: Path, sandbox: Sandbox) -> types.ModuleType:
    decky = types.ModuleType("decky")
    decky.errors, decky.events = [], []
    decky.logger = types.SimpleNamespace(error=decky.errors.append, info=lambda *a: None)
    decky.DECKY_PLUGIN_LOG = str(log)
    events = decky.events

    def make_emit(plugin):
        async def emit(event, *args):
            events.append((plugin.uninstalling, event, args))
        return emit

    decky.emit = make_emit(sandbox)
    return decky


def load_shim(folder: Path, log: Path, sandbox: Sandbox):
    """A fresh shim in a fresh Decky process: its own import of main.py."""
    sys.modules["decky"] = fake_decky(log, sandbox)
    spec = importlib.util.spec_from_file_location(f"shim_{time.monotonic_ns()}", folder / "main.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Plugin()


def plugin_process(folder: str, log: str):
    asyncio.run(load_shim(Path(folder), Path(log), Sandbox())._main())


def decky_process(method: str, folder: str, log: str):
    """Decky, which starts the plugin's process and is then killed."""
    context = multiprocessing.get_context(method)
    context.Process(target=plugin_process, args=(folder, log)).start()
    context.Process(target=time.sleep, args=(60,)).start()  # another plugin: forked, it keeps the first one's sentinel open
    time.sleep(60)


@unittest.skipUnless(sys.platform == "linux", "Linux only")
class Shim(unittest.TestCase):
    def setUp(self):
        if not BACKEND.exists():
            if os.environ.get("DRL_REQUIRE_RUST_BACKEND"):
                self.fail(f"not built: {BACKEND}")
            self.skipTest(f"not built: {BACKEND}")
        self.tmp = Path(tempfile.mkdtemp(prefix="drl-shim-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.plugin = self.tmp / "plugin"
        (self.plugin / "bin").mkdir(parents=True)
        program = self.plugin / "bin" / f"backend-{platform.machine()}"
        shutil.copy(BACKEND, program)
        program.chmod(0o644)  # as a loader that does not set modes leaves it
        shutil.copy(REPO / "crates" / "drl-plugin" / "shim" / "main.py", self.plugin)
        (self.plugin / "plugin.json").write_text(json.dumps(
            {"name": "Shim Test", "decky_reloaded": {"backend": {platform.machine(): f"bin/backend-{platform.machine()}"}}}))
        self.settings = self.tmp / "settings"
        self.log = self.tmp / "plugin.log"
        self.sandbox = Sandbox()
        env = {"DECKY_PLUGIN_NAME": "Shim Test", "DECKY_PLUGIN_SETTINGS_DIR": str(self.settings),
               "DECKY_PLUGIN_RUNTIME_DIR": str(self.tmp / "data"), "DECKY_PLUGIN_LOG_DIR": str(self.tmp / "logs")}
        (self.tmp / "data").mkdir()
        old = {k: os.environ.get(k) for k in env}
        os.environ.update(env)
        self.addCleanup(lambda: [os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v)
                                 for k, v in old.items()])
        self.lock = Path("/run/drl-plugin/Shim_Test.lock") if os.geteuid() == 0 else self.tmp / "data" / ".drl-backend.lock"

    def shim(self):
        self.addCleanup(sys.modules.pop, "decky", None)
        return load_shim(self.plugin, self.log, self.sandbox)

    def program(self, text):
        """A script in the place of the backend."""
        path = self.plugin / "bin" / f"backend-{platform.machine()}"
        path.write_text(text)
        path.chmod(0o755)

    def steps(self):
        path = self.settings / "lifecycle.log"
        return path.read_text().split() if path.exists() else []

    async def wait_steps(self, want, seconds=12):
        end = time.monotonic() + seconds
        while self.steps() != want and time.monotonic() < end:
            await asyncio.sleep(0.05)
        return self.steps()

    async def wait_backends_gone(self, seconds=12):
        """Every backend this test started has ended: the ones that outlived their shim too."""
        program = str(self.plugin / "bin" / f"backend-{platform.machine()}")
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            alive = []
            for pid in os.listdir("/proc"):
                try:
                    alive += [pid] if pid.isdigit() and os.readlink(f"/proc/{pid}/exe") == program else []
                except OSError:
                    pass
            if not alive:
                return True
            await asyncio.sleep(0.05)
        return False

    @staticmethod
    def kill(plugin, *tasks):
        """Decky's SIGKILL of the shim: its tasks end and the connection to the backend closes."""
        for task in tasks:
            task.cancel()
        plugin._writer.close()

    def test_an_uninstall_ends_when_decky_kills_the_shim_during_unload(self):
        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            self.assertEqual(await p.add(2, 3), 5)
            self.assertTrue(os.access(self.plugin / "bin" / f"backend-{platform.machine()}", os.X_OK),
                            "the shim made the program runnable")
            await p.slow_unload(1000)
            self.sandbox.uninstalling = True
            unload = asyncio.create_task(p._unload())
            await asyncio.sleep(0.3)
            self.kill(p, unload, main)
            # the backend outlives the shim, ends the unload step it began and runs the uninstall step
            steps = await self.wait_steps(["main", "unload", "uninstall"])
            self.assertTrue(await self.wait_backends_gone(), "then it ends")
            self.assertFalse(os.path.exists(os.path.dirname(p._socket)), "and removes the socket's folder")
            self.assertFalse(self.lock.exists(), "and, uninstalled, its lock")
            return steps

        self.assertEqual(asyncio.run(run()), ["main", "unload", "uninstall"])

    def test_the_uninstall_step_comes_after_a_long_unload_step(self):
        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            self.assertEqual(await p.add(1, 2), 3)
            await p.slow_unload(4600)  # longer than the shim waits for it
            self.sandbox.uninstalling = True
            await p._unload()
            self.assertIn("unload step: TimeoutError", sys.modules["decky"].errors[-1], "a timeout is named in the log")
            await p._uninstall()
            self.assertEqual(len(sys.modules["decky"].errors), 1, "the late answer did not end the relay")
            self.kill(p, main)
            steps = await self.wait_steps(["main", "unload", "uninstall"])
            self.assertTrue(await self.wait_backends_gone())
            return steps

        self.assertEqual(asyncio.run(run()), ["main", "unload", "uninstall"])

    def test_a_new_backend_waits_until_the_old_one_ended(self):
        async def run():
            old = self.shim()
            old_main = asyncio.create_task(old._main())
            self.assertEqual(await old.add(1, 1), 2)
            await old.slow_unload(1500)
            unload = asyncio.create_task(old._unload())
            await asyncio.sleep(0.3)
            self.kill(old, unload, old_main)
            started = time.monotonic()
            new = self.shim()
            new_main = asyncio.create_task(new._main())
            self.assertEqual(await new.add(2, 2), 4, "calls wait in the queue, then are answered")
            waited = time.monotonic() - started
            steps = await self.wait_steps(["main", "unload", "main"])
            new_main.cancel()
            new._writer.close()
            await self.wait_steps(["main", "unload", "main", "unload"])
            self.assertTrue(await self.wait_backends_gone())
            return steps, waited

        steps, waited = asyncio.run(run())
        self.assertEqual(steps, ["main", "unload", "main"], "the new backend started after the old one's unload")
        self.assertGreater(waited, 0.8)
        self.assertTrue(self.lock.exists())

    def test_the_backend_writes_to_decky_s_log_for_this_start(self):
        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            with self.assertRaises(RuntimeError):
                await p.fail()
            self.kill(p, main)
            await self.wait_steps(["main", "unload"])
            self.assertTrue(await self.wait_backends_gone())

        asyncio.run(run())
        self.assertIn("failed on purpose", self.log.read_text())
        self.assertFalse((self.tmp / "logs").exists(), "no second log file")


    def test_a_backend_waiting_for_the_lock_ends_when_stopped_or_left_alone(self):
        """A stop, or a shim that is gone (Decky as released sometimes starts twice), ends a backend still waiting for
        the earlier one, before any step."""
        self.lock.parent.mkdir(mode=0o700, exist_ok=True)
        program = self.plugin / "bin" / f"backend-{platform.machine()}"
        program.chmod(0o755)
        env = {**os.environ, "DRL_PLUGIN_SOCKET": str(self.tmp / "waiting.sock")}
        with open(self.lock, "a") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            stopped = subprocess.Popen([program], env=env)
            time.sleep(0.5)
            stopped.send_signal(signal.SIGTERM)
            self.assertEqual(stopped.wait(5), 0, "a stop ends it")
            subprocess.run(["sh", "-c", '"$0" & sleep 0.5', program], env=env, check=True)  # the parent goes
            self.assertTrue(asyncio.run(self.wait_backends_gone(5)), "a backend nobody reads ends")
        self.assertEqual(self.steps(), [], "neither ran a step")
        self.assertFalse((self.tmp / "waiting.sock").exists())

    def test_a_shim_gone_before_it_connected_leaves_no_backend(self):
        program = self.plugin / "bin" / f"backend-{platform.machine()}"
        program.chmod(0o755)
        env = {**os.environ, "DRL_PLUGIN_SOCKET": str(self.tmp / "alone.sock")}
        subprocess.run(["sh", "-c", '"$0" & sleep 0.5', program], env=env, check=True)  # the parent goes
        self.addCleanup(subprocess.run, ["pkill", "-f", str(program)])
        self.assertTrue(asyncio.run(self.wait_backends_gone(5)))
        self.assertEqual(self.steps(), ["main", "unload"], "it ran, then ended as at a stop")

    def test_a_line_over_64_kib_passes(self):
        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            large = "ż" * 1_000_000
            self.assertIs(await asyncio.wait_for(p.emit(large), 10), True)
            self.assertEqual(sys.modules["decky"].events, [(False, "rust_event", (large, "from Rust"))])
            self.assertEqual(await p.add(2, 3), 5, "and the plugin goes on")
            self.kill(p, main)
            self.assertTrue(await self.wait_backends_gone())

        asyncio.run(run())

    def test_calls_are_answered_while_decky_takes_no_more_events(self):
        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            self.assertEqual(await p.add(1, 1), 2)

            async def closed(*_):
                raise ConnectionResetError

            sys.modules["decky"].emit = closed  # Decky closed its side: it is stopping the plugin
            self.assertIs(await asyncio.wait_for(p.emit("x"), 5), True)
            self.kill(p, main)
            self.assertTrue(await self.wait_backends_gone())

        asyncio.run(run())

    def test_calls_to_a_backend_that_ended_say_so_at_once(self):
        self.program("#!/bin/sh\nexit 3\n")

        async def run():
            p = self.shim()
            await asyncio.wait_for(p._main(), 5)
            with self.assertRaisesRegex(RuntimeError, "backend stopped. Restart Decky"):
                await asyncio.wait_for(p.add(1, 1), 2)

        asyncio.run(run())

    def test_a_backend_that_cannot_start_says_why(self):
        manifest = self.plugin / "plugin.json"
        manifest.write_text(json.dumps({"name": "Shim Test", "decky_reloaded": {"backend": {"other": "bin/x"}}}))

        async def run():
            p = self.shim()
            with self.assertRaises(RuntimeError):
                await p._main()
            with self.assertRaisesRegex(RuntimeError, "no backend for this processor"):
                await asyncio.wait_for(p.add(1, 1), 2)

        asyncio.run(run())

    def test_a_backend_that_does_not_serve_in_time_is_not_ready(self):
        self.program("#!/bin/sh\nexec sleep 11\n")

        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            with self.assertRaisesRegex(RuntimeError, "not ready yet"):
                await p.add(1, 1)
            await main

        asyncio.run(run())

    def test_a_backend_killed_with_a_call_unread_answers_it(self):
        self.program(f"#!{sys.executable}\n" + """import os, socket
server = socket.socket(socket.AF_UNIX)
server.bind(os.environ["DRL_PLUGIN_SOCKET"])
server.listen()
connection, _ = server.accept()
connection.recv(1, socket.MSG_PEEK)  # the call is here and stays unread
os._exit(1)
""")

        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            for _ in range(2):  # the call the program never read, and the next one
                with self.assertRaisesRegex(RuntimeError, "backend stopped"):
                    await asyncio.wait_for(p.add(1, 1), 5)
            await main

        asyncio.run(run())

    def test_a_backend_killed_in_the_middle_of_an_answer_answers_it(self):
        self.program(f"#!{sys.executable}\n" + """import os, socket
server = socket.socket(socket.AF_UNIX)
server.bind(os.environ["DRL_PLUGIN_SOCKET"])
server.listen()
connection, _ = server.accept()
connection.recv(1 << 16)
connection.sendall(b'{"type": 1, "id": "0", "su')
os._exit(1)
""")

        async def run():
            p = self.shim()
            main = asyncio.create_task(p._main())
            with self.assertRaisesRegex(RuntimeError, "backend stopped"):
                await asyncio.wait_for(p.add(1, 1), 5)
            await main

        asyncio.run(run())

    def test_a_killed_decky_takes_the_plugin_with_it(self):
        for method in ("fork", "forkserver"):  # the plugin's parent is Decky, or a fork server that outlives it
            with self.subTest(method=method):
                shutil.rmtree(self.settings, True)
                decky = subprocess.Popen([sys.executable, __file__, "--decky", method, self.plugin, self.log],
                                         start_new_session=True)
                try:
                    self.assertEqual(asyncio.run(self.wait_steps(["main"])), ["main"])
                    decky.kill()
                    decky.wait()
                    self.assertTrue(asyncio.run(self.wait_backends_gone(8)))
                    self.assertEqual(self.steps(), ["main", "unload"], "its backend ended as at a stop")
                finally:
                    try:
                        os.killpg(decky.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    decky.wait()


if __name__ == "__main__":
    if sys.argv[1:2] == ["--decky"]:
        decky_process(*sys.argv[2:])
    else:
        unittest.main()
