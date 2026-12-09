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
