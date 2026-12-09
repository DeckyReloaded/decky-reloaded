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

    @mock.patch.object(updater, "ON_LINUX", True)
    @mock.patch.object(updater, "ON_ARM64", False)
    @mock.patch.object(updater, "get_keep_systemd_service", lambda: False)
    def test_failed_service_download_changes_nothing(self):
        u = self.make([self.asset("PluginLoader"), self.asset("drl-core")])
        with mock.patch.object(updater, "ClientSession", fake_session(404, b"404: Not Found")):
            with self.assertRaisesRegex(Exception, "service file could not be downloaded"):
                asyncio.run(u.do_update())
        u.download_core.assert_not_awaited()
        u.download_decky_binary.assert_not_awaited()


class DownloadLoader(unittest.TestCase):
    @mock.patch.object(updater, "ON_LINUX", True)
    @mock.patch.object(updater, "get_selinux", lambda: False)
    def test_new_loader_is_not_writable_by_others(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "PluginLoader").write_bytes(b"old")
            u = updater.Updater.__new__(updater.Updater)
            # progress events are fire-and-forget tasks; close them instead of scheduling
            u.context = mock.Mock(ws=mock.Mock(emit=mock.AsyncMock()), loop=mock.Mock(create_task=lambda c: c.close()))
            u.do_restart = mock.AsyncMock()
            modes = []
            with mock.patch.object(updater, "getcwd", lambda: folder), \
                 mock.patch.object(updater, "chmod", lambda p, m, r: modes.append((Path(p).name, m))), \
                 mock.patch.object(updater, "ClientSession", fake_session(200, DATA)):
                asyncio.run(u.download_decky_binary("https://example.invalid/PluginLoader", "v0.1.1", digest=GOOD))
            self.assertEqual((Path(folder) / "PluginLoader").read_bytes(), DATA)
            self.assertEqual(modes, [("PluginLoader", 755)])


def fake_session(status, body):
    class Content:
        async def read(self):
            return body

        async def iter_chunked(self, size):
            yield body

    class Response:
        def __init__(self):
            self.status = status
            self.headers = {"content-length": str(len(body))}
            self.content = Content()

        async def __aenter__(self):
            return self

        async def __aexit__(self, *exc):
            return False

    class Session:
        def __init__(self, *a, **k):
            pass

        async def __aenter__(self):
            return self

        async def __aexit__(self, *exc):
            return False

        def request(self, *a, **k):
            return Response()

    return Session


class ServiceFile(unittest.TestCase):
    UNIT = (Path(__file__).resolve().parents[2] / "dist" / "decky-reloaded.service").read_bytes()

    def test_the_real_unit_passes(self):
        self.assertIn("ExecStart=", updater.check_service_file(self.UNIT, 200))

    def test_error_pages_are_refused(self):
        for status, body in ((404, b"404: Not Found"), (200, b"<html>rate limited</html>"), (500, self.UNIT)):
            with self.assertRaises(Exception):
                updater.check_service_file(body, status)


class TestUrl(unittest.TestCase):
    def test_github_by_default_and_one_test_server_when_set(self):
        with mock.patch.object(updater, "GITHUB_TEST_URL", None):
            self.assertEqual(updater.github_api_url(), "https://api.github.com")
            self.assertEqual(updater.github_raw_url(), "https://raw.githubusercontent.com")
        with mock.patch.object(updater, "GITHUB_TEST_URL", "http://127.0.0.1:8765"):
            self.assertEqual(updater.github_api_url(), "http://127.0.0.1:8765")
            self.assertEqual(updater.github_raw_url(), "http://127.0.0.1:8765")


if __name__ == "__main__":
    unittest.main()
