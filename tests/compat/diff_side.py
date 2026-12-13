"""One side of diff.py, run inside its sandbox: a backend in Python as Decky Loader runs it, or one in Rust as the
loader speaks to it (docs/design/rust-plugins.md, protocol 1). Writes the answers and events as JSON.

    diff_side.py python <plugin folder> <steps.json> <answers.json>
    diff_side.py rust <backend binary> <steps.json> <answers.json>
"""

import asyncio
import importlib.util
import itertools
import json
import logging
import os
import subprocess
import sys
import tempfile
import types


def plain(value):
    """As the loader sends it to the panel: through JSON."""
    try:
        return json.loads(json.dumps(value))
    except (TypeError, ValueError) as e:
        return f"<not JSON: {e}>"


class Python:
    def __init__(self, folder: str):
        self.events = []
        decky = types.ModuleType("decky")
        for key, value in os.environ.items():
            if key.startswith("DECKY_"):
                setattr(decky, key, value)
        decky.HOME, decky.USER = os.environ.get("HOME", ""), os.environ.get("DECKY_USER", "")
        decky.DECKY_PLUGIN_LOG = os.path.join(os.environ["DECKY_PLUGIN_LOG_DIR"], "plugin.log")
        handler = logging.FileHandler(decky.DECKY_PLUGIN_LOG)
        handler.setFormatter(logging.Formatter("[%(asctime)s][%(levelname)s]: %(message)s"))
        decky.logger = logging.getLogger(os.environ["DECKY_PLUGIN_NAME"])
        decky.logger.addHandler(handler)
        decky.logger.setLevel(logging.INFO)

        async def emit(event, *args):
            self.events.append([event, plain(list(args))])

        decky.emit = emit
        sys.modules["decky"] = sys.modules["decky_plugin"] = decky
        sys.path[:0] = [folder, os.path.join(folder, "py_modules")]
        os.chdir(folder)
        spec = importlib.util.spec_from_file_location("main", os.path.join(folder, "main.py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        self.plugin = module.Plugin()
        self.main = None

    async def start(self):
        if hasattr(self.plugin, "_migration"):
            await self.plugin._migration()
        if hasattr(self.plugin, "_main"):
            self.main = asyncio.create_task(self.plugin._main())
        await asyncio.sleep(0)

    async def call(self, method, args):
        try:
            return {"ok": True, "res": plain(await getattr(self.plugin, method)(*args))}
        except Exception as e:  # what Decky sends the panel: the text of the exception
            return {"ok": False, "res": str(e)}

    async def lifecycle(self, step):
        handler = getattr(self.plugin, f"_{step}", None)
        if handler is not None:
            await handler()
        return {"ok": True, "res": None}

    async def stop(self):
        if self.main is not None:
            self.main.cancel()
            await asyncio.gather(self.main, return_exceptions=True)


class Rust:
    def __init__(self, binary: str):
        self.binary, self.events, self.pending, self.ids = binary, [], {}, itertools.count()
        self.socket = os.path.join(tempfile.mkdtemp(prefix="drl-diff-"), "backend.sock")

    async def start(self):
        self.process = subprocess.Popen([self.binary], env={**os.environ, "DRL_PLUGIN_SOCKET": self.socket})
        for _ in range(200):
            try:
                reader, self.writer = await asyncio.open_unix_connection(self.socket)
                break
            except (FileNotFoundError, ConnectionRefusedError):
                await asyncio.sleep(0.05)
        else:
            raise RuntimeError("the backend did not serve its socket")
        self.writer.write(b'{"events": true}\n')
        self.reader = asyncio.create_task(self.read(reader))

    async def read(self, reader):
        while line := await reader.readline():
            message = json.loads(line)
            if message.get("type") == 1 and message.get("id") in self.pending:
                self.pending.pop(message["id"]).set_result(message)
            elif message.get("type") == 2:
                self.events.append([message["event"], message["args"]])

    async def send(self, message):
        key = str(next(self.ids))
        reply = asyncio.get_running_loop().create_future()
        self.pending[key] = reply
        self.writer.write(json.dumps({**message, "id": key}).encode() + b"\n")
        await self.writer.drain()
        return await reply

    async def call(self, method, args):
        reply = await self.send({"method": method, "args": args})
        return {"ok": reply["success"], "res": reply["res"]}

    async def lifecycle(self, step):
        await self.send({"lifecycle": step})
        return {"ok": True, "res": None}

    async def stop(self):
        self.writer.close()  # as the loader going away: the backend ends its steps and exits
        for _ in range(300):
            if self.process.poll() is not None:
                break
            await asyncio.sleep(0.05)
        else:
            self.process.kill()
            raise RuntimeError("the backend did not end within 15 s of the close")
        await asyncio.gather(self.reader, return_exceptions=True)


async def run_step(side, step):
    if "call" in step:
        return await side.call(step["call"], step.get("args", []))
    if "lifecycle" in step:
        return await side.lifecycle(step["lifecycle"])
    if "parallel" in step:
        return await asyncio.gather(*(run_step(side, s) for s in step["parallel"]))
    if "sleep" in step:
        await asyncio.sleep(step["sleep"])
        return None
    raise ValueError(f"unknown step {step}")


async def main():
    kind, target, steps_file, out_file = sys.argv[1:5]
    with open(steps_file) as f:
        steps = json.load(f)
    side = Python(target) if kind == "python" else Rust(target)
    await side.start()
    answers = [await run_step(side, step) for step in steps]
    await side.stop()
    with open(out_file, "w") as f:
        json.dump({"answers": answers, "events": side.events}, f)


if __name__ == "__main__":
    asyncio.run(main())
