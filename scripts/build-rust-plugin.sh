#!/usr/bin/env bash
# Builds a plugin with a backend in Rust for both processors and packs the ZIP both loaders install (docs/plugins/rust.md):
#
#   scripts/build-rust-plugin.sh <plugin folder> [out folder]
#
# The folder holds Cargo.toml (a binary called `backend`), plugin.json, package.json and dist/; main.py is drl-plugin's
# shim unless the folder has its own. Needs only cargo with the musl targets: rust-lld links them, no C compiler.
# Writes <out>/<folder name>/ and <out>/<folder name>.zip. PYTHON names the Python for the ZIP (python3 by default).
set -euo pipefail
src="$(cd "$1" && pwd)"
out="$(mkdir -p "${2:-$src/out}" && cd "${2:-$src/out}" && pwd)"
name="$(basename "$src")"
shim="$(cd "$(dirname "$0")/../crates/drl-plugin/shim" && pwd)/main.py"

pack="$out/$name"
rm -rf "$pack" "$out/$name.zip"
mkdir -p "$pack/bin"
for target in x86_64 aarch64; do
    cargo build --release --manifest-path "$src/Cargo.toml" --target "$target-unknown-linux-musl" --bin backend \
        --target-dir "$out/target"
    cp "$out/target/$target-unknown-linux-musl/release/backend" "$pack/bin/backend-$target"
done
cp "$src/plugin.json" "$src/package.json" "$pack/"
cp -r "$src/dist" "$pack/"
if [ -f "$src/main.py" ]; then cp "$src/main.py" "$pack/"; else cp "$shim" "$pack/"; fi
for extra in LICENSE README.md defaults; do
    if [ -e "$src/$extra" ]; then cp -r "$src/$extra" "$pack/"; fi
done
(cd "$out" && "${PYTHON:-python3}" -m zipfile -c "$name.zip" "$name")
echo "$out/$name.zip"
