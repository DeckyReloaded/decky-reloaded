#!/usr/bin/env bash
# Run the backend contract test locally (Linux or WSL) with Python 3.14 in a private venv.
# Extra arguments go to run.py, e.g. --out result.json --compare baseline/decky-user.json
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
venv="${DRL_COMPAT_VENV:-$HOME/.cache/drl-compat-venv}"
if [ ! -x "$venv/bin/pip" ]; then
    rm -rf "$venv"
    if ! python3.14 -m venv "$venv" 2>/dev/null; then
        # Ubuntu without python3.14-venv: bootstrap pip from the system wheel instead.
        rm -rf "$venv"
        python3.14 -m venv --without-pip "$venv"
        wheel="$(ls /usr/share/python-wheels/pip-*.whl | tail -1)"
        "$venv/bin/python" "$wheel/pip" install -q pip
    fi
fi
"$venv/bin/pip" install -q -r "$here/requirements.txt"
exec "$venv/bin/python" -I "$here/run.py" "$@"
