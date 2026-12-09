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
# The release core in $core, refused when it is missing or older than the Rust sources.
fresh_core() {
    core=target/x86_64-unknown-linux-musl/release/drl-core
    [ -f "$core" ] || { echo "build $core first: cargo build --release -p drl-core --target x86_64-unknown-linux-musl"; exit 1; }
    newer=$(find crates Cargo.toml Cargo.lock -newer "$core" -type f | head -1)
    [ -z "$newer" ] || { echo "$core is older than $newer: build it again (cargo build --release ...)"; exit 1; }
}
