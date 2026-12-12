#!/usr/bin/env python3
"""Part C of the full compatibility test (docs/design/full-compat-test.md): open plugin panels in a running Steam.

On the device, with a Python that has aiohttp, as the user who runs Steam:

    python3 panels.py OUT                  # the panels of the installed plugins
    python3 panels.py OUT list.json ZIPS   # install each [name, version, sha256] from ZIPS, open it, uninstall it with its data

One result per plugin goes to OUT/result.jsonl, with a picture of the panel next to it. It presses nothing in a panel.
Before the plugins, API 3 of @decky/api 1.2: a patch through `tabsHook` must change the Performance tab of the Quick Access
menu, and be gone after `removePatch`.
"""

import asyncio
import base64
import json
import re
import sys
import time
from pathlib import Path

import aiohttp

OUT = Path(sys.argv[1])
CDP = "http://127.0.0.1:8080/json"
WINDOW = "SteamUIStore.WindowStore.SteamUIWindows[0]"
# The install question is answered here instead of in the dialog, so its listener steps aside for a moment
INSTALL = """(async (file, name, version, hash) => {
  const map = DeckyBackend.eventListeners, event = 'loader/add_plugin_install_prompt', old = map.get(event);
  try {
    const asked = new Promise((r) => map.set(event, new Set([(...a) => r(a[2])])));
    await DeckyBackend.call('utilities/install_plugin', 'file://' + file, name, version, hash, 0);
    await DeckyBackend.call('utilities/confirm_plugin_install', await asked);
  } finally { map.set(event, old); }
  for (let i = 0; i < 60 && !DeckyPluginLoader.plugins.some((p) => p.name === name); i++) await new Promise((r) => setTimeout(r, 250));
  return DeckyPluginLoader.plugins.some((p) => p.name === name);
})"""


# What a plugin built with @decky/api 1.2 gets: API 3, with tabsHook. `on` adds or removes a patch of the Performance tab.
TABS_HOOK = """(async (on) => {
  const api = (window.__drlTabsHookCheck ??= window.__DECKY_SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED_deckyLoaderAPIInit
    .connect(3, 'DRL Tabs Hook Check'));
  api.patch ??= (tab) => ({ ...tab, panel: SP_REACT.createElement('div', { id: 'drl-tabs-hook' }, 'patched') });
  if (on) api.tabsHook.addPatch(DFL.QuickAccessTab.Perf, api.patch);
  else api.tabsHook.removePatch(DFL.QuickAccessTab.Perf, api.patch);
  DFL.Navigation.OpenQuickAccessMenu(DFL.QuickAccessTab.Perf);
  await new Promise((r) => setTimeout(r, 1500));
  return api._version;
})"""


async def tabs_hook(session) -> dict:
    main, menu = await Page(session, "SharedJSContext").open(), await Page(session, "QuickAccess").open()
    marked = "!!document.getElementById('drl-tabs-hook')"
    try:
        version = await main.js(f"{TABS_HOOK}(true)")
        patched = await menu.js(marked)
        await main.js("DFL.Navigation.CloseSideMenus()")
        await asyncio.sleep(4)  # beta Steam draws the tab again only when the menu opens after it has fully closed
        await main.js(f"{TABS_HOOK}(false)")
        removed = not await menu.js(marked)
    finally:
        await main.js("DFL.Navigation.CloseSideMenus(); delete window.__drlTabsHookCheck")
        await main.ws.close()
        await menu.ws.close()
    ok = version == 3 and patched and removed
    return {"name": "tabsHook (API 3)", "api_version": version, "patched": patched, "removed": removed,
            "errors": [], **({} if ok else {"test_error": "the Performance tab was not patched and put back"})}


class Page:
    """One Steam page over the debugging port; keeps the errors it prints."""

    def __init__(self, session, title):
        self.session, self.title, self.ws, self.errors, self.waiting, self.n = session, title, None, [], {}, 0

    async def open(self):
        for _ in range(60):
            try:
                async with self.session.get(CDP) as res:
                    tab = next(t for t in await res.json(content_type=None) if self.title in t["title"])
                self.ws = await self.session.ws_connect(tab["webSocketDebuggerUrl"], max_msg_size=0)
                break
            except (StopIteration, aiohttp.ClientError):
                await asyncio.sleep(1)
        else:
            raise RuntimeError(f"no page {self.title}")
        self.reader = asyncio.create_task(self.read(self.ws))
        await self.send("Runtime.enable")
        return self

    async def read(self, ws):
        async for msg in ws:
            data = json.loads(msg.data)
            if "id" in data:
                if (f := self.waiting.pop(data["id"], None)) and not f.done():
                    f.set_result(data)
            elif data["method"] == "Runtime.exceptionThrown":
                d = data["params"]["exceptionDetails"]
                self.add("exception", d.get("exception", {}).get("description") or d["text"], data["params"]["timestamp"])
            elif data["method"] == "Runtime.consoleAPICalled" and data["params"]["type"] in ("error", "assert"):
                args = data["params"]["args"]
                text = " ".join(str(a.get("value", a.get("description", ""))) for a in args)
                self.add("console", text, data["params"]["timestamp"])
        for f in self.waiting.values():
            f.done() or f.set_exception(ConnectionError("Steam's page went away"))
        self.waiting.clear()

    def add(self, kind, text, ms):
        self.errors.append((ms / 1000, f"{kind}: {re.sub('%c|color:[^;]*;|background:[^;]*;', '', text)[:600]}"))

    async def send(self, method, timeout=90, **params):
        if self.ws.closed:
            raise ConnectionError("Steam's page went away")
        self.n += 1
        self.waiting[self.n] = f = asyncio.get_running_loop().create_future()
        await self.ws.send_json({"id": self.n, "method": method, "params": params})
        return (await asyncio.wait_for(f, timeout)).get("result", {})

    async def js(self, expression, timeout=90):
        r = await self.send("Runtime.evaluate", timeout, expression=expression, awaitPromise=True, returnByValue=True)
        if "exceptionDetails" in r:
            raise RuntimeError(json.dumps(r["exceptionDetails"].get("exception", {}).get("description", "?"))[:800])
        return r["result"].get("value")

    async def text(self):
        return await self.js("document.body.innerText")


async def one(session, item, zips):
    name = item[0]
    r = {"name": name}
    main = await Page(session, "SharedJSContext").open()
    quick = None
    await main.js("window.__panels = 1")
    start = time.time()
    try:
        if zips:
            args = ", ".join(json.dumps(a) for a in (f"{zips}/{item[2]}.zip", name, item[1], item[2]))
            r["loaded"] = await main.js(f"{INSTALL}({args})")
        r["content"] = await main.js(f"!!DeckyPluginLoader.plugins.find((p) => p.name === {json.dumps(name)})?.content")
        # Steam's own pages with the plugin's patches: a game's page, then the library's start
        app = "collectionStore.localGamesCollection.allApps.find((a) => a.app_type === 1).appid"
        await main.js(f"{WINDOW}.Navigate('/library/app/' + {app})")
        await asyncio.sleep(4)
        big = await Page(session, "Big Picture").open()
        r["game_page"] = (await big.text())[:400]
        await main.js(f"{WINDOW}.Navigate('/library/home')")
        await asyncio.sleep(2)
        r["home_page"] = (await big.text())[:400]
        await big.ws.close()
        await main.js(f"DeckyPluginLoader.deckyState.setActivePlugin({json.dumps(name)}); {WINDOW}.MenuStore.OpenQuickAccessMenu(999)")
        await asyncio.sleep(4)
        quick = await Page(session, "QuickAccess").open()
        r["panel"] = (await quick.text())[:1500]
        shot = await quick.send("Page.captureScreenshot", format="png")
        (OUT / (re.sub(r"\W", "_", name) + ".png")).write_bytes(base64.b64decode(shot["data"]))
        await main.js(f"DeckyPluginLoader.deckyState.closeActivePlugin(); {WINDOW}.MenuStore.OpenSideMenu(0)")
        await asyncio.sleep(1)
    except (RuntimeError, ConnectionError) as e:
        r["test_error"] = f"{type(e).__name__}: {e}"
        if main.ws.closed:
            main = await Page(session, "SharedJSContext").open()
            await asyncio.sleep(15)
    try:
        r["steam_reloaded"] = not await main.js("!!window.__panels")
        if zips:
            await main.js(f"DeckyBackend.call('utilities/uninstall_plugin', {json.dumps(name)}, true)")
            await asyncio.sleep(1)
            r["gone"] = not await main.js(f"DeckyPluginLoader.plugins.some((p) => p.name === {json.dumps(name)})")
    except (RuntimeError, ConnectionError) as e:
        r["end_error"] = f"{type(e).__name__}: {e}"
    errors = main.errors + (quick.errors if quick else [])
    r["errors"] = list(dict.fromkeys(text for at, text in sorted(errors) if at >= start))
    for page in (main, quick):
        if page:
            await page.ws.close()
    return r


async def run():
    OUT.mkdir(parents=True, exist_ok=True)
    async with aiohttp.ClientSession() as session:
        if len(sys.argv) > 2:
            items, zips = json.loads(Path(sys.argv[2]).read_text()), sys.argv[3]
        else:
            page = await Page(session, "SharedJSContext").open()
            items, zips = [[n] for n in await page.js("DeckyPluginLoader.plugins.map((p) => p.name)")], None
            await page.ws.close()
        with (OUT / "result.jsonl").open("a", encoding="utf-8") as out:
            result = await tabs_hook(session)
            print(json.dumps(result), file=out, flush=True)
            print(result["name"], result.get("test_error", "ok"), flush=True)
            for item in items:
                try:
                    result = await one(session, item, zips)
                except asyncio.TimeoutError:
                    sys.exit(f"Steam's page hangs with {item[0]}: remove the plugin's folder and restart steamwebhelper")
                print(json.dumps(result, ensure_ascii=False), file=out, flush=True)
                print(result["name"], result.get("test_error", "ok"), len(result["errors"]), flush=True)


asyncio.run(run())
