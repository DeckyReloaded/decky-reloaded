#!/usr/bin/env bash
# The contract test against the newest stable Decky Loader in user mode (CI also runs root mode, against Decky run as
# root on the same machine). Refuses a core binary older than the Rust sources.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
cd "$REPO" || exit
fresh_core
dev_venv
tmp=$(mktemp -d); cp "${core:?}" "$tmp/drl-core"; chmod +x "$tmp/drl-core"
result=0
# the tests of the test itself: drl-plugin's main.py under a stand-in for Decky, diff.py on its fixture, full.py on two plugins
DRL_REQUIRE_RUST_BACKEND=1 "$VENV/bin/python" -W error -m unittest discover -s tests/compat > "$tmp/unit" 2>&1 &
unit=$!
bash tests/compat/run-local.sh --compare --core "$tmp/drl-core" --out "$tmp/result.json" > "$tmp/log" 2>&1 || result=1
grep -E "IDENTICAL|DIFFERENT|^compared|^NOTE" "$tmp/log" || tail -20 "$tmp/log"
# the Rust plugin on Decky as released (its frozen PluginLoader), not only on Decky's code
bash tests/compat/run-local.sh --released --out "$tmp/released.json" > "$tmp/released" 2>&1 || result=1
echo "as released: $(grep -E "IDENTICAL|DIFFERENT" "$tmp/released" || tail -20 "$tmp/released")"
if wait $unit; then echo "tests/compat: OK"; else tail -40 "$tmp/unit"; result=1; fi
if [ $result = 0 ]; then echo "ALL OK"; else echo "FAIL: see $tmp"; exit 1; fi
