#!/usr/bin/env bash
# The contract test against the Decky baseline in user mode (CI also runs root mode, against Decky run as root on the
# same machine). Refuses a core binary older than the Rust sources.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
cd "$REPO"
fresh_core
tmp=$(mktemp -d); cp "$core" "$tmp/drl-core"; chmod +x "$tmp/drl-core"
bash tests/compat/run-local.sh --compare tests/compat/baseline/decky-374ac9b-user.json --core "$tmp/drl-core" > "$tmp/log" 2>&1
result=$?
grep -E "IDENTICAL|DIFFERENT" "$tmp/log" || tail -20 "$tmp/log"
# drl-plugin's main.py under a stand-in for Decky, and diff.py on its fixture, with the backends fresh_core checked
DRL_REQUIRE_RUST_BACKEND=1 python3.14 -W error -m unittest tests/compat/test_shim.py tests/compat/test_diff.py > "$tmp/shim" 2>&1 \
    && echo "shim and diff.py: OK" || { tail -20 "$tmp/shim"; result=1; }
# the Rust plugin on Decky as released (its frozen PluginLoader), not only on Decky's code
released=$(python3.14 tests/compat/released_decky.py fetch) \
    && bash tests/compat/run-local.sh --keep --out "$tmp/released.json" -- "$released" > "$tmp/released" 2>&1 \
    && kept=$(sed -n 's/^kept //p' "$tmp/released" | tail -1) && cp "$kept/loader.log" "$tmp/released.log" && rm -rf "$kept" \
    && python3.14 tests/compat/released_decky.py check "$tmp/released.json" "$tmp/released.log" || { tail -5 "$tmp/released"; result=1; }
if [ $result = 0 ]; then echo "ALL OK"; else echo "FAIL: see $tmp/log"; exit 1; fi
