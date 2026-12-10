"""A plugin process that ends on its own: the loader stops reading (no busy loop) and its calls fail, not hang.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import asyncio
import logging
import os
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader.plugin.messages import MethodCallRequest, PluginStopped  # noqa: E402
from decky_loader.plugin.plugin import PluginWrapper  # noqa: E402


class EndedSocket:
    """The loader's side of the socket after the plugin process died: every read returns end of stream."""

    def __init__(self):
        self.active = True
        self.reads = 0

    async def read_single_line(self):
        self.reads += 1
        return ""

    async def close_socket_connection(self):
        self.active = False


def wrapper(stopping=False):
    w = PluginWrapper.__new__(PluginWrapper)  # skip __init__: it reads plugin.json and creates folders
    w.name, w.version, w.passive, w.proc = "Test", None, False, None
    w.log = logging.getLogger("test-plugin")
    w._socket = EndedSocket()  # pyright: ignore[reportAttributeAccessIssue]
    w._method_call_requests = {}
    w._stopping, w._exited, w._listener_task = stopping, False, None
    w.legacy_method_warning = True
    return w


class PluginExit(unittest.TestCase):
    def test_listener_stops_and_pending_call_fails(self):
        async def run():
            w = wrapper()
            request = MethodCallRequest()
            w._method_call_requests[request.id] = request
            with self.assertLogs("test-plugin", "ERROR"):
                await asyncio.wait_for(w._response_listener(), 2)
            self.assertEqual(w._socket.reads, 1)  # pyright: ignore[reportAttributeAccessIssue]
            self.assertFalse(w._socket.active)
            # an error the panel sees (PluginStopped would be discarded and the call would wait forever)
            with self.assertRaisesRegex(Exception, "stopped unexpectedly") as caught:
                await asyncio.wait_for(request.wait_for_result(), 1)
            self.assertNotIsInstance(caught.exception, PluginStopped)
            for call in (w.execute_method("anything"), w.execute_legacy_method("anything", {})):
                with self.assertRaisesRegex(RuntimeError, "stopped unexpectedly"):
                    await call

        asyncio.run(run())

    def test_exit_during_stop_is_not_an_error(self):
        async def run():
            w = wrapper(stopping=True)
            request = MethodCallRequest()
            w._method_call_requests[request.id] = request
            with self.assertNoLogs("test-plugin", "ERROR"):
                await asyncio.wait_for(w._response_listener(), 2)
            self.assertTrue(w._exited)
            with self.assertRaises(PluginStopped):  # unloading: the call is discarded with the panel
                await asyncio.wait_for(request.wait_for_result(), 1)

        asyncio.run(run())

    @unittest.skipIf(sys.platform == "win32", "add_reader needs a selector loop")
    def test_a_process_that_dies_before_its_socket_is_used_is_seen(self):
        async def run():
            w = wrapper()
            w._socket = NeverConnected()  # pyright: ignore[reportAttributeAccessIssue]
            read_end, write_end = os.pipe()
            w.proc = DeadProcess(read_end)  # pyright: ignore[reportAttributeAccessIssue]
            listener = asyncio.create_task(w._response_listener())
            w._watch_process()
            with self.assertLogs("test-plugin", "ERROR"):
                os.close(write_end)  # the process ends
                await asyncio.wait_for(listener, 2)  # the socket is closed, so the listener ends too
            self.assertTrue(w._exited)
            await w._on_process_exit()  # a second notice changes nothing
            os.close(read_end)

        asyncio.run(run())


class NeverConnected:
    """The loader's side of the socket before the first call: nothing to read."""

    def __init__(self):
        self.active = True

    async def read_single_line(self):
        await asyncio.sleep(0.01)
        return None

    async def close_socket_connection(self):
        self.active = False


class DeadProcess:
    def __init__(self, sentinel: int):
        self.sentinel, self.exitcode, self.pid = sentinel, -9, 7

    def join(self, timeout: float | None = None):
        pass


if __name__ == "__main__":
    unittest.main()
