#!/usr/bin/env bash
# Starts the files scripts/pack.sh made, for this machine's CPU, with one plugin that imports every shared package:
#   scripts/check-release.sh <folder with the .tar.gz files>
# Uses sudo: the program runs as root, as its service does, and a packed Python has to be in /opt. Refuses a machine that has DeckyReloaded.
set -euo pipefail
[ "$(uname -m)" = x86_64 ] && CPU=x86_64 || CPU=arm64
[ ! -e /var/lib/decky-reloaded ] || { echo "DeckyReloaded is installed here"; exit 1; }
W=$(mktemp -d); chmod 755 "$W"  # the plugin runs as the user
NAME=$(tar -xzOf "$1/decky-reloaded-$CPU.tar.gz" app/python)
trap '[ -z "${core:-}" ] || sudo kill "$core" 2>/dev/null || true; wait 2>/dev/null || true; sudo rm -rf "$W"; sudo rm -rf "/opt/decky-reloaded/$NAME"; sudo rmdir /opt/decky-reloaded 2>/dev/null || true' EXIT
tar -xzf "$1/decky-reloaded-$CPU.tar.gz" -C "$W"
sudo mkdir -p /opt/decky-reloaded
sudo tar -xzf "$1/$NAME-$CPU.tar.gz" -C /opt/decky-reloaded
mkdir -p "$W/homebrew/plugins/check"
echo '{"name": "Check", "author": "x", "flags": [], "api_version": 1}' > "$W/homebrew/plugins/check/plugin.json"
cat > "$W/homebrew/plugins/check/main.py" <<'EOF'
import ctypes, curses, hashlib, sqlite3, ssl, zlib, zoneinfo, lzma, bz2, uuid, multiprocessing, http.server, logging.handlers
import aiohttp, aiohttp_cors, aiohttp_jinja2, certifi, jinja2, multidict, packaging, setproctitle, watchdog.observers, yarl
import decky, decky_plugin, helpers, settings
class Plugin:
    async def _main(self):
        ssl.create_default_context(cafile=certifi.where())
        decky.logger.info("plugin works, " + decky.DECKY_VERSION)
EOF
port=18337
sudo env -i PATH="$PATH" UNPRIVILEGED_USER="${SUDO_USER:-$(id -un)}" UNPRIVILEGED_PATH="$W/homebrew" PRIVILEGED_PATH="$W/homebrew" SERVER_PORT=$port \
    "$W/app/drl-core" > "$W/log" 2>&1 & core=$!
for _ in $(seq 40); do grep -q "plugin works" "$W/log" && break; sleep 0.5; done
panel=$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/frontend/index.js" || true)
cat "$W/log"
grep -q "plugin works" "$W/log" || { echo "::error::the plugin did not start"; exit 1; }
[ "$panel" = 200 ] || { echo "::error::no panel: $panel"; exit 1; }
[ "$(stat -c %Y "$W/app/backend/decky_loader/static/index.js")" -gt 1700000000 ] || { echo "::error::the panel's files have no real date"; exit 1; }
echo "$CPU works"
