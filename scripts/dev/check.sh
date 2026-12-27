#!/usr/bin/env bash
# Every check of this repository with one command, from Git Bash on Windows with WSL (README.md here). Independent ones run
# at once. Prints one line per check, the end of the log of each that failed, then "ALL OK" or the list of failures.
# Not here: the contract test and the installer as root, the update test and the package on ARM64 (CI), the full
# compatibility test (full-compat.sh).
set -uo pipefail
cd "$(dirname "$0")/../.." || exit
logs=$(mktemp -d)

check() {  # name, command…
    local name=$1; shift
    if "$@" > "$logs/$name" 2>&1; then echo "ok    $name"; else echo "FAIL  $name"; echo "$name" >> "$logs/.failed"; fi
}
in_frontend() { (cd frontend && npx -y pnpm@10 "$@"); }
in_wsl() { MSYS_NO_PATHCONV=1 wsl.exe -e bash -l "$@"; }
all_scripts() { git ls-files -z -co --exclude-standard '*.sh' | xargs -0 shellcheck -S error; }

panel() {
    for part in lint typecheck test build; do check "panel-$part" in_frontend run "$part"; done
    in_frontend audit --prod > "$logs/audit" 2>&1 \
        || echo "warn  known vulnerabilities in the panel's packages: $(tail -1 "$logs/audit")"
}
rust() {
    check rust bash scripts/dev/check-rust.sh
    check release-build cargo build --locked --release -p drl-core -p compat-rust-backend --target x86_64-unknown-linux-musl
    check compat in_wsl scripts/dev/compat.sh
}
scripts() {
    check shellcheck all_scripts
    check actionlint env SHELLCHECK_OPTS="-S error" actionlint
}

check panel-install in_frontend install --frozen-lockfile
panel & rust & scripts &
check backend in_wsl scripts/dev/test-backend.sh &
wait
if [ ! -e "$logs/.failed" ]; then rm -rf "$logs"; echo "ALL OK"; exit 0; fi
while read -r name; do echo "--- $name"; tail -15 "$logs/$name"; done < "$logs/.failed"
echo "FAIL: $(paste -sd' ' "$logs/.failed") (logs in $logs)"
exit 1
