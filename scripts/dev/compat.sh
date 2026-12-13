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
# drl-plugin's main.py under a stand-in for Decky, with the backend fresh_core checked
DRL_REQUIRE_RUST_BACKEND=1 python3.14 -W error -m unittest tests/compat/test_shim.py > "$tmp/shim" 2>&1 \
    && echo "shim: OK" || { tail -20 "$tmp/shim"; result=1; }
if [ $result = 0 ]; then echo "ALL OK"; else echo "FAIL: see $tmp/log"; exit 1; fi
