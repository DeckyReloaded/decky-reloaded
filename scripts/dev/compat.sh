#!/usr/bin/env bash
# The contract test against the Decky baseline (user mode; root mode has no baseline yet): the Python backend alone,
# then behind the core (Rust routes used). Refuses a core binary older than the Rust sources.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
cd "$REPO"
core=target/x86_64-unknown-linux-musl/release/drl-core
[ -f "$core" ] || { echo "build $core first: cargo build --release -p drl-core --target x86_64-unknown-linux-musl"; exit 1; }
newer=$(find crates Cargo.toml Cargo.lock -newer "$core" -type f | head -1)
[ -z "$newer" ] || { echo "$core is older than $newer: build it again (cargo build --release ...)"; exit 1; }
tmp=$(mktemp -d); cp "$core" "$tmp/drl-core"; chmod +x "$tmp/drl-core"
failed=()
for front in python core; do
    args=(--compare tests/compat/baseline/decky-374ac9b-user.json)
    [ $front = core ] && args+=(--core "$tmp/drl-core")
    bash tests/compat/run-local.sh "${args[@]}" > "$tmp/$front.log" 2>&1 || failed+=("$front")
    echo "$front: $(grep -E "IDENTICAL|DIFFERENT" "$tmp/$front.log" || echo "no result, see $tmp/$front.log")"
    grep -q IDENTICAL "$tmp/$front.log" || failed+=("$front not identical")
done
if [ ${#failed[@]} = 0 ]; then echo "ALL OK"; else printf 'FAIL: %s\n' "${failed[@]}"; exit 1; fi
