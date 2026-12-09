"""A disabled plugin is reported as disabled at once: Steam's interface asks for the list again when it reloads.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import asyncio
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader.loader import Loader  # noqa: E402
from decky_loader.utilities import Utilities  # noqa: E402
from test_plugin_exit import wrapper  # noqa: E402


class DisablePlugin(unittest.TestCase):
    def test_the_list_says_disabled(self):
        async def run():
            plugin = wrapper()
            plugin.load_type, plugin.disabled, plugin.stop = 0, False, AsyncMock()
            loader = Loader.__new__(Loader)  # skip __init__: it starts the file watcher
            loader.plugins = {"Test": plugin}
            ws = SimpleNamespace(emit=AsyncMock())
            utilities = Utilities.__new__(Utilities)
            utilities.context = SimpleNamespace(plugin_loader=loader, ws=ws)  # pyright: ignore[reportAttributeAccessIssue]
            utilities.get_setting = AsyncMock(return_value=[])
            utilities.set_setting = AsyncMock()

            await utilities.disable_plugin("Test")

            utilities.set_setting.assert_awaited_once_with("disabled_plugins", ["Test"])
            plugin.stop.assert_awaited_once()
            ws.emit.assert_awaited_once_with("loader/disable_plugin", "Test")
            self.assertEqual([p["disabled"] for p in await loader.get_plugins()], [True])

        asyncio.run(run())


if __name__ == "__main__":
    unittest.main()
