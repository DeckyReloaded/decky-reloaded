import compat_probe as p


class Plugin:
    async def _main(self):
        p.lifecycle("main")

    async def _unload(self):
        p.lifecycle("unload")

    async def add(self, a, b):
        return a + b
