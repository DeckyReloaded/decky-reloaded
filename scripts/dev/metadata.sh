#!/usr/bin/env bash
# Does the core read plugins like the backend? Compares installed.rs with PluginWrapper on the real plugins that
# scripts/dev/full-compat.sh keeps in ~/.cache/drl-full-zips. Build the test first (Git Bash):
# cargo test -p drl-core --lib --no-run --target x86_64-unknown-linux-musl
set -euo pipefail
. "$(dirname "$0")/lib.sh"
dev_venv
cd "$REPO"
test_binary=""
for candidate in $(ls -t target/x86_64-unknown-linux-musl/debug/deps/drl_core-* | grep -v '\.'); do
    if [ "$candidate" -nt crates/drl-core/src/installed.rs ] && "$candidate" --list --ignored 2>/dev/null | grep -q same_as_the_backend; then
        test_binary=$candidate
        break
    fi
done
[ -n "$test_binary" ] || { echo "FAIL: no fresh test binary, see the top of this script"; exit 1; }
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
CHOWN_PLUGIN_PATH=0 UNPRIVILEGED_PATH="$dir/home" "$VENV/bin/python" -I tests/compat/metadata.py "$dir/plugins"
DRL_METADATA_DIR="$dir/plugins" "$test_binary" --ignored --nocapture same_as_the_backend | grep -E "backend|compared|result" \
    || { echo "FAIL: see above"; exit 1; }
echo "ALL OK"
