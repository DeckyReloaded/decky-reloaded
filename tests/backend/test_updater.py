"""Loader updater: checksums and the core binary. Needs the backend dependencies (tests/compat/requirements.txt).

    python3.14 -W error -m unittest discover -s tests/backend
"""

import asyncio
import hashlib
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader import updater  # noqa: E402

DATA = b"\x7fELF build"
GOOD = "sha256:" + hashlib.sha256(DATA).hexdigest()


class CheckDigest(unittest.TestCase):
    def test_matching_digest_passes(self):
        updater.check_digest(DATA, GOOD, "drl-core")
        updater.check_digest(DATA, GOOD.upper().replace("SHA256:", "sha256:"), "PluginLoader")

    def test_mismatch_raises(self):
        with self.assertRaisesRegex(Exception, "Checksum mismatch for PluginLoader"):
            updater.check_digest(DATA + b"!", GOOD, "PluginLoader")

    def test_missing_digest_only_passes_for_the_loader(self):
        updater.check_digest(DATA, None, "PluginLoader")
        with self.assertRaisesRegex(Exception, "no checksum"):
            updater.check_digest(DATA, None, "drl-core-arm64")


class DoUpdate(unittest.TestCase):
    def make(self, assets):
        u = updater.Updater.__new__(updater.Updater)  # no PluginManager needed for do_update
        u.remoteVer = {"tag_name": "v0.1.0", "prerelease": False, "assets": assets}
        u.repo, u.git_branch = "DeckyReloaded/decky-reloaded", "main"
        u.download_core = mock.AsyncMock()
        u.download_decky_binary = mock.AsyncMock()
        return u

    def asset(self, name):
        return {"name": name, "size": 1, "browser_download_url": f"https://example.invalid/{name}",
                "digest": GOOD}

    @mock.patch.object(updater, "ON_LINUX", True)
    @mock.patch.object(updater, "ON_ARM64", False)
    def test_release_without_core_changes_nothing(self):
        u = self.make([self.asset("PluginLoader")])
        with self.assertRaisesRegex(Exception, "drl-core not found"):
            asyncio.run(u.do_update())
        u.download_core.assert_not_awaited()
        u.download_decky_binary.assert_not_awaited()

    @mock.patch.object(updater, "ON_LINUX", True)
    @mock.patch.object(updater, "ON_ARM64", True)
    @mock.patch.object(updater, "get_keep_systemd_service", lambda: True)  # no unit download in tests
    def test_core_for_the_cpu_comes_before_the_loader(self):
        order = []
        u = self.make([self.asset(n) for n in ("PluginLoader", "drl-core", "PluginLoader-arm64",
                                                "drl-core-arm64")])
        u.download_core.side_effect = lambda a: order.append(a["name"])
        u.download_decky_binary.side_effect = lambda *a, **k: order.append(("loader", k["digest"]))
        asyncio.run(u.do_update())
        self.assertEqual(order, ["drl-core-arm64", ("loader", GOOD)])


if __name__ == "__main__":
    unittest.main()
