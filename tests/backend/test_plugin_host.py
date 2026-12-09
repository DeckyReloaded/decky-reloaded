"""Shared plugin host: plugin processes are forked from a forkserver that already holds the plugin-side code.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader.plugin import plugin  # noqa: E402


def report(queue):
    queue.put({
        "host": "decky_loader.plugin.host" in sys.modules,
        "sandboxed_plugin": "decky_loader.plugin.sandboxed_plugin" in sys.modules,
        "decky": "decky" in sys.modules,  # reads the plugin's environment: must come from the plugin, not the host
    })


@unittest.skipUnless(sys.platform == "linux", "forkserver is Linux-only here")
class SharedHost(unittest.TestCase):
    def test_plugin_process_starts_with_host_code_loaded(self):
        ctx = plugin._processes  # pyright: ignore[reportPrivateUsage]
        self.assertEqual(ctx.get_start_method(), "forkserver")
        queue = ctx.Queue()
        proc = ctx.Process(target=report, args=(queue,))
        proc.start()
        seen = queue.get(timeout=30)
        proc.join(timeout=10)
        queue.close()
        queue.join_thread()
        self.assertEqual(seen, {"host": True, "sandboxed_plugin": True, "decky": False})


if __name__ == "__main__":
    unittest.main()
