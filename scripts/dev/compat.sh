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
if [ $result = 0 ]; then echo "ALL OK"; else echo "FAIL: see $tmp/log"; exit 1; fi
