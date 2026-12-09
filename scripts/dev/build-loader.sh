#!/usr/bin/env bash
# Builds PluginLoader like CI does (PyInstaller) from a private copy of the backend, with a standalone CPython 3.14
# (python-build-standalone via uv), which has the shared libpython PyInstaller needs. Version: $1, default 0.1.0.
set -euo pipefail
. "$(dirname "$0")/lib.sh"
W=$HOME/.cache/drl-build
V=$HOME/.cache/drl-build-venv
UV=$HOME/.cache/drl-uv/bin/uv
if [ ! -x "$UV" ]; then
    python3.14 -m venv --without-pip "$HOME/.cache/drl-uv"
    "$HOME/.cache/drl-uv/bin/python" "$(ls /usr/share/python-wheels/pip-*.whl | tail -1)/pip" install -q uv
fi
"$UV" python install -q 3.14.8  # the version CI uses (build.yml)
PY="$("$UV" python find 3.14.8 --managed-python)"
rm -rf "$W" "$V"; mkdir -p "$W"
cp -r "$REPO/backend" "$W/backend"
cd "$W/backend"
rm -rf dist build
sed -i "s/^version = \"0.0.0\".*/version = \"${1:-0.1.0}\"/" pyproject.toml
sed -i 's/^requires = .*/requires = ["poetry-core>=1.0.0"]/; s/^build-backend = .*/build-backend = "poetry.core.masonry.api"/' pyproject.toml
"$PY" -m venv "$V"
"$V/bin/pip" install -q pyinstaller
"$V/bin/pip" install -q .
DECKY_REPO=DeckyReloaded/decky-reloaded DECKY_BRANCH=main DECKY_PR= "$V/bin/pyinstaller" -y pyinstaller.spec > "$W/pyinstaller.log" 2>&1 \
    || { tail -30 "$W/pyinstaller.log"; exit 1; }
mkdir -p "$REPO/target/dev"
cp dist/PluginLoader "$REPO/target/dev/PluginLoader"
echo "built $REPO/target/dev/PluginLoader ($("$V/bin/python" -c "import importlib.metadata as m; print(m.version('decky_loader'))"))"
