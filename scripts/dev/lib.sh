# shellcheck shell=bash
# Shared by the WSL scripts: the repository root and a Python 3.14 venv with the backend's dependencies and pyright.
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VENV="${DRL_DEV_VENV:-$HOME/.cache/drl-dev-venv}"
dev_venv() {
    if [ ! -x "$VENV/bin/pyright" ]; then
        rm -rf "$VENV"
        python3.14 -m venv --without-pip "$VENV"
        "$VENV/bin/python" "$(ls /usr/share/python-wheels/pip-*.whl | tail -1)/pip" install -q pip
        "$VENV/bin/pip" install -q "$REPO/backend" pyright
    fi
}
# The release core in $core and the contract test's Rust backend, refused when missing or older than the Rust sources.
fresh_core() {
    core=target/x86_64-unknown-linux-musl/release/drl-core
    local backend=target/x86_64-unknown-linux-musl/release/compat-rust-backend
    for built in "$core:crates/drl-core crates/drl-settings" "$backend:crates/drl-plugin tests/compat/rust-backend"; do
        local sources="${built#*:}" built="${built%%:*}"
        [ -f "$built" ] || { echo "build $built first: cargo build --release -p drl-core -p compat-rust-backend --target x86_64-unknown-linux-musl"; exit 1; }
        # shellcheck disable=SC2086 # two folders
        newer=$(find $sources Cargo.toml Cargo.lock -newer "$built" -type f -not -path 'crates/*/tests/*' | head -1)
        [ -z "$newer" ] || { echo "$built is older than $newer: build it again (cargo build --release ...)"; exit 1; }
    done
}
