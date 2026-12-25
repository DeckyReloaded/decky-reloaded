#!/usr/bin/env bash
# Does the core read and unpack plugins like Decky? Compares installed.rs with PluginWrapper and installer.rs with
# Python's zipfile on the real plugins that scripts/dev/full-compat.sh keeps in ~/.cache/drl-full-zips. Build the test first (Git Bash):
# cargo test -p drl-core --lib --no-run --target x86_64-unknown-linux-musl
set -euo pipefail
. "$(dirname "$0")/lib.sh"
dev_venv
cd "$REPO"
test_binary=""
for candidate in $(ls -t target/x86_64-unknown-linux-musl/debug/deps/drl_core-* | grep -v '\.'); do
    if [ "$candidate" -nt crates/drl-core/src/installed.rs ] && [ "$candidate" -nt crates/drl-core/src/installer.rs ] && "$candidate" --list --ignored 2>/dev/null | grep -q same_as_decky; then
        test_binary=$candidate
        break
    fi
done
[ -n "$test_binary" ] || { echo "FAIL: no fresh test binary, see the top of this script"; exit 1; }
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
python3.14 scripts/decky_release.py source "$dir"
CHOWN_PLUGIN_PATH=0 UNPRIVILEGED_PATH="$dir/home" "$VENV/bin/python" -I tests/compat/metadata.py "$dir/plugins" "$dir/backend"
DRL_METADATA_DIR="$dir/plugins" "$test_binary" --ignored --nocapture same_as_decky | grep -E "Decky|compared|result" \
    || { echo "FAIL: see above"; exit 1; }
mkdir "$dir/zips"
"$VENV/bin/python" -I - "$dir/zips" <<'PY'
import hashlib, json, shutil, sys, zipfile
from pathlib import Path
out = Path(sys.argv[1])
expected = {}
for path in sorted((Path.home() / ".cache/drl-full-zips").glob("*.zip")):
    target = out / "unpacked"
    try:
        zipfile.ZipFile(path).extractall(target)
        expected[str(path)] = {str(p.relative_to(target)): hashlib.sha256(p.read_bytes()).hexdigest()[:16]
                               for p in target.rglob("*") if p.is_file()}
    except Exception as e:
        print(f"Python cannot unpack {path.name}: {e}")
        expected[str(path)] = None
    shutil.rmtree(target, ignore_errors=True)
(out / "expected.json").write_text(json.dumps(expected))
PY
DRL_ZIPS_DIR="$dir/zips" "$test_binary" --ignored --nocapture same_files_as_python | grep -E "different|result"     || { echo "FAIL: see above"; exit 1; }
echo "ALL OK"
