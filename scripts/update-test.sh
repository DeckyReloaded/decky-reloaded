#!/usr/bin/env bash
# An older version installed by its own installer updates itself to a newer one with its own updater, as a user's would
# (docs/design/installer.md, "Update test"). Only on a machine to throw away (CI): needs systemd and sudo, and
# refuses a machine that has DeckyReloaded.
#   scripts/update-test.sh <old folder> <new folder> <new version, e.g. 1.0.0> <private test key>
# A folder has what scripts/pack.sh made and the decky-reloaded.sh of that version. The old version is built with the
# test key's public half as its dist/release-key.pem; the new one is served, signed with the test key, by a stand-in for
# GitHub (DRL_GITHUB_TEST_URL). As root, TEST_USER names the user to install for. Ends with ALL OK or FAIL: ...
set -euo pipefail
OLD=$(realpath "$1") NEW=$(realpath "$2") VERSION=$3 KEY=$(realpath "$4")
[ "$(uname -m)" = x86_64 ] && CPU=x86_64 || CPU=arm64
[ ! -e /var/lib/decky-reloaded ] || { echo "FAIL: DeckyReloaded is installed here"; exit 1; }
fail() { echo "FAIL: $*"; sudo journalctl -u decky-reloaded -o cat --no-pager | tail -60; exit 1; }
W=$(mktemp -d)
PORT=18450
trap 'kill "${server:-}" 2>/dev/null || true; rm -rf "$W"' EXIT

echo "== the old version, from its installer"
sudo SUDO_USER="${TEST_USER:-$(id -un)}" bash "$OLD/decky-reloaded.sh" install --file "$OLD/decky-reloaded-$CPU.tar.gz" \
    --python-file "$(ls "$OLD"/python-*-"$CPU".tar.gz)" || fail "the old version does not install"
PY=$(ls -d /opt/decky-reloaded/python-*/bin/python3.14 /var/opt/decky-reloaded/python-*/bin/python3.14 2>/dev/null || true)
PY=${PY%%$'\n'*}
[ -n "$PY" ] || fail "the old version's Python is not there"

echo "== the new version as release v$VERSION, signed with the test key"
mkdir -p "$W/files"
cp "$NEW/decky-reloaded-$CPU.tar.gz" "$NEW"/python-*-"$CPU".tar.gz "$W/files/"
(cd "$W/files" && sha256sum -- * > SHA256SUMS)
openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$W/files/SHA256SUMS" -out "$W/files/SHA256SUMS.sig"
python3 - "$W" "$VERSION" "$PORT" <<'EOF'
import json, os, sys
w, version, port = sys.argv[1:]
assets = [{"name": n, "size": os.path.getsize(f"{w}/files/{n}"), "browser_download_url": f"http://127.0.0.1:{port}/files/{n}"}
          for n in sorted(os.listdir(f"{w}/files"))]
release = {"tag_name": f"v{version}", "draft": False, "prerelease": "-" in version, "assets": assets, "name": version, "body": ""}
json.dump([release], open(f"{w}/releases", "w"))
EOF
python3 - "$W" "$PORT" > "$W/server.log" 2>&1 <<'EOF' &
import http.server, sys
w, port = sys.argv[1], int(sys.argv[2])
class Stand_in(http.server.BaseHTTPRequestHandler):
    def do_GET(self):  # any repository's release list, and the files
        path = self.path.split("?")[0]
        name = "releases" if path.endswith("/releases") else "files/" + path.rsplit("/", 1)[-1] if path.startswith("/files/") else None
        try:
            data = open(f"{w}/{name}", "rb").read() if name else None
        except OSError:
            data = None
        self.send_response(200 if data is not None else 404)
        self.send_header("Content-Length", str(len(data or b"")))
        self.end_headers()
        self.wfile.write(data or b"")
http.server.ThreadingHTTPServer(("127.0.0.1", port), Stand_in).serve_forever()
EOF
server=$!
sudo mkdir -p /run/systemd/system/decky-reloaded.service.d
printf '[Service]\nEnvironment=DRL_GITHUB_TEST_URL=http://127.0.0.1:%s\n' "$PORT" \
    | sudo tee /run/systemd/system/decky-reloaded.service.d/update-test.conf >/dev/null
sudo systemctl daemon-reload
sudo systemctl restart decky-reloaded

echo "== the old version updates itself"
old_app=$(readlink /var/lib/decky-reloaded/app)
sudo "$PY" - "$VERSION" "$old_app" <<'EOF' || fail "the update did not finish"
import asyncio, itertools, json, os, sys, time
import aiohttp

version, old_app = sys.argv[1:]
ids = itertools.count(1)

async def connect(s):
    for _ in range(120):
        try:
            async with s.get("http://127.0.0.1:1337/auth/token") as r:
                if r.status == 200:
                    return await s.ws_connect(f"http://127.0.0.1:1337/ws?auth={await r.text()}")
        except aiohttp.ClientError:
            pass
        await asyncio.sleep(1)
    sys.exit("the loader does not answer")

async def call(ws, route, *args):
    n = next(ids)
    await ws.send_json({"type": 0, "id": n, "route": route, "args": list(args)})
    while True:
        msg = json.loads((await ws.receive(timeout=600)).data)
        if msg.get("id") == n:
            if "error" in msg:
                sys.exit(f"{route}: {msg['error']}")
            return msg.get("result")

async def main():
    async with aiohttp.ClientSession() as s:
        ws = await connect(s)
        before = (await call(ws, "drl/about"))["version"]
        info = await call(ws, "updater/check_for_updates")
        print(f"{before} sees {info['remote']['tag_name']}")
        assert info["remote"]["tag_name"] == f"v{version}", info
        await call(ws, "updater/do_update")
        print("downloaded, restarting")
        # the old version watches the new one start and keeps it once it has answered for a while
        deadline = time.monotonic() + 240
        while time.monotonic() < deadline:
            await asyncio.sleep(2)
            # once kept, the old version stays as the one to go back to (docs/design/rescue.md)
            try:
                with open("/var/lib/decky-reloaded/previous") as f:
                    kept = f.read().strip() == old_app and not os.path.exists("/var/lib/decky-reloaded/trial")
            except FileNotFoundError:
                kept = False
            done = kept or not os.path.exists(f"/var/lib/decky-reloaded/{old_app}")
            if done and os.readlink("/var/lib/decky-reloaded/app") != old_app:
                break
        else:
            sys.exit("the old version was not replaced in 4 minutes")
        ws = await connect(s)
        now = (await call(ws, "drl/about"))["version"]
        print(f"now {now}")
        assert now == version, now
        assert await call(ws, "drl/failed_update") is None

asyncio.run(main())
EOF
systemctl is-active --quiet decky-reloaded || fail "the service is not running"
echo "ALL OK"
