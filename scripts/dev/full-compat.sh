#!/usr/bin/env bash
# The full compatibility test (docs/design/full-compat-test.md): real plugins on Decky and on DeckyReloaded, each in
# a sandbox. Arguments go to tests/compat/full.py, e.g. --out ~/drl-full --jobs 20
set -euo pipefail
. "$(dirname "$0")/lib.sh"
cd "$REPO"
fresh_core
dev_venv
exec "$VENV/bin/python" -I tests/compat/full.py "$@"
