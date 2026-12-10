"""The old utilities in the contract test: `_call_legacy_utility` and `POST /methods/<name>` (CONTRACT.md 3.3), and what
the loader asks of the system. Stand-ins for the system's programs write down how they are called."""

import os
import shutil
from pathlib import Path
from typing import Any, Awaitable, Callable

import aiohttp
from aiohttp import web

ORIGIN = "https://steamloopback.host"
PROGRAMS = ("systemctl", "killall", "lsof", "gdb")


def stand_ins(folder: Path) -> dict[str, str]:
    """Environment in which the loader finds the stand-ins first. A service is active when its file exists."""
    folder.mkdir()
    for name in PROGRAMS:
        program = folder / name
        program.write_text(f"""#!/bin/sh
echo "{name} $*" >> "{folder}/calls"
[ {name} = systemctl ] || exit 0
case "$1" in
    is-active) test -e "{folder}/$2" ;;
    start) touch "{folder}/$2" ;;
    stop) rm -f "{folder}/$2" ;;
esac
""")
        program.chmod(0o755)
    return {"PATH": f"{folder}:{os.environ['PATH']}", "LINUX_SERVICE_MANAGER": "systemd"}


async def system(call: Callable[..., Awaitable[Any]], folder: Path) -> dict[str, Any]:
    out: dict[str, Any] = {}
    calls = folder / "calls"
    # not start_ssh and stop_ssh: in Decky they start remote debugging, which DeckyReloaded fixes (CONTRACT.md, Q12)
    for route in ("disallow_remote_debugging", "allow_remote_debugging", "allow_remote_debugging",
                  "disallow_remote_debugging", "disallow_remote_debugging", "restart_webhelper", "close_cef_socket"):
        calls.write_text("")
        answer = await call("utilities/" + route)
        out[f"{len(out)}_{route}"] = {"answer": answer, "asked": calls.read_text().splitlines()}
    return out


async def exercise(call: Callable[..., Awaitable[Any]], base: str, token: str, home: Path, programs: Path,
                   user: str) -> dict[str, Any]:
    async def hello(request: web.Request) -> web.Response:
        return web.Response(text=f"{request.method} {request.headers.get('X-Key')} {(await request.read()).decode()}")

    app = web.Application()
    app.add_routes([web.route("*", "/", hello)])
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    await web.TCPSite(runner, "127.0.0.1", 0).start()
    server = f"http://127.0.0.1:{runner.addresses[0][1]}/"
    folder = home / "picker"
    (folder / "inside").mkdir(parents=True)
    for name in ("a.txt", "b.zip", ".hidden"):
        (folder / name).write_text(name)

    def tidy(value: Any) -> Any:
        result = value.get("result") if isinstance(value, dict) else None
        if isinstance(result, dict):
            for item in result.get("files", []):
                del item["modified"], item["created"]
                if item["isdir"]:
                    del item["size"]
            for name in ("Date", "Server"):
                result.get("headers", {}).pop(name, None)
            if result.get("username") == user:
                result["username"] = "$USER"
        return value

    cases: dict[str, tuple[str, dict[str, Any]]] = {
        "ping": ("ping", {}),
        "ping_with_arguments": ("ping", {"a": 1}),
        "set": ("set_setting", {"key": "drlCompatLegacy", "value": ["ż", 1.5, None]}),
        "get": ("get_setting", {"default": None, "key": "drlCompatLegacy"}),
        "get_default": ("get_setting", {"key": "drlCompatMissing", "default": {"a": 1}}),
        "get_without_default": ("get_setting", {"key": "drlCompatLegacy"}),
        "unknown_argument": ("get_user_info", {"a": 1}),
        "unknown_method": ("nothing", {}),
        "user": ("get_user_info", {}),
        "files": ("filepicker_ls", {"path": str(folder)}),
        "files_chosen": ("filepicker_ls", {"path": str(folder), "include_folders": False, "include_ext": ["zip"],
                                           "include_hidden": True, "order_by": "name_asc", "max": 1}),
        "files_filter": ("filepicker_ls", {"path": str(folder), "filter_for": "a|b"}),
        "files_missing": ("filepicker_ls", {"path": str(folder / "nothing")}),
        "http": ("http_request", {"url": server, "method": "GET"}),
        "http_options": ("http_request", {"method": "POST", "url": server, "timeout": 5,
                                          "extra_opts": {"headers": {"X-Key": "1"}, "data": "ż"}}),
        "http_unknown_argument": ("http_request", {"method": "GET", "url": server, "body": "1"}),
    }
    out: dict[str, Any] = {"call": {}, "post": {}, "raw": {}}
    try:
        for name, (method, args) in cases.items():
            answer = await call("utilities/_call_legacy_utility", method, args)
            out["call"][name] = tidy(answer["result"]) if "result" in answer else answer
        async with aiohttp.ClientSession(headers={"X-Decky-Auth": token, "Origin": ORIGIN}) as s:
            for name, (method, args) in cases.items():
                async with s.post(f"{base}/methods/{method}", json=args) as r:
                    out["post"][name] = tidy(await r.json())

            async def raw(name: str, data: bytes | None, method: str = "POST", path: str = "ping", **headers: str) -> None:
                async with s.request(method, f"{base}/methods/{path}", data=data, headers=headers) as r:
                    out["raw"][name] = {
                        "status": r.status, "type": r.headers.get("Content-Type"),
                        "origin": r.headers.getall("Access-Control-Allow-Origin", []),
                        "credentials": r.headers.getall("Access-Control-Allow-Credentials", []),
                        "body": await r.json() if r.status == 200 else await r.text()}
            await raw("no_body", None)
            await raw("not_json", b"{")
            await raw("a_list", b"[1]")
            await raw("other_type", b'{"key": "drlCompatLegacy", "default": 0}', path="get_setting",
                      **{"Content-Type": "text/plain"})
            await raw("other_origin", b"{}", Origin="https://example.com")
            await raw("bad_token", b"{}", **{"X-Decky-Auth": "wrong"})
            await raw("get", None, "GET")
        out["system"] = await system(call, programs)
    finally:
        await runner.cleanup()
        shutil.rmtree(folder)
    return out
