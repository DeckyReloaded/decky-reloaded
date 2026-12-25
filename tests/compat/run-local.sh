#!/usr/bin/env bash
# Run the backend contract test locally (Linux or WSL) with Python 3.14 in a private venv, and in a network of its own:
# the stand-in for Steam needs port 8080, and any other loader running here would connect to it.
# Extra arguments go to run.py, e.g. --core target/x86_64-unknown-linux-musl/release/drl-core --compare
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
"$venv/bin/python" "$here/../../scripts/decky_release.py" fetch
# shellcheck disable=SC2016 # for the inner shell
exec unshare --user --map-root-user --net bash -c \
    'ip link set lo up; user=$1 group=$2; shift 2; exec unshare --user --map-user="$user" --map-group="$group" "$@"' \
    network "$(id -u)" "$(id -g)" "$venv/bin/python" -I "$here/run.py" "$@"
