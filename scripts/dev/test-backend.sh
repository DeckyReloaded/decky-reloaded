#!/usr/bin/env bash
# Backend and installer unit tests (like CI), then the pyright error count of the working tree against HEAD.
# Fails when a test fails or the count grew. The tests of tests/compat need the core: compat.sh.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
dev_venv
cd "$REPO"
failed=()
for dir in tests/backend tests/installer; do
    out=$("$VENV/bin/python" -W error -m unittest discover -s "$dir" 2>&1) || failed+=("$dir")
    echo "$dir: $(echo "$out" | tail -3 | tr '\n' ' ')"
done
count() { (cd "$1" && "$VENV/bin/pyright" --pythonpath "$VENV/bin/python" 2>&1 | tail -1 | grep -o '^[0-9]*'); }
now=$(count backend)
head_dir=$(mktemp -d)
git archive HEAD backend | tar -x -C "$head_dir"
before=$(count "$head_dir/backend")
rm -rf "$head_dir"
echo "pyright errors: $now (HEAD: $before)"
[ "${now:-999999}" -le "${before:-0}" ] || failed+=("pyright: $now errors, HEAD has $before")
if [ ${#failed[@]} = 0 ]; then echo "ALL OK"; else printf 'FAIL: %s\n' "${failed[@]}"; exit 1; fi
