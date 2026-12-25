#!/usr/bin/env python3
"""The newest stable Decky Loader release: the only place that says which Decky this repository is compared with.

    python3 scripts/decky_release.py version|commit     e.g. v1.2.3
    python3 scripts/decky_release.py loader             its released program for this machine, checked; prints the path
    python3 scripts/decky_release.py source <folder>    its backend (<folder>/backend), as the version of that release
    python3 scripts/decky_release.py fetch              downloads what the others need, for a run without a network

GitHub is asked at most once an hour. The answer and the files are kept in ~/.cache/drl-decky (or DRL_DECKY_CACHE) and
used, with a warning, when GitHub cannot be reached. GITHUB_TOKEN, when set, avoids the low limit for unnamed requests.
Standard library only.
"""

import functools
import hashlib
import http.client
import json
import os
import platform
import re
import sys
import tarfile
import time
import urllib.request
from pathlib import Path

NAME = "SteamDeckHomebrew/decky-loader"
API = f"https://api.github.com/repos/{NAME}"
CACHE = Path(os.environ.get("DRL_DECKY_CACHE") or Path.home() / ".cache/drl-decky")
FRESH = 3600
REVIEWED = Path(__file__).resolve().parents[1] / "docs/upstream.md"


def get(url: str, accept: str = "*/*") -> bytes:
    headers = {"User-Agent": "decky-reloaded-tests", "Accept": accept}
    if url.startswith(API) and os.environ.get("GITHUB_TOKEN"):
        headers["Authorization"] = f"Bearer {os.environ['GITHUB_TOKEN']}"
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=120) as response:
        return response.read()


def keep(path: Path, data: bytes) -> None:
    """Whole or not at all, also when two runs write it at once."""
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_name(f"{path.name}.{os.getpid()}.part")
    part.write_bytes(data)
    part.replace(path)


def newest() -> dict:
    latest = json.loads(get(f"{API}/releases/latest"))  # GitHub leaves out prereleases and drafts
    version = latest["tag_name"]
    commit = get(f"{API}/commits/{version}", "application/vnd.github.sha").decode()
    if not re.fullmatch(r"v\d+\.\d+\.\d+", version) or not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError(f"unexpected release {version!r} at {commit[:60]!r}")
    files = {a["name"]: {"url": a["browser_download_url"], "digest": a.get("digest")} for a in latest["assets"]}
    return {"version": version, "commit": commit, "published": latest["published_at"][:10], "files": files}


@functools.cache  # one answer for a whole run, also when a release comes out in the middle of it
def release() -> dict:
    """{version, commit, published, files: {name: {url, digest}}}"""
    kept = CACHE / "release.json"
    if kept.exists() and 0 <= time.time() - kept.stat().st_mtime < FRESH:
        return json.loads(kept.read_text(encoding="utf-8"))
    try:
        found = newest()
    except (OSError, http.client.HTTPException, ValueError, KeyError, TypeError) as e:
        if not kept.exists():
            raise SystemExit(f"cannot ask GitHub for the newest Decky Loader ({e}), and no earlier answer is in {CACHE}")
        found = json.loads(kept.read_text(encoding="utf-8"))
        print(f"cannot ask GitHub for the newest Decky Loader ({e}): using {found['version']}, the last known one", file=sys.stderr)
        return found
    keep(kept, json.dumps(found).encode())
    return found


def describe() -> str:
    """For a test's verdict: what DeckyReloaded was compared with, and whether that Decky is new to this repository."""
    found = release()
    text = f"compared with Decky Loader {found['version']} ({found['commit'][:7]}, {found['published']})"
    if f"`{found['version']}`" not in REVIEWED.read_text(encoding="utf-8"):
        text += (f"\nNOTE: {found['version']} is not in docs/upstream.md yet. A difference may come from a change in Decky "
                 "Loader, not from one here: review that release first.")
    return text


def loader() -> Path:
    file = release()["files"][{"x86_64": "PluginLoader", "aarch64": "PluginLoader-arm64"}[platform.machine()]]
    digest = (file["digest"] or "").removeprefix("sha256:")
    path = CACHE / f"PluginLoader-{digest}"
    if not path.exists() or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        data = get(file["url"])
        if hashlib.sha256(data).hexdigest() != digest:
            raise SystemExit(f"{file['url']}: not the file GitHub has the checksum of")
        keep(path, data)
    path.chmod(0o755)
    return path


def archive() -> Path:
    commit = release()["commit"]
    path = CACHE / f"source-{commit}.tar.gz"
    if not path.exists():
        keep(path, get(f"https://codeload.github.com/{NAME}/tar.gz/{commit}"))
    return path


def source(target: Path) -> None:
    found = release()
    with tarfile.open(archive()) as tar:
        for member in tar.getmembers():
            member.name = member.name.partition("/")[2]  # without the folder of the archive
            if member.name.startswith("backend/"):
                tar.extract(member, target, filter="data")
    # what a release has and the source does not: the panel's folder and the version
    (target / "backend/decky_loader/static").mkdir(exist_ok=True)
    info = target / f"backend/decky_loader-{found['version'][1:]}.dist-info"
    info.mkdir()
    (info / "METADATA").write_text(f"Metadata-Version: 2.1\nName: decky_loader\nVersion: {found['version'][1:]}\n")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["version" | "commit" as what]:
            print(release()[what])
        case ["loader"]:
            print(loader())
        case ["source", folder]:
            source(Path(folder))
        case ["fetch"]:
            archive()
            loader()
        case _:
            sys.exit(__doc__)
