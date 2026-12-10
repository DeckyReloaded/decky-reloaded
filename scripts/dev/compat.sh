#!/usr/bin/env bash
# The contract test against the Decky baseline (user mode; root mode has no baseline yet): the Python backend alone,
# then behind the core (Rust routes used), then the core with the Python host only (docs/design/python-host.md). Refuses a core binary older than the Rust sources.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
cd "$REPO"
fresh_core
tmp=$(mktemp -d); cp "$core" "$tmp/drl-core"; chmod +x "$tmp/drl-core"
failed=()
for front in python core host; do
    args=(--compare tests/compat/baseline/decky-374ac9b-user.json)
    [ $front = python ] || args+=(--core "$tmp/drl-core")
    [ $front = host ] && args+=(--host)
    bash tests/compat/run-local.sh "${args[@]}" > "$tmp/$front.log" 2>&1 || failed+=("$front")
    echo "$front: $(grep -E "IDENTICAL|DIFFERENT" "$tmp/$front.log" || echo "no result, see $tmp/$front.log")"
    grep -q IDENTICAL "$tmp/$front.log" || failed+=("$front not identical")
done
if [ ${#failed[@]} = 0 ]; then echo "ALL OK"; else printf 'FAIL: %s\n' "${failed[@]}"; exit 1; fi
