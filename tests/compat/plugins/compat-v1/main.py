import decky

import compat_probe as p


class Plugin:
    async def _migration(self):
        p.lifecycle("migration")

    async def _main(self):
        p.lifecycle("main")

    async def _unload(self):
        p.lifecycle("unload")

    async def _uninstall(self):
        p.lifecycle("uninstall")

    async def probe(self):
        return p.probe(__name__)

    async def add(self, a, b):
        return a + b

    async def fail(self):
        raise ValueError("compat failure")

    async def emit_test(self, value):
        await decky.emit("compat_event", value, 2)
        return True
