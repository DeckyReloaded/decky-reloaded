import hashlib
import io
import json
import sys
import tempfile
import unittest
import urllib.error
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
if sys.platform == "linux":
    import full
    import plugin_list


def packed(name, **more):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        z.writestr("folder/plugin.json", json.dumps({"name": name, **more}))
    return out.getvalue()


@unittest.skipUnless(sys.platform == "linux", "Linux only")
class PluginList(unittest.TestCase):
    def make(self, answers):
        def get(url):
            answer = answers[url]
            if isinstance(answer, Exception):
                raise answer
            return answer if isinstance(answer, bytes) else json.dumps(answer).encode()

        def fetch(plugin, zips):
            path = zips / f"{plugin['sha256']}.zip"
            path.write_bytes(get(plugin["url"]))
            plugin["zip"] = str(path)

        with tempfile.TemporaryDirectory() as tmp, mock.patch.multiple(plugin_list, get=get, fetch=fetch):
            return plugin_list.make(Path(tmp), {})

    def test_the_newest_stable_release_of_both_lists(self):
        a, b = packed("A", flags=["root"]), packed("B")
        sha = hashlib.sha256(a).hexdigest()
        app = {"id": "b", "name": "b", "repo": "x/b", "asset": {"include": ["decky"], "exclude": ["debug"]}}

        def release(tag, prerelease, *names):
            return {"tag_name": tag, "draft": False, "prerelease": prerelease,
                    "assets": [{"name": n, "browser_download_url": f"https://b/{n}"} for n in names]}
        answers = {
            plugin_list.STORE: [{"name": "A", "versions": [{"name": "1", "hash": "old", "created": "2025"}, {"name": "2", "hash": sha, "created": "2026"}]}],
            plugin_list.HUB: {"apps": [app, {**app, "id": "again", "repo": "x/a"}, {**app, "id": "gone", "repo": "x/gone"},
                                       {**app, "id": next(iter(plugin_list.SKIP)), "repo": "not asked"}]},
            plugin_list.STORE_ZIP.format(sha): a,
            "https://api.github.com/repos/x/b/releases?per_page=30": [release("v3-rc", True, "decky-b.zip"), release("v2", False, "decky-b-debug.zip", "source.zip", "Decky-B.zip")],
            "https://api.github.com/repos/x/a/releases?per_page=30": [release("v9", False, "decky-a.zip")],
            "https://api.github.com/repos/x/gone/releases?per_page=30": [],
            "https://b/Decky-B.zip": b, "https://b/decky-a.zip": packed("A"),
        }
        self.assertEqual(self.make(answers), [
            {"name": "A", "version": "2", "source": "official", "root": True, "url": plugin_list.STORE_ZIP.format(sha), "sha256": sha},
            {"name": "B", "version": "v2", "source": "deckyhub", "root": False, "url": "https://b/Decky-B.zip", "sha256": hashlib.sha256(b).hexdigest()}])

    def test_a_refusal_by_github_does_not_shorten_the_list(self):
        refused = urllib.error.HTTPError("https://api.github.com", 403, "rate limit", None, None)  # pyright: ignore[reportArgumentType]
        self.addCleanup(refused.close)
        app = {"id": "b", "name": "b", "repo": "x/b", "asset": {}}
        with self.assertRaises(urllib.error.HTTPError):
            self.make({plugin_list.STORE: [], plugin_list.HUB: {"apps": [app]},
                       "https://api.github.com/repos/x/b/releases?per_page=30": refused})

    def test_the_list_names_every_plugin_once(self):
        names = [p["name"] for p in json.loads(full.LIST.read_text(encoding="utf-8"))]
        self.assertEqual(len(names), len(set(names)))


if __name__ == "__main__":
    unittest.main()
