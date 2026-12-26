#!/usr/bin/env bash
# Backend and installer unit tests (like CI), then the pyright error count of the working tree against HEAD.
# Fails when a test fails or the count grew. The tests of tests/compat need the core: compat.sh.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
dev_venv
cd "$REPO"
failed=()
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
"$VENV/bin/python" -W error -m unittest discover -s tests/backend >"$logs/backend" 2>&1 || touch "$logs/backend.failed" &
# the installer's tests mostly wait, so parts of them run at once
(cd tests/installer && "$VENV/bin/python" - >"$logs/ids") <<'EOF'
import unittest
def ids(suite):
    for test in suite:
        yield from ids(test) if isinstance(test, unittest.TestSuite) else [test.id()]
print("\n".join(ids(unittest.defaultTestLoader.discover("."))))
EOF
split -n r/12 "$logs/ids" "$logs/installer."
for part in "$logs"/installer.??; do
    (cd tests/installer && xargs -a "$part" "$VENV/bin/python" -W error -m unittest) >"$part.log" 2>&1 || touch "$part.failed" &
done
wait
echo "tests/backend: $(tail -3 "$logs/backend" | tr '\n' ' ')"
[ ! -e "$logs/backend.failed" ] || { failed+=(tests/backend); tail -40 "$logs/backend"; }
all=$(wc -l <"$logs/ids")
ran=$(grep -h '^Ran' "$logs"/installer.*.log | awk '{n += $2} END {print n + 0}')
echo "tests/installer: ran $ran of $all"
[ "$all" -gt 0 ] && [ "$ran" = "$all" ] || failed+=("tests/installer: ran $ran of $all")
for part in "$logs"/installer.*.failed; do
    [ -e "$part" ] || continue
    failed+=(tests/installer); tail -40 "${part%.failed}.log"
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
