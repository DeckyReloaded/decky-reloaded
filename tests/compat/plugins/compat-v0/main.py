import decky_plugin  # noqa: F401  (legacy module name must stay importable)

import compat_probe as p


class Plugin:
    async def _main(self):
        p.lifecycle("main")

    async def _unload(self):
        p.lifecycle("unload")

    async def probe(self):
        result = p.probe(__name__)
        result["self_is_class"] = isinstance(self, type)
        return result

    async def add(self, a, b):
        return a + b

    async def fail(self):
        raise ValueError("compat failure")
