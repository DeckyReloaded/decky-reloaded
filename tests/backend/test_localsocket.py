"""Plugin socket: the plugin side must stop listening when the loader closes the connection.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import asyncio
import os
import sys
import gc
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader.localplatform.localsocket import TAKE_EVENTS, UnixSocket  # noqa: E402


class ListenAtEof(unittest.TestCase):
    def test_handles_whole_messages_then_returns_at_eof(self):
        received: list[str] = []

        async def on_new_message(line: str):
            received.append(line)

        async def listen():
            sock = UnixSocket()
            sock.on_new_message = on_new_message
            reader = asyncio.StreamReader()
            reader.feed_data(b'{"id": 1}\n{"id": "\xd0')  # cut inside a two-byte character
            reader.feed_eof()
            await sock._listen_for_method_call(reader, None)  # pyright: ignore[reportArgumentType]
            await asyncio.sleep(0)

        # A thread, because the bug was a loop that never yields: asyncio timeouts cannot stop it.
        done = threading.Event()
        threading.Thread(target=lambda: (asyncio.run(listen()), done.set()), daemon=True).start()
        self.assertTrue(done.wait(5), "listener kept looping at EOF")
        self.assertEqual(received, ['{"id": 1}\n'])  # the cut-off one is dropped

    def test_a_waiting_call_is_not_collected(self):
        ended: list[bool] = []

        async def on_new_message(line: str):
            try:
                await asyncio.get_running_loop().create_future()  # only the task itself refers to it
            finally:
                ended.append(True)

        async def run():
            sock = UnixSocket()
            sock.on_new_message = on_new_message
            reader = asyncio.StreamReader()
            reader.feed_data(b'{"id": 1}\n')
            reader.feed_eof()
            await sock._listen_for_method_call(reader, None)  # pyright: ignore[reportArgumentType]
            await asyncio.sleep(0)
            gc.collect()
            self.assertEqual(ended, [])

        asyncio.run(run())


@unittest.skipUnless(hasattr(asyncio, "open_unix_connection"), "Unix sockets")
class Events(unittest.TestCase):
    def test_events_stay_with_the_connection_that_took_them(self):
        async def run():
            sock = UnixSocket()

            async def answer(line: str):
                return "reply to " + line

            await sock.setup_server(answer)
            try:
                core_reader, core = await asyncio.open_unix_connection(sock.socket_addr)
                core.write(TAKE_EVENTS.encode())
                core.write(b"1\n")  # answered, so the line before it was read too
                self.assertEqual(await asyncio.wait_for(core_reader.readline(), 2), b"reply to 1\n")
                # the backend's own connection (uninstall, or a call the core could not take)
                other_reader, other = await asyncio.open_unix_connection(sock.socket_addr)
                other.write(b"2\n")
                self.assertEqual(await asyncio.wait_for(other_reader.readline(), 2), b"reply to 2\n")
                await sock.write_single_line_server("event")
                self.assertEqual(await asyncio.wait_for(core_reader.readline(), 2), b"event\n")
                for writer in (core, other):
                    writer.close()
                    await writer.wait_closed()
            finally:
                assert sock.socket
                sock.socket.close()
                sock.socket.close_clients()
                if os.path.exists(sock.socket_addr):
                    os.unlink(sock.socket_addr)

        asyncio.run(run())


if __name__ == "__main__":
    unittest.main()
