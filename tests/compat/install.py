"""The installer's part of the contract test (CONTRACT.md 1.5): a plugin from a local server is installed, updated and
uninstalled, alone, with others and by a name only its ZIP knows.

Left out, because DeckyReloaded does it differently on purpose (docs/design/installer.md): the order of the
events, an update's place in `pluginOrder`, installs that fail, and which ones the store counts."""

import asyncio
import hashlib
import io
import json
import re
import stat
import zipfile
from pathlib import Path
from typing import Any, Awaitable, Callable

from aiohttp import web

HERE = Path(__file__).resolve().parent
BINARY = b"#!/bin/sh\necho compat\n"
NAME, OTHER = "DRL Compat Zip", "DRL Compat Other"


def plugin_zip(name: str, folder: str, version: str, base: str) -> bytes:
    """`compat-v1` under another name, with a file to download, an empty folder and a second folder at the top."""
    source = HERE / "plugins/compat-v1"
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for path in sorted(p for p in source.rglob("*") if p.is_file() and "__pycache__" not in p.parts):
            text = path.read_bytes()
            if path == source / "plugin.json":
                text = json.dumps({**json.loads(text), "name": name}).encode()
            if path == source / "package.json":
                binary = {"name": "tool", "url": f"{base}/tool", "sha256hash": hashlib.sha256(BINARY).hexdigest()}
                text = json.dumps({**json.loads(text), "version": version, "remote_binary": [binary]}).encode()
            z.writestr(f"{folder}/{path.relative_to(source).as_posix()}", text)
        z.write(HERE / "common/compat_probe.py", f"{folder}/py_modules/compat_probe.py")
        z.writestr(f"{folder}/empty/", b"")
        z.writestr("extra/note.txt", version)
    return out.getvalue()


async def exercise(client: Any, plugins: Path) -> dict[str, Any]:
    call: Callable[..., Awaitable[Any]] = client.call
    out: dict[str, Any] = {}
    zips: dict[str, bytes] = {}

    app = web.Application()
    app.add_routes([
        web.get("/tool", lambda _: web.Response(body=BINARY)),
        web.get("/moved/{zip}", lambda r: web.Response(status=302, headers={"Location": f"/{r.match_info['zip']}"})),
        web.get("/{zip}.zip", lambda r: web.Response(body=zips[r.match_info["zip"]])),
        web.post("/store/{rest:.*}", lambda _: web.Response()),
    ])
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    await web.TCPSite(runner, "127.0.0.1", 0).start()
    base = f"http://127.0.0.1:{runner.addresses[0][1]}"
    for key, args in {"one": (NAME, "compat-zip", "1.0.0"), "two": (NAME, "compat-zip", "1.1.0"),
                      "other": (OTHER, "compat-other", "0.1")}.items():
        zips[key] = plugin_zip(*args, base)

    def wanted(key: str, name: str, version: str, path: str = "") -> dict[str, Any]:
        return {"artifact": f"{base}/{path}{key}.zip", "name": name, "version": version,
                "hash": hashlib.sha256(zips[key]).hexdigest(), "install_type": 0}

    async def ask(route: str, *args: Any) -> str:
        """The id of the request the user is asked about."""
        seen = len(client.events)
        out.setdefault("asked", []).append(await call(route, *args))
        await asyncio.sleep(0.2)
        question = client.events[seen]
        place = 2 if question["event"] == "loader/add_plugin_install_prompt" else 0
        request, question["args"][place] = question["args"][place], "<id>"
        text = json.dumps(question).replace(base, "<server>")
        out["asked"].append(json.loads(re.sub(r"[0-9a-f]{64}", "<hash>", text)))  # the ZIPs name the server's port
        assert isinstance(request, str)
        return request

    async def confirm(step: str, request: str) -> None:
        seen = len(client.events)
        answer = await call("utilities/confirm_plugin_install", request, timeout=30)
        await asyncio.sleep(3)
        events = [e for e in client.events[seen:] if e["event"] not in ("loader/plugin_event", "loader/notify_updates")]
        steps = [e["args"][1] for e in events if e["event"] == "loader/plugin_download_info"]
        out[step] = {"answer": answer, "progress": sorted(set(steps)),
                     "events": sorted((e for e in events if e["event"] != "loader/plugin_download_info"), key=str),
                     "plugins": await state()}

    async def state() -> list[Any]:
        found = (await call("loader/get_plugins"))["result"]
        return sorted((p for p in found if p["name"] in (NAME, OTHER)), key=lambda p: p["name"])

    def files(folder: str) -> list[str]:
        root = plugins / folder
        return [f"{p.relative_to(root)} {stat.filemode(p.stat().st_mode)}" for p in sorted(root.rglob("*"))
                if "__pycache__" not in p.parts]

    try:
        await call("utilities/settings/set", "store", 2)
        await call("utilities/settings/set", "store-url", f"{base}/store")
        one = wanted("one", NAME, "1.0.0", "moved/")
        await confirm("installed", await ask("utilities/install_plugin", *one.values()))
        out["files"] = files("compat-zip")
        out["extra"] = (plugins / "extra/note.txt").read_text()
        out["tool"] = (plugins / "compat-zip/bin/tool").read_bytes() == BINARY
        out["call"] = await call("loader/call_plugin_method", NAME, "add", 2, 3)
        await confirm("updated", await ask("utilities/install_plugin", *wanted("two", NAME, "1.1.0").values()))
        out["updated_files"] = files("compat-zip") == out["files"]
        out["updated_call"] = await call("loader/call_plugin_method", NAME, "add", 3, 4)
        cancelled = await ask("utilities/install_plugin", *wanted("other", OTHER, "0.1").values())
        out["cancelled"] = await call("utilities/cancel_plugin_install", cancelled)
        out["confirmed_twice"] = (await call("utilities/confirm_plugin_install", cancelled))["error"]["name"]
        out["uninstalled"] = [await call("utilities/uninstall_plugin", NAME, timeout=30), await state()]
        out["uninstalled_twice"] = (await call("utilities/uninstall_plugin", NAME))["error"]["name"]
        several = [wanted("one", NAME, "1.0.0"), wanted("other", OTHER, "0.1")]
        await confirm("several", await ask("utilities/install_plugins", several))
        out["uninstalled_other"] = [await call("utilities/uninstall_plugin", OTHER, timeout=30), await state()]
        await confirm("name_from_zip", await ask("utilities/install_plugin", f"{base}/other.zip", "other", "dev"))
        for name in (NAME, OTHER):
            await call("utilities/uninstall_plugin", name, timeout=30)
        out["left"] = sorted(p.name for p in plugins.iterdir())
        await call("utilities/settings/set", "store-url", "")
    finally:
        await runner.cleanup()
    return out
