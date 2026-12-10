"""The network part of the contract test: requests through `/fetch` and `utilities/http_request` (CONTRACT.md 3.3, 3.5)
to a local server that answers with what it got."""

import gzip
import json
import zlib
from typing import Any, Awaitable, Callable
from urllib.parse import quote

import aiohttp
from aiohttp import web

ORIGIN = "https://steamloopback.host"
PNG = bytes(range(256))


async def echo(request: web.Request) -> web.Response:
    headers: dict[str, list[str]] = {}
    for name, value in request.headers.items():
        headers.setdefault(name.lower(), []).append(value)
    body = (await request.read()).decode()
    return web.json_response({"method": request.method, "target": request.raw_path, "headers": headers, "body": body},
                             headers={"X-MiXed-Case": "kept", "Access-Control-Allow-Origin": "*"})


async def redirect(request: web.Request) -> web.Response:
    response = web.Response(status=int(request.match_info["status"]), headers={"Location": request.query["to"]})
    response.set_cookie("hop", "1")
    return response


async def stream(request: web.Request) -> web.StreamResponse:
    response = web.StreamResponse()
    response.enable_chunked_encoding()
    await response.prepare(request)
    for i in range(3):
        await response.write(b"part %d;" % i)
    return response


def packed(encoding: str, body: bytes) -> Callable[[web.Request], Awaitable[web.Response]]:
    async def handler(_: web.Request) -> web.Response:
        return web.Response(body=body, headers={"Content-Encoding": encoding, "Content-Type": "text/plain"})
    return handler


async def start() -> tuple[web.AppRunner, str]:
    app = web.Application()
    text = "zażółć gęślą jaźń"
    raw_deflate = zlib.compressobj(wbits=-15)
    app.add_routes([
        web.route("*", "/echo{rest:.*}", echo),
        web.route("*", "/redirect/{status}", redirect),
        web.get("/loop", lambda _: web.Response(status=301, headers={"Location": "/loop"})),
        web.get("/stream", stream),
        web.get("/gzip", packed("gzip", gzip.compress(text.encode(), mtime=0))),
        web.get("/deflate", packed("deflate", zlib.compress(text.encode()))),
        web.get("/raw-deflate", packed("deflate", raw_deflate.compress(text.encode()) + raw_deflate.flush())),
        web.get("/latin2", lambda _: web.Response(body=text.encode("iso-8859-2"),
                                                  headers={"Content-Type": "text/html; charset=ISO-8859-2"})),
        web.get("/binary", lambda _: web.Response(body=PNG, headers={"Content-Type": "image/png"})),
        web.get("/status", lambda _: web.Response(status=418, reason="Teapot", text="short and stout")),
        web.get("/empty", lambda _: web.Response(status=204)),
    ])
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    site = web.TCPSite(runner, "127.0.0.1", 0)
    await site.start()
    port = runner.addresses[0][1]
    return runner, f"http://localhost:{port}"  # a name: aiohttp keeps no cookies for addresses


def tidy(value: Any, server: str) -> Any:
    """Without what is different in every run, and the loader's name in its user agent."""
    text = json.dumps(value).replace(server.removeprefix("http://"), "<server>")
    value = json.loads(text)
    body = value.get("body") if isinstance(value, dict) else None
    if isinstance(body, str) and body.startswith('{"method"'):
        value["body"] = body = json.loads(body)
        agent = body["headers"].get("user-agent")
        if agent and agent != ["mine"]:
            body["headers"]["user-agent"] = "<default>"
        # an empty body may be announced or not; a connection is kept or not
        if body["headers"].get("content-length") == ["0"]:
            del body["headers"]["content-length"]
        body["headers"].pop("connection", None)
        if body["headers"].get("accept-encoding") == ["gzip, deflate, zstd"]:  # aiohttp on Python 3.14
            body["headers"]["accept-encoding"] = ["gzip, deflate"]
    if isinstance(value, dict) and isinstance(value.get("headers"), dict):
        for name in ("Date", "Server", "Content-Length"):
            value["headers"].pop(name, None)
    return value


async def fetches(base: str, token: str, server: str) -> dict[str, Any]:
    out: dict[str, Any] = {}
    async with aiohttp.ClientSession(auto_decompress=False) as s:
        async def get(name: str, target: str, method: str = "GET", auth: str = token, **kwargs: Any) -> None:
            url = f"{base}/fetch?auth={auth}&fetch_url={quote(server + target, safe='')}"
            headers = {"Origin": ORIGIN, "Referer": ORIGIN + "/", "Accept-Encoding": "gzip, br", **kwargs.pop("headers", {})}
            async with s.request(method, aiohttp.client.URL(url, encoded=True), headers=headers, **kwargs) as r:
                exposed = r.headers.get("Access-Control-Expose-Headers")
                out[name] = tidy({
                    "status": r.status, "type": r.headers.get("Content-Type"),
                    "encoding": r.headers.get("Content-Encoding"),
                    "origin": r.headers.getall("Access-Control-Allow-Origin", []),
                    "credentials": r.headers.getall("Access-Control-Allow-Credentials", []),
                    "exposed": sorted({h.lower() for h in exposed.split(",")} - {"connection", "transfer-encoding"})
                    if exposed and r.status not in (403, 500) else None,
                    "body": (await r.read()).decode("latin-1") if r.status != 500 else None,
                }, server)
        await get("plain", "/echo")
        await get("odd_address", "/echo/a b/%2F/ż?q=a b&w=%26&x=%252B#part")
        await get("post", "/echo", "POST", data="zażółć", headers={"Content-Type": "text/x"})
        await get("empty_post", "/echo", "POST")
        await get("put", "/echo", "PUT", data="1")
        await get("delete", "/echo", "DELETE")
        await get("headers", "/echo", headers={
            "X-Decky-Header-User-Agent": "mine", "X-Decky-Header-X-Key": "1", "X-Decky-Header-Origin": "https://a.b",
            "X-Decky-Fetch-Excluded-Headers": "Referer, Accept", "X-Own": "2", "Cookie": "a=1", "Sec-Fetch-Mode": "cors"})
        await get("redirect", "/redirect/302?to=/echo%3Fx", headers={"Cookie": "a=1", "X-Decky-Header-Authorization": "k"})
        await get("redirect_post", "/redirect/302?to=../echo2", "POST", data="1")
        await get("redirect_307", "/redirect/307?to=/echo", "POST", data="1")
        await get("redirect_303", "/redirect/303?to=../echo", "PUT", data="1")
        await get("redirect_loop", "/loop")
        for name in ("stream", "gzip", "latin2", "binary", "status", "empty"):
            await get(name, "/" + name)
        await get("other_origin", "/echo", headers={"Origin": "https://example.com"})
        await get("bad_token", "/echo", auth="wrong")
    async with aiohttp.ClientSession() as s:
        async def status(name: str, query: str) -> None:
            async with s.get(f"{base}/fetch?{query}") as r:
                out[name] = r.status
        await status("no_token", f"fetch_url={quote(server)}")
        await status("no_address", f"auth={token}")
        await status("not_an_address", f"auth={token}&fetch_url=nothing")
        await status("nobody_there", f"auth={token}&fetch_url=http%3A%2F%2F127.0.0.1%3A1%2F")
    return out


async def calls(call: Callable[..., Awaitable[Any]], server: str) -> dict[str, Any]:
    out: dict[str, Any] = {}

    async def request(name: str, method: str, target: str, *options: Any) -> None:
        address = server.replace("//", "//me:p%40ss@") if name == "password" else server
        answer = await call("utilities/http_request", method, address + target, *options)
        if "result" in answer:
            answer["result"] = tidy(answer["result"], server)
        else:
            answer = {"error": answer["error"]["name"]} if "error" in answer else answer
        out[name] = answer

    await request("get", "GET", "/echo?x=ż")
    await request("legacy_fetch", "GET", "/echo", {"headers": {}})
    await request("post", "post", "/echo", {"headers": {"X-Key": "1", "User-Agent": "mine"}, "data": "zażółć"})
    await request("post_type", "POST", "/echo", {"headers": {"content-type": "a/b"}, "data": "{}"})
    await request("json", "POST", "/echo", {"json": [1]})
    await request("params", "GET", "/echo", {"params": {"a": "1"}})
    await request("form", "POST", "/echo", {"data": {"a": "ż"}})
    await request("unknown_option", "GET", "/echo", {"credentials": "include"})
    await request("timeout_null", "GET", "/echo", {}, None)
    await request("timeout_zero", "GET", "/echo", {}, 0)
    await request("timeout_part", "GET", "/echo", {}, 2.5)
    await request("cookies", "GET", "/echo", {"cookies": {"a": "1", "b": "x"}})
    await request("params_text", "GET", "/echo", {"params": "a=1&b=2"})
    await request("stay", "GET", "/redirect/302?to=/echo", {"allow_redirects": False})
    await request("password", "GET", "/echo")
    await request("two_redirects", "GET", "/loop", {"max_redirects": 2})
    for name in ("gzip", "deflate", "raw-deflate", "latin2", "stream", "status", "empty"):
        await request(name, "GET", "/" + name)
    await request("not_text", "GET", "/binary")
    await request("redirect", "GET", "/redirect/302?to=/echo")
    await request("redirect_loop", "GET", "/loop")
    out["nobody_there"] = (await call("utilities/http_request", "GET", "http://127.0.0.1:1/"))["error"]["name"]
    return out


async def exercise(call: Callable[..., Awaitable[Any]], base: str, token: str) -> dict[str, Any]:
    runner, server = await start()
    try:
        return {"fetch": await fetches(base, token, server), "http_request": await calls(call, server)}
    finally:
        await runner.cleanup()
