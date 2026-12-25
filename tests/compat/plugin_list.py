"""Makes full-plugins.json, the pinned plugins of the full compatibility test, from the two public lists: Decky's store
and DeckyHub.

    GITHUB_TOKEN=$(gh auth token) python3.14 tests/compat/plugin_list.py [--zips <folder>]

Takes each plugin's newest stable release. It looks into every ZIP for its name and its root flag, so the first time it
downloads all of them, into the folder where full.py keeps them; it runs nothing from them. DeckyHub's plugins need about
a thousand questions to GitHub, more than it answers without a token. Look at the diff before committing.
"""

import argparse
import hashlib
import json
import os
import sys
import urllib.error
import urllib.request
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from full import LIST, fetch  # noqa: E402

STORE = "https://plugins.deckbrew.xyz/plugins"
STORE_ZIP = "https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/{}.zip"
HUB = "https://raw.githubusercontent.com/mazillka/deckyhub-registry/main/registry/apps.json"
SKIP = {"decky-windows-tool": "ships the WinRing0 driver for Windows, which Windows Defender quarantines when the ZIP is read"}


def get(url: str) -> bytes:
    headers = {"User-Agent": "full-compat-test"}
    if url.startswith("https://api.github.com/"):
        headers["Authorization"] = f"Bearer {os.environ['GITHUB_TOKEN']}"
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=120) as response:
        return response.read()


def store_plugin(plugin: dict) -> dict | None:
    if not plugin["versions"]:
        return None
    newest = max(plugin["versions"], key=lambda v: v["created"])
    return {"source": "official", "version": newest["name"], "url": STORE_ZIP.format(newest["hash"]), "sha256": newest["hash"]}


def hub_plugin(app: dict) -> dict | None:
    """The ZIP DeckyHub would install: the newest release, stable ones first, with a file that fits the registry's words."""
    words, without = ([w.lower() for w in app["asset"].get(kind, [])] for kind in ("include", "exclude"))
    tag = (app.get("releaseTagInclude") or "").lower()
    releases = json.loads(get(f"https://api.github.com/repos/{app['repo']}/releases?per_page=30"))
    for release in sorted(releases, key=lambda r: r["prerelease"]):
        if release["draft"] or tag not in release["tag_name"].lower():
            continue
        for asset in release["assets"]:
            name = asset["name"].lower()
            if name.endswith(".zip") and all(w in name for w in words) and not any(w in name for w in without):
                return {"source": "deckyhub", "version": release["tag_name"], "url": asset["browser_download_url"],
                        "sha256": (asset.get("digest") or "").removeprefix("sha256:")}
    return None


def look_inside(path: Path) -> tuple[str, str | None, bool] | None:
    """Name, version and root flag; None: no plugin."""
    with zipfile.ZipFile(path) as z:
        files = {name.split("/")[1]: name for name in reversed(z.namelist()) if name.count("/") == 1}
        if "plugin.json" not in files:
            return None
        plugin, package = (json.loads(z.read(files[name])) if name in files else {} for name in ("plugin.json", "package.json"))
    return plugin["name"], package.get("version"), "root" in (plugin.get("flags") or [])


def pin(found: dict, zips: Path, pinned: dict[str, str]) -> dict | None:
    found["sha256"] = found["sha256"] or pinned.get(found["url"])
    if not found["sha256"]:  # an old release, without a checksum from GitHub
        data = get(found["url"])
        found["sha256"] = hashlib.sha256(data).hexdigest()
        (zips / f"{found['sha256']}.zip").write_bytes(data)
    fetch(found, zips)
    inside = look_inside(Path(found["zip"]))
    if inside is None:
        return None
    name, version, root = inside
    return {"name": name, "version": version or found["version"], "source": found["source"], "root": root,
            "url": found["url"], "sha256": found["sha256"]}


def make(zips: Path, pinned: dict[str, str]) -> list[dict]:
    def one(job) -> dict | None:
        resolve, entry = job
        try:
            found = resolve(entry)
            return pin(found, zips, pinned) if found else None
        except urllib.error.HTTPError as e:
            if e.code in (401, 403, 429):  # the token or the limit: the list would lose plugins that are there
                raise
            print(f"left out: {entry['name']}: {e}", file=sys.stderr)
        except (OSError, ValueError, KeyError, TypeError, AttributeError, zipfile.BadZipFile) as e:
            print(f"left out: {entry['name']}: {type(e).__name__}: {e}", file=sys.stderr)
        return None

    apps = [app for app in json.loads(get(HUB))["apps"] if app["id"] not in SKIP]
    jobs = [(store_plugin, p) for p in json.loads(get(STORE))] + [(hub_plugin, app) for app in apps]
    with ThreadPoolExecutor(8) as pool:
        found = [p for p in pool.map(one, jobs) if p]
    by_name = {p["name"]: p for p in reversed(found)}  # of two with one name the store's, or the first
    return sorted(by_name.values(), key=lambda p: (p["source"] != "official", p["name"]))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--zips", type=Path, default=Path.home() / ".cache/drl-full-zips")
    args = ap.parse_args()
    if not os.environ.get("GITHUB_TOKEN"):
        sys.exit("set GITHUB_TOKEN: GitHub answers only 60 questions an hour without one")
    args.zips.mkdir(parents=True, exist_ok=True)
    before = json.loads(LIST.read_text(encoding="utf-8"))
    plugins = make(args.zips, {p["url"]: p["sha256"] for p in before})
    LIST.write_text("[\n" + ",\n".join(json.dumps(p, ensure_ascii=False) for p in plugins) + "\n]\n", encoding="utf-8", newline="\n")
    print(f"{len(plugins)} plugins ({len(before)} before)")


if __name__ == "__main__":
    main()
