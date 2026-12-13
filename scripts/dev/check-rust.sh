#!/usr/bin/env bash
# All Rust checks from Git Bash on Windows: format, clippy (Windows and Linux), tests on Windows, Linux tests in WSL
# (built for musl here), cargo deny, the third-party licenses of a release. Ends with "ALL OK" or the list of what failed.
set -uo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO"
musl=x86_64-unknown-linux-musl
failed=()

cargo fmt --all -- --check >/dev/null || failed+=("cargo fmt (run: cargo fmt --all)")
cargo clippy --all-targets -q -- -D warnings || failed+=("clippy (Windows)")
cargo clippy --all-targets -q --target $musl -- -D warnings || failed+=("clippy (Linux)")

out=$(cargo test --workspace 2>&1)
echo "$out" | grep -E "test result|panicked"
echo "$out" | grep -qE "test result: FAILED|panicked|error(\[|:)" && failed+=("tests (Windows)")

list=$(mktemp)
cargo test --workspace --target $musl --no-run --message-format=json 2>/dev/null \
    | grep -o '"executable":"[^"]*"' \
    | sed -e 's/"executable":"//' -e 's/"$//' -e 's#\\\\#/#g' -e 's#^\([A-Za-z]\):#/mnt/\L\1#' \
    | grep -E -- '-[0-9a-f]{16}$' > "$list"  # test harnesses only, not the drl-core binary
[ -s "$list" ] || failed+=("no Linux test binaries built")
script='ok=0; while IFS= read -r t; do r=$("$t" 2>&1 | grep -E "test result|panicked"); echo "Linux $(basename "$t"): $r";
        echo "$r" | grep -q "test result: ok" || ok=1; done; exit $ok'
MSYS_NO_PATHCONV=1 wsl.exe -e bash -c "$script" < "$list" || failed+=("tests (Linux, WSL)")
# what only root can do: owners of plugin files, given to WSL's own user
user=$(MSYS_NO_PATHCONV=1 wsl.exe -e whoami | tr -d '\r')
owners=$(grep -E '/drl_core-[0-9a-f]{16}$' "$list" | MSYS_NO_PATHCONV=1 wsl.exe -u root -e \
    env UNPRIVILEGED_USER="$user" bash -c 'while IFS= read -r t; do "$t" --ignored owners 2>&1; done')
echo "$owners" | grep -q "ok. 2 passed" || { echo "$owners"; failed+=("owners (Linux, root)"); }
rm -f "$list"

cargo deny check 2>&1 | tail -1 | grep -q "advisories ok, bans ok, licenses ok, sources ok" || failed+=("cargo deny")
python scripts/third-party.py --check >/dev/null || failed+=("dist/THIRD-PARTY.txt (run: python scripts/third-party.py)")

if [ ${#failed[@]} = 0 ]; then echo "ALL OK"; else printf 'FAIL: %s\n' "${failed[@]}"; exit 1; fi
