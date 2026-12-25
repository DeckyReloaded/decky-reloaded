#!/usr/bin/env bash
# Packs a release for one CPU (docs/design/python-host.md, "Files"):
#   scripts/pack.sh x86_64|arm64 <drl-core for that CPU> <version, e.g. 0.1.0> <output folder>
# decky-reloaded-<cpu>.tar.gz   the core, the Python host, the panel (built before: frontend, `pnpm run build`)
# python-<version>-<id>-<cpu>.tar.gz   CPython with the packages plugins find; <id> changes with what is inside
# Runs on Linux x86_64 for both. Build info from DECKY_REPO and DECKY_BRANCH. Plugins are told the version of the
# newest stable Decky Loader (scripts/decky_release.py).
set -euo pipefail
[ $# = 4 ] || { sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
CPU=$1 CORE=$(realpath "$2") VERSION=$3
mkdir -p "$4"; OUT=$(realpath "$4")
cd "$(dirname "$0")/.."

PYTHON=3.14.11 BUILD=20261208  # github.com/astral-sh/python-build-standalone
SHA_x86_64=93d340a59969c47302e6f8e2a4fd8014d01f83996062dc3c3881a6f57ed86d3e
SHA_aarch64=21f1164afe6e7c5908b46d4b0759bb6dc7d7bb89fb8f1e5bbcdddfd9cd3adb35
case "$CPU" in
    x86_64) MACHINE=x86_64 ;;
    arm64) MACHINE=aarch64 ;;
    *) echo "unknown CPU: $CPU"; exit 2 ;;
esac
[ -f backend/decky_loader/static/index.js ] || { echo "the panel is not built: run build in frontend/"; exit 1; }

CACHE="${DRL_PYTHON_CACHE:-$HOME/.cache/drl-python}"
mkdir -p "$CACHE"
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT

cpython() {  # machine, folder: the checked CPython for it
    local name="cpython-$PYTHON+$BUILD-$1-unknown-linux-gnu-install_only_stripped.tar.gz" sha="SHA_$1"
    if ! echo "${!sha}  $CACHE/$name" | sha256sum -c --status 2>/dev/null; then
        curl -fsSL --retry 3 -o "$CACHE/$name" \
            "https://github.com/astral-sh/python-build-standalone/releases/download/$BUILD/${name/+/%2B}"
        echo "${!sha}  $CACHE/$name" | sha256sum -c --quiet
    fi
    mkdir -p "$2"
    tar -xzf "$CACHE/$name" -C "$2" --strip-components=1
}

# This machine's own copy of the same CPython gets the packages and compiles: what it compiles fits both CPUs.
cpython x86_64 "$W/tools"
tool() { "$W/tools/bin/python3.14" -B "$@"; }

# The packages poetry.lock has for the backend, with their checksums.
tool - > "$W/requirements.txt" <<'EOF'
import tomllib
for p in tomllib.load(open("backend/poetry.lock", "rb"))["package"]:
    if "main" in p.get("groups", ["main"]) and "sys_platform" not in str(p.get("markers", "")):
        print(p["name"] + "==" + p["version"], *(f"--hash={f['hash']}" for f in p["files"]))
EOF

P=$W/python L=$W/python/lib/python3.14
cpython "$MACHINE" "$P"
rm -rf "$P"/{include,share} "$P"/lib/{libpython*,pkgconfig,tcl*,tk*,itcl*,thread*,libtcl*,libtk*} \
    "$L"/{test,idlelib,tkinter,turtledemo,ensurepip,pydoc_data,config-*} "$L"/lib-dynload/_tkinter* \
    "$L"/site-packages/* "$L/EXTERNALLY-MANAGED"
find "$P/bin" -mindepth 1 ! -name python3.14 ! -name python3 -delete
tool -m pip install -q --disable-pip-version-check --no-deps --no-compile --require-hashes --only-binary=:all: \
    --python-version 3.14 --implementation cp --platform "manylinux_2_17_$MACHINE" --platform "manylinux2014_$MACHINE" \
    --platform "manylinux_2_28_$MACHINE" --target "$L/site-packages" -r "$W/requirements.txt"
rm -rf "$L"/site-packages/{bin,*.dist-info/RECORD}  # both have the path of this temporary folder
find "$P" -name __pycache__ -prune -exec rm -rf {} +
ID=$(cd "$P" && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -c1-8)
NAME=python-$PYTHON-$ID
mv "$P" "$W/$NAME"
# the .pyc files do not look at the .py files' dates, and say the path the files get
compile() { tool -m compileall -q --invalidation-mode unchecked-hash -s "$W" -p "$2" "$1"; }
compile "$W/$NAME/lib/python3.14" /opt/decky-reloaded

A=$W/app
mkdir -p "$A/backend"
install -m 755 "$CORE" "$A/drl-core"
cp dist/decky-reloaded.service dist/decky-reloaded-rescue.desktop dist/io.github.deckyreloaded.installer.desktop \
    dist/icon.svg LICENSE NOTICE dist/THIRD-PARTY.txt "$A/"
# the installer this version switches back and goes back to Decky Loader with, also offline (docs/design/rescue.md); as
# released (the Release workflow takes it from here), so it still takes a newer installer when one is out. Its window is in the
# same file: one download, one checksum, always the same version
{ sed "s/^INSTALLER_RELEASE=\"\"$/INSTALLER_RELEASE=\"v$VERSION\"/" dist/decky-reloaded.sh; echo "#WINDOW"; cat dist/installer-window.py; } \
    > "$A/decky-reloaded.sh"
grep -qxF "INSTALLER_RELEASE=\"v$VERSION\"" "$A/decky-reloaded.sh" || { echo "the installer has no INSTALLER_RELEASE line"; exit 1; }
cp backend/drl_host.py "$A/backend/"
tar -c -C backend --exclude=__pycache__ --exclude='*.map' decky_loader | tar -x -C "$A/backend"
mkdir "$A/backend/decky_loader-$VERSION.dist-info"
printf 'Metadata-Version: 2.1\nName: decky_loader\nVersion: %s\n' "$VERSION" \
    > "$A/backend/decky_loader-$VERSION.dist-info/METADATA"
DECKY_VERSION=$(tool scripts/decky_release.py version)
DECKY_VERSION=$DECKY_VERSION tool - > "$A/backend/build.json" <<'EOF'
import json, os
get = os.environ.get
info = {"DECKY_PACKAGED_BUILD": "1", "DECKY_NOCONSOLE": "0", "DECKY_REPO": get("DECKY_REPO") or "DeckyReloaded/decky-reloaded",
        "DECKY_BRANCH": get("DECKY_BRANCH") or "main", "DECKY_VERSION": os.environ["DECKY_VERSION"]}
print(json.dumps(info))
EOF
compile "$A/backend" /var/lib/decky-reloaded
echo "$NAME" > "$A/python"

pack() {  # output, what, the files' date
    tar -c -C "$W" --sort=name --mtime="$3" --owner=0 --group=0 --numeric-owner --mode=u+rwX,go+rX,go-w "$2" | gzip -9n > "$OUT/$1"
    echo "$OUT/$1: $(stat -c %s "$OUT/$1" | numfmt --to=iec) packed, $(du -sh "$W/$2" | cut -f1) unpacked"
}
rm -f "$OUT/decky-reloaded-$CPU.tar.gz" "$OUT"/python-*-"$CPU.tar.gz"
# Steam keeps the panel's files and takes one of the same date and size as unchanged.
pack "decky-reloaded-$CPU.tar.gz" app "@$(date +%s)"
pack "$NAME-$CPU.tar.gz" "$NAME" @0  # the same files give the same archive
