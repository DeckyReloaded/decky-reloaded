"""The fallback installer reports an install only to the store the plugin came from: Decky's."""

import asyncio
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader import browser  # noqa: E402


class InstallCounter(unittest.TestCase):
    def posted(self, source):
        posts = []

        class Session:
            async def __aenter__(self):
                return self

            async def __aexit__(self, *exc):
                return False

            async def get(self, url, **kwargs):
                return mock.Mock(status=404, text=mock.AsyncMock(return_value=""))  # ends the install after the counter

            async def post(self, url, **kwargs):
                posts.append((url, kwargs.get("headers")))
                return mock.Mock(status=200)

        settings = mock.Mock(getSetting=lambda key, default=None: [] if key == "pluginOrder" else default)
        loader = mock.Mock(ws=mock.Mock(emit=mock.AsyncMock()), watcher=None)
        installer = browser.PluginBrowser("/nowhere", {}, loader, settings)
        installer.find_plugin_folder = lambda name: None
        with mock.patch.object(browser, "ClientSession", Session), self.assertLogs("Browser", "CRITICAL"):
            asyncio.run(installer._install("https://example.invalid/x.zip", "X", "1.0", "", source))
        return posts

    def test_only_plugins_from_the_store_are_counted(self):
        store = "https://plugins.deckbrew.xyz/plugins"
        self.assertEqual(self.posted(store), [(store + "/X/versions/1.0/increment?isUpdate=False", None)])
        for other in (None, "https://example.invalid/plugins.json"):
            self.assertEqual(self.posted(other), [])


if __name__ == "__main__":
    unittest.main()
