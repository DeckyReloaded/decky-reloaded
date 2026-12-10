"""The panel's and the plugins' files over HTTP in the contract test (CONTRACT.md 3.1)."""

import asyncio
import gzip
import os
import socket
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

import aiohttp

ORIGIN = "https://steamloopback.host"
OLD = 1_700_000_000.5  # so "Last-Modified" is rounded


def prepare(home: Path, folder: str) -> list[Path]:
    """Returns what to remove afterwards."""
    data, dist = home / "data" / folder, home / "plugins" / folder / "dist"
    files = {
        data / "video.WebM": bytes(range(256)) * 4096, data / "sub dir" / "zażółć #1.txt": b"names",
        data / "no_type.unknown": b"?", data / "noext": b"", data / ".hidden.png": b"png", data / "a.tar.gz": b"gz",
        data / "packed.json": b'{"packed": false}', data / "packed.json.gz": gzip.compress(b'{"packed": true}', mtime=0),
        dist / "assets" / "logo.svg": b"<svg/>", dist / "chunk.js.map": b"{}",
    }
    for file, content in files.items():
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(content)
        os.utime(file, (OLD, OLD))
    link = data / "link.png"
    link.symlink_to(dist / "assets" / "logo.svg")  # plugins link files there
    return [link, *files]


async def raw_status(base: str, path: str) -> int:
    """The path as it is, which no HTTP library sends."""
    address = urlsplit(base)
    reader, writer = await asyncio.open_connection(address.hostname, address.port, family=socket.AF_INET)
    writer.write(f"GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n".encode())
    answer = await reader.read()
    writer.close()
    return int(answer.split(b" ", 2)[1])


async def exercise(base: str, token: str, home: Path, name: str, folder: str) -> dict[str, Any]:
    made = prepare(home, folder)
    out: dict[str, Any] = {}
    root = f"/plugins/{name.replace(' ', '%20')}"
    try:
        async with aiohttp.ClientSession(auto_decompress=False) as s:
            async def get(case: str, path: str, method: str = "GET", **headers: str) -> Any:
                headers = {"Origin": ORIGIN, "Accept-Encoding": "identity", **{k.replace("_", "-"): v for k, v in headers.items()}}
                async with s.request(method, aiohttp.client.URL(base + path, encoded=True), headers=headers) as r:
                    body = await r.read()
                    kept = ("Content-Type", "Content-Length", "Content-Range", "Content-Encoding", "Accept-Ranges", "ETag",
                            "Last-Modified", "Cache-Control", "Vary", "Access-Control-Allow-Origin",
                            "Access-Control-Allow-Credentials")
                    found = {h: r.headers[h] for h in kept if h in r.headers}
                    if not body and r.status != 200:  # what an empty body is does not matter
                        found.pop("Content-Type", None)
                        found.pop("Content-Length", None)
                    out[case] = {"status": r.status, "headers": found, "bytes": len(body),
                                 "start": body[:60].decode("latin-1")}
                    return r.headers
            video = f"{root}/data/video.WebM"
            sent = await get("video", video)
            await get("head", video, "HEAD")
            await get("range", video, Range="bytes=10-19")
            await get("range_to_the_end", video, Range="bytes=1048570-")
            await get("range_the_last", video, Range="bytes=-3")
            await get("range_past_the_end", video, Range="bytes=1048570-9999999")
            await get("range_outside", video, Range="bytes=1048576-")
            await get("range_several", video, Range="bytes=0-1,4-5")
            await get("range_wrong", video, Range="bytes=5-2")
            await get("range_if_same", video, Range="bytes=0-1", If_Range=sent["Last-Modified"])
            await get("range_if_older", video, Range="bytes=0-1", If_Range="Sat, 01 Jan 2000 00:00:00 GMT")
            await get("not_modified_etag", video, If_None_Match=sent["ETag"])
            await get("not_modified_one_of", video, If_None_Match=f'"a", W/{sent["ETag"]}')
            await get("modified_etag", video, If_None_Match='"a"', If_Modified_Since=sent["Last-Modified"])
            await get("not_modified_date", video, If_Modified_Since=sent["Last-Modified"])
            await get("if_match", video, If_Match='"a"')
            await get("names", f"{root}/data/sub%20dir/za%C5%BC%C3%B3%C5%82%C4%87%20%231.txt?x=1")
            await get("slash_encoded", f"{root}/data/sub%20dir%2Fza%C5%BC%C3%B3%C5%82%C4%87%20%231.txt")
            for file in ("no_type.unknown", "noext", ".hidden.png", "a.tar.gz", "link.png", "packed.json"):
                await get(file, f"{root}/data/{file}")
            await get("packed", f"{root}/data/packed.json", Accept_Encoding="gzip, deflate, br")
            await get("folder", f"{root}/data/sub%20dir")
            await get("missing", f"{root}/data/nothing.png")
            await get("asset", f"{root}/assets/logo.svg")
            await get("asset_other_origin", f"{root}/assets/logo.svg", Origin="https://example.com")
            await get("dist", f"{root}/dist/chunk.js.map")
            await get("bundle", f"{root}/frontend_bundle", X_Decky_Auth=token)
            await get("bundle_no_token", f"{root}/frontend_bundle")
            await get("frontend_missing", "/frontend/nothing.js")
            await get("static_missing", "/static/nothing.js")
            await get("locale", "/locales/pl-PL.json", X_Decky_Auth=token)
            await get("locale_missing", "/locales/xx-XX.json", X_Decky_Auth=token)
            await get("locale_no_token", "/locales/pl-PL.json")
            for case in ("locale", "bundle"):  # files of the loader and of the test plugin: their text is not the point
                for header in ("ETag", "Last-Modified", "Content-Length"):
                    out[case]["headers"].pop(header, None)
                del out[case]["bytes"], out[case]["start"]
            await get("unknown_plugin", "/plugins/Nobody/data/a.png")
            await get("other_folder", f"{root}/nothing/a.png")
            await get("post", video, "POST")
            await get("preflight", video, "OPTIONS", Access_Control_Request_Method="GET", Access_Control_Request_Headers="Range")
            out["dots_inside"] = await raw_status(base, f"{root}/data/sub%20dir/../noext")
    finally:
        for file in made:
            file.unlink()
        (home / "data" / folder / "sub dir").rmdir()
    return out
