"""The backend's side of the core channel: hello, crash reports and restarts asked by the core.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import asyncio
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader import host_channel  # noqa: E402
from test_plugin_exit import wrapper  # noqa: E402


@unittest.skipUnless(hasattr(asyncio, "open_unix_connection"), "Unix sockets")
class HostChannel(unittest.TestCase):
    def test_reports_a_crash_and_restarts_when_asked(self):
        async def run():
            with tempfile.TemporaryDirectory() as tmp:
                sock = os.path.join(tmp, "host.sock")
                connected: asyncio.Queue[tuple[asyncio.StreamReader, asyncio.StreamWriter]] = asyncio.Queue()
                server = await asyncio.start_unix_server(lambda r, w: connected.put_nowait((r, w)), sock)
                restarted: asyncio.Queue[str] = asyncio.Queue()

                async def on_restart(name: str):
                    restarted.put_nowait(name)

                loads: list[tuple[str, bool]] = []

                async def on_load(folder: str, start: bool):
                    loads.append((folder, start))
                    if folder == "broken":
                        raise KeyError("flags")

                task = asyncio.create_task(host_channel.run(sock, on_restart, on_load))
                reader, writer = await asyncio.wait_for(connected.get(), 2)
                read = lambda: asyncio.wait_for(reader.readline(), 2)  # noqa: E731
                self.assertEqual(json.loads(await read()), {"type": "hello", "protocol": 3})
                self.assertFalse(host_channel.core_takes_calls())
                writer.write(json.dumps({"type": "hello", "protocol": 3}).encode() + b"\n")
                starting = asyncio.create_task(host_channel.core_starts_plugins())

                for id, folder in ((1, "good"), (2, "broken")):
                    writer.write(json.dumps({"type": "load_plugin", "id": id, "folder": folder, "start": True}).encode() + b"\n")
                with self.assertLogs("host-channel", "ERROR"):
                    self.assertEqual(json.loads(await read()), {"type": "done", "id": 1, "error": None})
                    self.assertEqual(json.loads(await read()), {"type": "done", "id": 2, "error": "KeyError: 'flags'"})
                self.assertEqual(loads, [("good", True), ("broken", True)])
                self.assertTrue(host_channel.core_takes_calls())
                self.assertFalse(starting.done())  # the backend's port stays closed until the last plugin
                writer.write(b'{"type": "plugins_started"}\n')
                self.assertTrue(await asyncio.wait_for(starting, 2))

                w = wrapper()
                with self.assertLogs("test-plugin", "ERROR"):
                    await asyncio.wait_for(w._response_listener(), 2)
                self.assertEqual(json.loads(await read()), {"type": "plugin_exited", "name": "Test", "pid": None, "code": None, "expected": False})
                self.assertTrue(w.crashed)

                writer.write(b"not json\n" + json.dumps({"type": "something_newer"}).encode() + b"\n")
                writer.write(json.dumps({"type": "restart_plugin", "name": "Test"}).encode() + b"\n")
                self.assertEqual(await asyncio.wait_for(restarted.get(), 2), "Test")

                # the channel is lost: the backend takes calls again, then reports the running plugins anew
                host_channel.plugin_started("Test", 7, "/tmp/s", "Test (v1)")
                started = {"type": "plugin_started", "name": "Test", "pid": 7, "socket": "/tmp/s", "label": "Test (v1)"}
                self.assertEqual(json.loads(await read()), started)
                writer.close()
                reader, writer = await asyncio.wait_for(connected.get(), 3)
                self.assertFalse(host_channel.core_takes_calls())
                self.assertEqual(json.loads(await read())["type"], "hello")
                writer.write(b'{"type": "hello", "protocol": 2}\n')  # an older core: the backend starts plugins
                self.assertFalse(await asyncio.wait_for(host_channel.core_starts_plugins(), 2))
                self.assertEqual(json.loads(await read()), started)
                host_channel.plugin_exited("Test", 7, 0, True)
                self.assertEqual(json.loads(await read())["pid"], 7)
                self.assertEqual(host_channel._running, {})

                task.cancel()
                writer.close()
                server.close()

        asyncio.run(run())

    def test_without_the_core_reports_go_nowhere(self):
        host_channel.report("plugin_started", name="Test", pid=1)  # no channel: no error
        os.environ.pop("DRL_HOST_SOCKET", None)
        self.assertIsNone(host_channel.socket_path())
        os.environ["DRL_HOST_SOCKET"] = "/x/host.sock"
        self.assertEqual(host_channel.socket_path(), "/x/host.sock")
        self.assertNotIn("DRL_HOST_SOCKET", os.environ)  # plugins started later do not see it


if __name__ == "__main__":
    unittest.main()
