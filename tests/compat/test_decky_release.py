"""scripts/decky_release.py with a stand-in for GitHub."""

import contextlib
import hashlib
import io
import json
import os
import platform
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
import decky_release  # noqa: E402

PROGRAM = b"a loader"


def github(version="v9.8.7", digest=None):
    digest = digest or "sha256:" + hashlib.sha256(PROGRAM).hexdigest()
    files = [{"name": name, "browser_download_url": f"https://files/{name}", "digest": digest}
             for name in ("PluginLoader", "PluginLoader-arm64")]
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        for name, data in (("top/backend/decky_loader/helpers.py", b"x = 1\n"), ("top/README.md", b"no")):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    answers = {"/releases/latest": json.dumps({"tag_name": version, "published_at": "2030-01-02T03:04:05Z", "assets": files}).encode(),
               f"/commits/{version}": b"a" * 40, "/PluginLoader": PROGRAM, "/PluginLoader-arm64": PROGRAM,
               "/tar.gz/" + "a" * 40: out.getvalue()}

    def get(url, accept=""):
        return next(data for end, data in answers.items() if url.endswith(end))
    return get


def offline(url, accept=""):
    raise OSError("no network")


class DeckyRelease(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        patch = mock.patch.object(decky_release, "CACHE", self.tmp / "cache")
        patch.start()
        self.addCleanup(patch.stop)
        decky_release.release.cache_clear()
        self.addCleanup(decky_release.release.cache_clear)

    def asking(self, get):
        return mock.patch.object(decky_release, "get", get)

    def test_the_newest_release_is_asked_for_and_kept_for_an_hour(self):
        with self.asking(github()):
            found = decky_release.release()
        self.assertEqual((found["version"], found["commit"], found["published"]), ("v9.8.7", "a" * 40, "2030-01-02"))
        with self.asking(github("v9.9.0")):
            self.assertEqual(decky_release.release()["version"], "v9.8.7")
            os.utime(self.tmp / "cache/release.json", (0, 0))
            self.assertEqual(decky_release.release()["version"], "v9.8.7", "one run stays with one Decky")
            decky_release.release.cache_clear()
            self.assertEqual(decky_release.release()["version"], "v9.9.0")

    def test_offline_the_last_known_one_is_used_and_without_one_it_says_so(self):
        with self.asking(offline), self.assertRaisesRegex(SystemExit, "cannot ask GitHub"):
            decky_release.release()
        with self.asking(github()):
            decky_release.release()
        os.utime(self.tmp / "cache/release.json", (0, 0))
        decky_release.release.cache_clear()
        said = io.StringIO()
        with self.asking(offline), contextlib.redirect_stderr(said):
            self.assertEqual(decky_release.release()["version"], "v9.8.7")
        self.assertIn("using v9.8.7", said.getvalue())

    def test_a_prerelease_is_never_taken(self):
        with self.asking(github("v9.9.0-pre1")), self.assertRaises(SystemExit):
            decky_release.release()

    def test_a_release_not_reviewed_here_is_named_as_a_possible_cause(self):
        reviewed = self.tmp / "upstream.md"
        with self.asking(github()), mock.patch.object(decky_release, "REVIEWED", reviewed):
            reviewed.write_text("| `v9.8.70` |")
            self.assertIn("may come from a change in Decky", decky_release.describe())
            reviewed.write_text("| `v9.8.7` |")
            self.assertEqual(decky_release.describe(), "compared with Decky Loader v9.8.7 (aaaaaaa, 2030-01-02)")

    def test_the_source_has_the_version_of_the_release(self):
        with self.asking(github()):
            decky_release.source(self.tmp / "decky")
        names = sorted(str(p.relative_to(self.tmp / "decky").as_posix()) for p in (self.tmp / "decky").rglob("*") if p.is_file())
        self.assertEqual(names, ["backend/decky_loader-9.8.7.dist-info/METADATA", "backend/decky_loader/helpers.py"])

    def test_a_program_with_another_checksum_is_refused(self):
        with mock.patch.object(platform, "machine", lambda: "x86_64"):
            with self.asking(github()):
                self.assertEqual(decky_release.loader().read_bytes(), PROGRAM)
            (self.tmp / "cache/release.json").unlink()
            decky_release.release.cache_clear()
            with self.asking(github(digest="sha256:" + "0" * 64)), self.assertRaises(SystemExit):
                decky_release.loader()


if __name__ == "__main__":
    unittest.main()
