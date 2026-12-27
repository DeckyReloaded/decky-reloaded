"""Steam's window in the contract test (CONTRACT.md 5): a stand-in for the browser in Steam, which writes down what the
loader asks of it over the Chrome DevTools Protocol."""

import asyncio
import json
import re
from pathlib import Path
from typing import Any, Awaitable, Callable

import aiohttp
from aiohttp import web

PORT = 8080  # fixed in Decky
DEVTOOLS_PORT = 8097  # too
MAIN, OTHER, LEFTOVER = "MAIN", "OTHER", "LEFTOVER"


# around the panel's import in the core's script (steam.rs, panel_script), after `tidy`
AGAIN_START = "for(let n=1;;n++){try{await "
AGAIN_END = ("+(n>1?'&try='+n:''));break}catch(e){console.error(e);if(n>2||!String(e?.message)"
             ".startsWith('Failed to fetch dynamically imported module'))break;await new Promise((r)=>setTimeout(r,n*1000))}}")


class FakeSteam:
    def __init__(self) -> None:
        self.tabs = {
            OTHER: ("QuickAccess_uid2", "https://steamloopback.host/other"),
            LEFTOVER: ("", "about:blank"),
            MAIN: ("SharedJSContext", "https://steamloopback.host/routes/library"),
        }
        self.has_panel = True  # as after a restart of the loader: the old panel is still there
        self.asked: list[list[Any]] = []
        # the loader's lasting connections, which enabled the page's events; Decky as released may have a second copy of
        # itself connect and go again while the first stays
        self.pages: list[web.WebSocketResponse] = []

    @property
    def main(self) -> web.WebSocketResponse | None:
        return self.pages[-1] if self.pages else None

    async def start(self) -> None:
        app = web.Application()
        app.add_routes([web.get("/json", self.list), web.get("/devtools/page/{id}", self.page)])
        self.runner = web.AppRunner(app, access_log=None)
        await self.runner.setup()
        await web.TCPSite(self.runner, "127.0.0.1", PORT).start()

    async def list(self, _: web.Request) -> web.Response:
        return web.json_response([
            {"id": id, "title": title, "url": url, "type": "page",
             "webSocketDebuggerUrl": f"ws://localhost:{PORT}/devtools/page/{id}"} for id, (title, url) in self.tabs.items()])

    async def page(self, request: web.Request) -> web.WebSocketResponse:
        id = request.match_info["id"]
        ws = web.WebSocketResponse(max_msg_size=0)
        await ws.prepare(request)
        async for msg in ws:
            command = json.loads(msg.data)
            method, params = command["method"], command.get("params") or {}
            if method == "Page.enable" and ws not in self.pages:
                self.pages.append(ws)
            result = self.answer(id, method, params)
            # DeckyReloaded looks for a window that hangs, and lets go of the objects of a module scope (CONTRACT.md §5.3)
            if params.get("expression") != "'still there?'" and method != "Runtime.releaseObjectGroup":
                self.asked.append([id, method, self.tidy(params)])
            if method == "Page.close":
                del self.tabs[id]
                break
            await ws.send_json({"id": command["id"], "result": result})
        if ws in self.pages:
            self.pages.remove(ws)
            if not self.pages:
                self.has_panel = False  # Steam's window has started again
        return ws

    def answer(self, id: str, method: str, params: dict[str, Any]) -> dict[str, Any]:
        if method == "Debugger.setInstrumentationBreakpoint":
            return {"breakpointId": "B"}
        if method == "Runtime.getProperties" and params["objectId"] == "module":
            return {"result": [], "internalProperties": [{"name": "[[Prototype]]", "value": {"objectId": "p"}},
                                                         {"name": "[[Scopes]]", "value": {"objectId": "scopes"}}]}
        if method == "Runtime.getProperties":
            return {"result": [{"value": {"description": "Closure", "objectId": "c"}},
                               {"value": {"description": "Module", "objectId": "scope"}}]}
        if method != "Runtime.evaluate":
            return {}
        code = params["expression"]
        if code.startswith("window['deckyHasLoaded']"):
            return {"result": {"type": "boolean", "value": self.has_panel}}
        if code.startswith("try{if (window.deckyHasLoaded)"):
            self.has_panel = True
        if "scopedObjects.get" in code:
            return {"result": {"type": "function", "objectId": "module"}}
        if "throw" in code:
            thrown = {"type": "object", "subtype": "error", "description": "Error: thrown"}
            return {"result": thrown, "exceptionDetails": {"text": "Uncaught", "exception": thrown}}
        if code == "answer":
            return {"result": {"type": "object", "value": {"a": [1, 2.5, "ż", None]}}}
        return {"result": {"type": "undefined"}}

    @staticmethod
    def tidy(params: dict[str, Any]) -> dict[str, Any]:
        # what DeckyReloaded adds to Decky's questions for a module scope: only own properties, in a group it lets go
        params = {k: v for k, v in params.items() if k not in ("objectGroup", "ownProperties")}
        code = params.get("expression") or params.get("functionDeclaration")
        if code is None:
            return params
        if "deckyHasConnectedRDT" in code:
            code = "<React DevTools>" if "/* devtools */" in code else code
        code = re.sub(r"\?v=[^']*", "?v=<version>", re.sub(r"\s+", " ", code).strip())
        # DeckyReloaded asks again for a panel file that did not load
        code = code.replace(AGAIN_START, "try{await ").replace(AGAIN_END, ")}catch(e){console.error(e)};")
        return {**params, "expression" if "expression" in params else "functionDeclaration": code}

    def taken(self) -> list[list[Any]]:
        """Without questions asked twice in a row: Decky looks for the panel again right before it loads it."""
        asked, self.asked = self.asked, []
        looks = "window['deckyHasLoaded']"
        return [a for i, a in enumerate(asked) if i == 0 or a != asked[i - 1] or not a[2].get("expression", "").startswith(looks)]

    async def until(self, done: Callable[[], bool], seconds: float = 20) -> None:
        """Waits until `done`, then a little longer for what comes after."""
        for _ in range(int(seconds * 20)):
            if done():
                break
            await asyncio.sleep(0.05)
        await asyncio.sleep(0.3)

    async def event(self, method: str) -> None:
        # a loader may be between its page connections (Decky as released reconnects now and then): wait for the next one
        if self.main is None:
            await self.until(lambda: self.main is not None)
        assert self.main is not None
        await self.main.send_json({"method": method, "params": {}})

    def scripts(self) -> list[str]:
        """The loader's scripts put into Steam since the last `taken`."""
        codes = [asked[2].get("expression", "") for asked in self.asked if asked[1] == "Runtime.evaluate"]
        return [m[1] for code in codes if (m := re.search(r"/frontend/(\w+\.js)", code))]


async def exercise(steam: FakeSteam, call: Callable[..., Awaitable[Any]], base: str, token: str,
                   programs: Path) -> dict[str, Any]:
    out: dict[str, Any] = {}
    out["start"] = steam.taken()

    tab = "QuickAccess_uid2"
    for name, args in {
        "execute": ("utilities/execute_in_tab", tab, False, "answer"),
        "execute_waiting": ("utilities/execute_in_tab", tab, True, "answer"),
        "execute_nothing": ("utilities/execute_in_tab", "SharedJSContext", False, "void 0"),
        "execute_throws": ("utilities/execute_in_tab", tab, False, "throw 1"),
        "css": ("utilities/inject_css_into_tab", tab, "a { color: red }\n/* `${1}` \\a */"),
        "css_remove": ("utilities/remove_css_from_tab", tab, "some-id"),
        "tab_id": ("utilities/get_tab_id", tab),
        "scope": ("instrumentation/resolve_scope", 7),
        "legacy_execute": ("utilities/_call_legacy_utility", "execute_in_tab", {"tab": tab, "run_async": False, "code": "answer"}),
        "legacy_css": ("utilities/_call_legacy_utility", "inject_css_into_tab", {"tab": tab, "style": "a{}"}),
        "legacy_css_remove": ("utilities/_call_legacy_utility", "remove_css_from_tab", {"tab": tab, "css_id": "x"}),
        "legacy_tab_id": ("utilities/_call_legacy_utility", "get_tab_id", {"name": tab}),
    }.items():
        out[name] = {"answer": await call(*args), "asked": steam.taken()}
    # an exception Decky cannot send, or does not raise as one: only whether there is an answer
    out["tab_id_missing"] = "error" in await call("utilities/get_tab_id", "Nobody")
    out["css_throws"] = "error" in await call("utilities/inject_css_into_tab", tab, "throw")
    async with aiohttp.ClientSession(headers={"X-Decky-Auth": token}) as s:
        steam.taken()
        async with s.post(f"{base}/methods/execute_in_tab", json={"tab": tab, "run_async": False, "code": "answer"}) as r:
            out["post_execute"] = {"answer": await r.json(), "asked": steam.taken()}

    await steam.event("Page.domContentEventFired")
    await steam.until(lambda: bool(steam.asked))
    out["reloaded_with_panel"] = steam.taken()
    steam.has_panel = False
    await steam.event("Page.domContentEventFired")
    await steam.until(lambda: bool(steam.scripts()))
    out["reloaded_without_panel"] = steam.taken()
    steam.has_panel = False
    await steam.event("Inspector.detached")
    await steam.until(lambda: bool(steam.scripts()))
    out["detached"] = steam.taken()

    async def devtools(_: web.Request) -> web.Response:
        return web.Response(text="/* devtools */")
    app = web.Application()
    app.add_routes([web.get("/", devtools)])
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    await web.TCPSite(runner, "127.0.0.2", DEVTOOLS_PORT).start()
    try:
        await call("utilities/settings/set", "developer.rdt.ip", "127.0.0.2")
        answer = await call("utilities/enable_rdt")
        await steam.until(lambda: [MAIN, "Debugger.disable", {}] in steam.asked)
        out["devtools"] = {"answer": answer, "asked": steam.taken()}
        async with aiohttp.ClientSession() as s, s.get(f"http://127.0.0.1:{DEVTOOLS_PORT}/") as r:
            out["devtools_proxy"] = await r.text()
        out["devtools_off"] = {"answer": await call("utilities/disable_rdt")}
        await steam.until(lambda: bool(steam.asked))
        out["devtools_off"]["asked"] = steam.taken()
    finally:
        await runner.cleanup()

    # Steam's window crashes again and again: the loader tries its fallback, then stops itself. How many times it tries
    # depends on when the last crash was.
    for unit in ("plugin_loader", "decky-reloaded"):
        (programs / unit).touch()  # running
    (programs / "calls").write_text("")
    for _ in range(6):
        if "fallback.js" in steam.scripts() or steam.main is None:
            break
        tries = len(steam.scripts())
        await steam.main.close()
        await steam.until(lambda: len(steam.scripts()) > tries)
    await steam.until(lambda: any(line.startswith("systemctl stop") for line in out_lines(programs)), 5)
    out["crashes"] = {"last_scripts": steam.scripts()[-2:],
                      "stops_itself": any(line.startswith("systemctl stop") for line in out_lines(programs))}
    return out


def out_lines(programs: Path) -> list[str]:
    calls = programs / "calls"
    return calls.read_text().splitlines() if calls.exists() else []
