#!/usr/bin/env python3
"""Picture of one Steam page over the debugging port, also of those a screenshot of the game leaves out (toasts, menus).

On the device, with a Python that has aiohttp (DeckyReloaded's own: /opt/decky-reloaded/python-*/bin/python3):

    python3 shot.py OUT.png PAGE [--js CODE] [--wait SECONDS]

PAGE is a part of the page's title: "notificationtoasts", "QuickAccess", "Big Picture" or "SharedJSContext". CODE runs first in
SharedJSContext (where DeckyBackend and DFL are), awaited; the picture is taken SECONDS later (default 1). Magic Black is not
touched: lift it yourself if the page lies under it.
"""

import argparse
import asyncio
import base64
import json
from pathlib import Path

import aiohttp

CDP = "http://127.0.0.1:8080/json"


async def call(session, title, method, **params):
    async with session.get(CDP) as res:
        tab = next((t for t in await res.json(content_type=None) if title.lower() in t["title"].lower()), None)
    if tab is None:
        raise SystemExit(f"no page {title!r}")
    async with session.ws_connect(tab["webSocketDebuggerUrl"], max_msg_size=0) as ws:
        await ws.send_json({"id": 1, "method": method, "params": params})
        async for msg in ws:
            data = json.loads(msg.data)
            if data.get("id") == 1:
                if "error" in data:
                    raise SystemExit(f"{method}: {data['error']}")
                return data["result"]
    raise SystemExit(f"{method}: the page went away")


async def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", type=Path)
    ap.add_argument("page")
    ap.add_argument("--js")
    ap.add_argument("--wait", type=float, default=1)
    args = ap.parse_args()
    async with aiohttp.ClientSession() as session:
        if args.js:
            r = await call(session, "SharedJSContext", "Runtime.evaluate", expression=args.js, awaitPromise=True,
                           returnByValue=True)
            print(json.dumps(r.get("exceptionDetails") or r["result"].get("value"))[:2000])
        await asyncio.sleep(args.wait)
        shot = await call(session, args.page, "Page.captureScreenshot", format="png")
    args.out.write_bytes(base64.b64decode(shot["data"]))
    print(args.out)


if __name__ == "__main__":
    asyncio.run(main())
