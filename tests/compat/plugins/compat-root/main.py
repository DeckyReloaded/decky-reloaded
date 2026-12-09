import compat_probe as p


class Plugin:
    async def _main(self):
        p.lifecycle("main")

    async def _unload(self):
        p.lifecycle("unload")

    async def probe(self):
        return p.probe(__name__)
