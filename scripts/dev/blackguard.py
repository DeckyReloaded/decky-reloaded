#!/usr/bin/env python3
"""Keeps a black layer on Steam's Big Picture page while Magic Black cannot (OLED), e.g. while Steam or the loader restarts.

On the device, with DeckyReloaded's Python (it needs aiohttp), in the background:

    setsid nohup /opt/decky-reloaded/python-*/bin/python3 blackguard.py &

It puts the layer back every half second for 15 minutes, or until /tmp/drl-blackguard.stop exists, and then removes it.
"""
import asyncio, os, time
import aiohttp

CDP = "http://127.0.0.1:8080/json"
JS = ("(()=>{if(!document.getElementById('drl-black')){const d=document.createElement('div');d.id='drl-black';"
      "d.style.cssText='position:fixed;inset:0;background:#000;z-index:2147483647;pointer-events:none';"
      "document.body.appendChild(d)}return 1})()")
OFF = "(()=>{document.getElementById('drl-black')?.remove();return 1})()"

async def once(s, code):
    async with s.get(CDP) as r:
        tabs = await r.json(content_type=None)
    for t in tabs:
        if "Big Picture" in t["title"]:
            async with s.ws_connect(t["webSocketDebuggerUrl"]) as ws:
                await ws.send_json({"id": 1, "method": "Runtime.evaluate", "params": {"expression": code}})
                await asyncio.wait_for(ws.receive(), 3)

async def main():
    end = time.time() + 900
    async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=4)) as s:
        while time.time() < end and not os.path.exists("/tmp/drl-blackguard.stop"):
            try:
                await once(s, JS)
            except Exception:
                pass
            await asyncio.sleep(0.5)
        try:
            await once(s, OFF)
        except Exception:
            pass

asyncio.run(main())
