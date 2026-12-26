# A plugin whose backend is a program: this main.py, which Decky imports, runs that program and relays the frontend's calls and events to it. Written for the
# contract test; it does what such a main.py does to a loader: a Plugin whose methods come from __getattr__, a child
# process, and a patch of Decky's socket reader.
#
# Partly adapted from the native plugin shim of David Beall's Decky Loader fork, 0BSD, Copyright (C) 2026 David Beall:
# https://github.com/beallio/decky-loader/blob/507f43a/backend-rust/decky-plugin/shim/main.py
import asyncio
import itertools
import json
import os
import subprocess
import sys
import tempfile

import decky

import compat_probe as p


def _park_at_socket_eof():
    # As the real one does: wait at EOF instead of spinning (SteamDeckHomebrew/decky-loader#975).
    module = sys.modules.get("decky_loader.localplatform.localsocket")
    read = getattr(getattr(module, "UnixSocket", None), "_read_single_line", None)
    if read is None:
        return

    async def read_or_park(self, reader):
        line = await read(self, reader)
        if not line and reader.at_eof():
            await asyncio.get_running_loop().create_future()
        return line

    module.UnixSocket._read_single_line = read_or_park


_park_at_socket_eof()

BACKEND = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bin", "backend")


class Plugin:
    def __init__(self):
        self._process = None
        self._writer = None
        self._ready = asyncio.Event()
        self._pending = {}
        self._ids = itertools.count()

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)

        async def call(*args):
            await self._ready.wait()
            key = str(next(self._ids))
            reply = asyncio.get_running_loop().create_future()
            self._pending[key] = reply
            message = {"type": 0, "method": name, "id": key, "args": list(args)}
            self._writer.write(json.dumps(message).encode() + b"\n")
            await self._writer.drain()
            return await reply

        return call

    async def _main(self):
        p.lifecycle("main")
        folder = tempfile.mkdtemp(prefix="drl-compat-native-")
        socket = os.path.join(folder, "backend.sock")
        self._process = subprocess.Popen([sys.executable, BACKEND], env={**os.environ, "DECKY_PLUGIN_SOCKET": socket})
        while True:
            try:
                reader, self._writer = await asyncio.open_unix_connection(socket)
                break
            except (FileNotFoundError, ConnectionRefusedError):
                await asyncio.sleep(0.05)
        self._ready.set()
        while line := await reader.readline():
            message = json.loads(line)
            if message["type"] == 1:
                reply = self._pending.pop(message["id"])
                if message["success"]:
                    reply.set_result(message["res"])
                else:
                    reply.set_exception(RuntimeError(message["res"]))
            elif message["type"] == 2:
                await decky.emit(message["event"], *message["args"])

    async def _unload(self):
        p.lifecycle("unload")
        if self._process is not None:
            self._process.terminate()
            self._process.wait(5)

    async def _uninstall(self):
        p.lifecycle("uninstall")
