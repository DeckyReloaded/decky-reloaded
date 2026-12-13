# diff.py's own test: a small backend in Python, and its port in rust-backend/src/bin/diff_fixture.rs.
import json
import os
import subprocess

import decky

SYS = "/sys/class/net/value"


def note(name):
    with open(os.path.join(decky.DECKY_PLUGIN_RUNTIME_DIR, name), "w") as f:
        f.write(name + "\n")


class Plugin:
    async def _main(self):
        note("main.txt")

    async def _unload(self):
        note("unload.txt")

    async def _uninstall(self):
        note("uninstall.txt")

    async def add(self, a, b):
        return a + b

    async def fail(self):
        raise ValueError("failed on purpose")

    async def save(self, key, value):
        path = os.path.join(decky.DECKY_PLUGIN_SETTINGS_DIR, "settings.json")
        with open(path) as f:
            settings = json.load(f)
        settings[key] = value
        with open(path, "w") as f:
            f.write(json.dumps(settings, indent=1, ensure_ascii=False) + "\n")
        os.chmod(path, 0o600)
        return settings

    async def run(self, arg):
        return subprocess.run(["drl-fake-tool", "--value", arg], capture_output=True, text=True).stdout.strip()

    async def read_sys(self):
        with open(SYS) as f:
            return int(f.read())

    async def write_sys(self, value):
        with open(SYS, "w") as f:
            f.write(f"{value}\n")

    async def shout(self, text):
        await decky.emit("shout", text, len(text))
        return True

    async def differs(self):
        return 1
