#!/usr/bin/env bash
# DeckyReloaded installer.
#
#   decky-reloaded.sh install [--beta | --version TAG]   TAG: a release, also an older one to go back to
#   decky-reloaded.sh install --file PATH --python-file PATH [--sha256 HASH] [--python-sha256 HASH]   local build
#   decky-reloaded.sh uninstall [--keep-files]   go back to Decky Loader
#   decky-reloaded.sh rollback                   switch to the version kept before (offline)
#   decky-reloaded.sh status
#   decky-reloaded.sh report                     a problem report, when the panel or the loader does not start
#   decky-reloaded.sh menu                       interactive (used by the desktop launcher)
#   decky-reloaded.sh rescue                     the rescue page in the browser, else the menu (its shortcut)
#
# One-line install:  curl -fsSL <release>/decky-reloaded.sh | sudo bash -s -- install
#
# The active loader always owns the real ~/homebrew, so plugins find their usual paths. Switching to
# DeckyReloaded parks Decky Loader's folder untouched as ~/homebrew-decky and gives DeckyReloaded a copy;
# going back parks DeckyReloaded's folder as ~/homebrew-reloaded and puts Decky's back exactly as it was.
# Decky Loader's service name becomes another name of DeckyReloaded's service: plugins restart the loader by it, and
# so the two never run together.
set -euo pipefail

REPO="${DRL_REPO:-DeckyReloaded/decky-reloaded}"
# The release this copy comes from, set by the Release workflow; empty in a copy from the repository, which never
# replaces itself with a release's (update_myself).
INSTALLER_RELEASE=""
SYSROOT="${DRL_SYSROOT:-}"  # tests only: prefix for system paths, skips ownership and SELinux changes
SYSTEMCTL="${DRL_SYSTEMCTL:-systemctl}"
PORT="${DRL_PORT:-1337}"
# As the loader's own updates have it: it must answer this many times in a row, within this many seconds.
HEALTH_STEADY="${DRL_HEALTH_STEADY:-10}"
HEALTH_TIMEOUT="${DRL_HEALTH_TIMEOUT:-90}"
UNIT=decky-reloaded.service
DECKY_UNIT=plugin_loader.service
UNIT_DIR="$SYSROOT/etc/systemd/system"
DRL_DIR="$SYSROOT/var/lib/decky-reloaded"
# As the loader's own updates have it (crates/drl-core/src/updater.rs): `app` leads to the version in use, app-a or
# app-b. The Python it names is in /opt, because /var is too small for two on SteamOS; where /opt is read-only (Armada),
# in /var/opt. The core looks in the same two places (crates/drl-core/src/updater.rs, `pythons`).
APP="$DRL_DIR/app"
PYTHONS="$SYSROOT/opt/decky-reloaded"
# The plugins' files, in a folder only root can change; ~/homebrew/plugins leads there (docs/security.md). The service
# file names it too.
BESIDE="$SYSROOT/home/.decky-reloaded"
PLUGINS_DIR="$BESIDE/plugins"
# The rescue page and its shortcut (docs/design/rescue.md).
SHORTCUT=decky-reloaded-rescue.desktop
# Browsers not from Flatpak, for the rescue page when the default one is none.
NATIVE_BROWSERS="firefox chromium google-chrome-stable brave vivaldi-stable microsoft-edge-stable"
[ -z "$SYSROOT" ] || NATIVE_BROWSERS="${DRL_NATIVE_BROWSERS-$NATIVE_BROWSERS}"  # tests only
PROC_NET_TCP=/proc/net/tcp
[ -z "$SYSROOT" ] || PROC_NET_TCP="${DRL_PROC_NET_TCP:-/proc/net/tcp}"  # tests only

find_pythons() {
    [ -d "$PYTHONS" ] || mkdir -p "$PYTHONS" 2>/dev/null || PYTHONS="$SYSROOT/var/opt/decky-reloaded"
}

# Releases are signed offline with this key (docs/design/installer.md, "Signed releases"); the same as dist/release-key.pem.
RELEASE_KEY='-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAGL6/1/tiM+cf6wzqKmf41NIn81G3gjr6Yfsfi9MY1hU=
-----END PUBLIC KEY-----'
# tests only, like SYSROOT: their own key
[ -z "$SYSROOT" ] || [ -z "${DRL_TEST_RELEASE_KEY:-}" ] || RELEASE_KEY="$DRL_TEST_RELEASE_KEY"

say() { printf '==> %s\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

TEMP_PASS='Decky!'

become_root() {
    [ -n "$SYSROOT" ] || [ "$(id -u)" -eq 0 ] && return 0
    [ -f "$0" ] || die "download it first: curl -fsSLO <url> && bash decky-reloaded.sh $*"
    local me
    me="$(id -un)"
    if [ "$(passwd -S "$me" 2>/dev/null | cut -d' ' -f2)" != NP ]; then
        exec sudo bash "$0" "$@"
    fi
    # No admin password (SteamOS default): like Decky Loader, set a temporary one and remove it afterwards.
    local answer
    read -rp "You have no admin password. Set the temporary password '$TEMP_PASS' and remove it when done? [y/N] " answer
    case "$answer" in
        [yY]*) ;;
        *) die "an admin password is needed. Set one with 'passwd', then run this again." ;;
    esac
    printf '%s\n%s\n' "$TEMP_PASS" "$TEMP_PASS" | passwd "$me" >/dev/null 2>&1 \
        || die "could not set the temporary password."
    trap 'printf "%s\n" "$TEMP_PASS" | sudo -S -p "" passwd -d "'"$me"'" >/dev/null 2>&1 || true; sudo -k; echo "==> Temporary password removed."' EXIT
    trap 'exit 130' INT TERM
    printf '%s\n' "$TEMP_PASS" | sudo -S -p "" -v || die "sudo did not accept the temporary password."
    local rc=0
    sudo bash "$0" "$@" || rc=$?
    exit "$rc"
}

resolve_user() {
    TARGET_USER="${DRL_USER:-${SUDO_USER:-}}"
    [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != root ] \
        || die "run this with sudo from your normal user account, not as root."
    USER_HOME="${DRL_USER_HOME:-$(getent passwd "$TARGET_USER" | cut -d: -f6)}"
    [ -d "$USER_HOME" ] || die "home folder of $TARGET_USER not found."
    HOMEBREW="$USER_HOME/homebrew"
    PARK_DECKY="$USER_HOME/homebrew-decky"
    PARK_DRL="$USER_HOME/homebrew-reloaded"
    MARKER="$HOMEBREW/.decky-reloaded"  # present only in DeckyReloaded's folder
    if [ ! -e "$HOMEBREW" ] && [ -e "$PARK_DECKY" ]; then
        say "The last switch was interrupted: putting Decky Loader's folder back first"
        mv "$PARK_DECKY" "$HOMEBREW"
    fi
}

# Checks that switching to DeckyReloaded can finish, before anything is stopped or moved.
check_switch_to_drl() {
    [ -f "$MARKER" ] && return 0
    [ -e "$PARK_DECKY" ] && die "$PARK_DECKY already exists. Move it away and run this again; nothing was changed."
    if [ -d "$HOMEBREW" ] && mountpoint -q "$HOMEBREW" 2>/dev/null; then
        die "~/homebrew is a mount point and cannot be moved aside for Decky Loader. Mount it inside instead (e.g. ~/homebrew/plugins); nothing was changed."
    fi
    [ -e "$PARK_DRL" ] || [ ! -d "$HOMEBREW" ] && return 0
    local need free
    need=$(( $(du -skcH "$HOMEBREW" "$HOMEBREW"/{plugins,settings,data,logs} 2>/dev/null | tail -1 | cut -f1) + 102400 ))
    free="${DRL_FREE_KB:-$(df -Pk "$USER_HOME" | awk 'NR==2 {print $4}')}"
    [ "$free" -gt "$need" ] \
        || die "not enough free space to copy ~/homebrew (needs $(( need / 1024 )) MB); nothing was changed."
}

# The folder or the big ones in it may be links, e.g. to an SD card: the copy gets what is there, not the link.
copy_homebrew() {  # copy
    local dir
    cp -aH --reflink=auto "$HOMEBREW" "$1" || return 1
    for dir in plugins settings data logs; do
        [ -L "$1/$dir" ] && [ -d "$HOMEBREW/$dir" ] || continue
        rm "$1/$dir"
        cp -aH --reflink=auto "$HOMEBREW/$dir" "$1/$dir" || return 1
    done
    # Decky Loader's update channel is about its own releases: DeckyReloaded takes one from the version it installs
    local settings="$1/settings/loader.json"
    if [ -f "$settings" ] && [ ! -L "$settings" ] && command -v jq >/dev/null; then
        jq 'del(.branch)' "$settings" >"$settings.drl" && cat "$settings.drl" >"$settings"
        rm -f "$settings.drl"
    fi
    as_user touch "$1/${MARKER##*/}"
}

switch_to_drl() {
    [ -f "$MARKER" ] && return 0
    if [ -d "$PARK_DRL" ]; then
        say "Restoring DeckyReloaded's plugins and settings"
        if [ -d "$HOMEBREW" ]; then mv "$HOMEBREW" "$PARK_DECKY" || return 1; fi
        mv "$PARK_DRL" "$HOMEBREW" || return 1
    elif [ -d "$HOMEBREW" ]; then
        say "Copying ~/homebrew for DeckyReloaded; Decky Loader keeps the original"
        rm -rf "$HOMEBREW.drl-copy"
        if ! copy_homebrew "$HOMEBREW.drl-copy"; then
            rm -rf "$HOMEBREW.drl-copy"
            return 1
        fi
        mv "$HOMEBREW" "$PARK_DECKY" || { rm -rf "$HOMEBREW.drl-copy"; return 1; }
        mv "$HOMEBREW.drl-copy" "$HOMEBREW" || return 1
    else
        as_user mkdir -p "$HOMEBREW" || return 1
    fi
    as_user touch "$MARKER"
}

switch_to_decky() {
    [ -f "$MARKER" ] || return 0
    mv "$HOMEBREW" "$PARK_DRL"
    if [ -d "$PARK_DECKY" ]; then
        mv "$PARK_DECKY" "$HOMEBREW"
    fi
}

# DeckyReloaded's plugins move to the root's folder, and ~/homebrew/plugins becomes a link there. What is already there
# stays; a plugin of the same name from ~/homebrew is left in ~/homebrew/plugins.left.
own_plugins() {
    local link="$HOMEBREW/plugins" entry
    mkdir -p "$PLUGINS_DIR"
    [ -n "$SYSROOT" ] || { chown root:root "$BESIDE" "$PLUGINS_DIR"; chmod 755 "$BESIDE" "$PLUGINS_DIR"; }
    if [ -L "$link" ]; then
        [ "$(readlink "$link")" = "$PLUGINS_DIR" ] && return 0
        rm "$link"
    elif [ -d "$link" ]; then
        for entry in "$link"/* "$link"/.[!.]*; do
            [ -e "$entry" ] || [ -L "$entry" ] || continue
            [ -e "$PLUGINS_DIR/${entry##*/}" ] || mv "$entry" "$PLUGINS_DIR/" || return 1
        done
        if rmdir "$link" 2>/dev/null; then :; else
            rm -rf "$link.left"
            mv "$link" "$link.left" || return 1
            say "Plugins already in DeckyReloaded's folder are kept; the copies from ~/homebrew are in $link.left"
        fi
    fi
    # earlier versions kept for going back live next to the plugins now
    if [ -d "$HOMEBREW/.drl-previous" ] && [ ! -e "$BESIDE/.drl-previous" ]; then
        mv "$HOMEBREW/.drl-previous" "$BESIDE/" || return 1
    fi
    ln -s "$PLUGINS_DIR" "$link"
    # a plugin that finds ~/homebrew from its own file (../../data) finds it here too
    for entry in settings data logs services; do
        ln -sfn "$HOMEBREW/$entry" "$BESIDE/$entry"
    done
}

# Before going back to Decky Loader: the plugins are files in ~/homebrew/plugins again, as Decky Loader has them.
give_plugins_back() {
    local link="$HOMEBREW/plugins"
    [ -d "$PLUGINS_DIR" ] && [ -L "$link" ] || return 0
    rm "$link"
    mv "$PLUGINS_DIR" "$link" || return 1
    if [ -d "$BESIDE/.drl-previous" ] && [ ! -e "$HOMEBREW/.drl-previous" ]; then
        mv "$BESIDE/.drl-previous" "$HOMEBREW/" || return 1
    fi
    rm -rf "$BESIDE"
}

as_user() {
    if [ -n "$SYSROOT" ] || [ "$(id -u)" -ne 0 ]; then "$@"; else sudo -u "$TARGET_USER" "$@"; fi
}

# Release assets (scripts/pack.sh): decky-reloaded-<cpu>.tar.gz and python-<version>-<cpu>.tar.gz.
find_cpu() {
    local needed="" flag flags
    case "${DRL_ARCH:-$(uname -m)}" in
        x86_64|amd64) CPU=x86_64 needed="aes avx2 adx bmi2 pclmulqdq" ;;
        aarch64|arm64) CPU=arm64 needed="aes sha2 pmull" ;;
        *) die "unsupported CPU architecture $(uname -m)." ;;
    esac
    flags=" $(grep -m1 -iE '^(flags|features)' "${DRL_CPUINFO:-/proc/cpuinfo}" | cut -d: -f2) "
    for flag in $needed; do
        [[ "$flags" == *" $flag "* ]] || die "this CPU is too old for DeckyReloaded (it has no $flag). Nothing was changed."
    done
}

# Sets OLD and NEW: the folder of the version in use (empty: none) and the one for the new version.
find_slots() {
    OLD="$(readlink "$APP" || true)"
    NEW=app-a
    [ "$OLD" != app-a ] || NEW=app-b
}

use_slot() {
    rm -f "$APP.new"
    ln -s "$1" "$APP.new"
    mv -fT "$APP.new" "$APP"
}

# Puts the version before back after the new one did not start; fails when that one does not start either.
back_to_previous() {
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true
    use_slot "$OLD"
    [ ! -f "$DRL_DIR/$UNIT.prev" ] || mv -f "$DRL_DIR/$UNIT.prev" "$UNIT_DIR/$UNIT"
    "$SYSTEMCTL" reset-failed "$UNIT" >/dev/null 2>&1 || true
    "$SYSTEMCTL" daemon-reload
    "$SYSTEMCTL" start "$UNIT" >/dev/null 2>&1 || true
    rm -rf "${DRL_DIR:?}/$NEW" "$DRL_DIR/previous"  # only a version that ran is kept
    remove_unused
    healthy
}

# Leaves the version in use and its Python, and the other version with its Python as `previous` when it can switch back
# by itself, also offline: it has decky-reloaded.sh (docs/design/rescue.md).
remove_unused() {
    local used other python kept="" dir
    used="$(readlink "$APP")"
    python="$(cat "$APP/python")"
    other=app-a; [ "$used" != app-a ] || other=app-b
    rm -f "$DRL_DIR/$UNIT.prev"
    if [ -f "$DRL_DIR/$other/decky-reloaded.sh" ] && kept="$(cat "$DRL_DIR/$other/python" 2>/dev/null)" && [ -n "$kept" ]; then
        echo "$other" >"$DRL_DIR/previous"
    else
        kept=""
        rm -rf "${DRL_DIR:?}/$other" "$DRL_DIR/previous"
    fi
    for dir in "$PYTHONS"/*; do
        [ "${dir##*/}" = "$python" ] || [ "${dir##*/}" = "$kept" ] || rm -rf "$dir"
    done
}

# The version in folder $1, as scripts/pack.sh wrote it.
version_in() {
    sed -n 's/^Version: //p' "$1"/backend/decky_loader-*.dist-info/METADATA 2>/dev/null | head -1 || true
}

# The version kept to switch to, when it is whole (empty: none).
kept_version() {
    local slot python version
    slot="$(cat "$DRL_DIR/previous" 2>/dev/null || true)"
    { [ "$slot" = app-a ] || [ "$slot" = app-b ]; } && [ "$slot" != "$(readlink "$APP" 2>/dev/null)" ] \
        && [ -f "$DRL_DIR/$slot/decky-reloaded.sh" ] && python="$(cat "$DRL_DIR/$slot/python" 2>/dev/null)" \
        && [ -n "$python" ] && [ -d "$PYTHONS/$python" ] || return 0
    version="$(version_in "$DRL_DIR/$slot")"
    echo "${version:-?}"
}

# One change of the versions' folders at a time: the loader's own update holds the same lock until its watcher runs, and
# the watcher until it has decided (crates/drl-core/src/updater.rs, `lock_slots`). Nothing installed: nothing to wait for.
slot_lock() {
    [ -z "${SLOT_LOCKED:-}" ] && [ -L "$APP" ] || return 0
    exec 9>"$DRL_DIR/.slots.lock"
    if ! flock -n 9 || "$SYSTEMCTL" is-active --quiet decky-reloaded-update 2>/dev/null; then
        die "DeckyReloaded is installing an update right now. Try again in a few minutes; nothing was changed."
    fi
    SLOT_LOCKED=1
}

fail_new() { drop_new; die "$@"; }
# The new version's folder is the kept one until `previous` is gone: then it is the new version's.
drop_new() {
    [ -f "$DRL_DIR/previous" ] || rm -rf "${DRL_DIR:?}/$NEW"
    rm -rf "$DRL_DIR"/*.tar.gz "$PYTHONS"/*.new
}

unpack() {  # packed file, folder
    rm -rf "$2"
    mkdir -p "$2"
    tar -xzf "$1" -C "$2" --strip-components=1 --no-same-owner || fail_new "could not unpack $(basename "$1")."
    rm -f "$1"
}

# File $1 (a pattern) of the program's packed file, which is not unpacked yet.
from_program() { tar -xzOf "$DRL_DIR/program.tar.gz" --wildcards --no-wildcards-match-slash "$1" 2>/dev/null; }

# Unpacks the program, and its Python unless that is there already. `$1` (for a release) or `$2`, `$3` (a local file and its
# checksum) say where that comes from. Everything is downloaded and checked first: the kept version (`previous`) goes only
# right before unpacking, so a failed download or check leaves it, as the loader's own update does.
prepare_new() {
    local python used dir fetched=false
    python="$(from_program '*/python')" && [ -n "$python" ] || fail_new "this is no build of DeckyReloaded."
    if [ "$1" = release ]; then  # the signed checksums name no version: an old signed build under a new tag is refused here
        local packed
        packed="$(from_program '*/backend/decky_loader-*.dist-info/METADATA' | sed -n 's/^Version: //p' | head -1)" || true
        [ "$packed" = "${TAG#v}" ] || fail_new "release $TAG holds version ${packed:-unknown}, nothing was changed."
    fi
    if [ ! -d "$PYTHONS/$python" ]; then
        fetched=true
        if [ "$1" = release ]; then
            fetch_asset "$python-$CPU.tar.gz" "$DRL_DIR/python.tar.gz"
        else
            [ "$(basename "${2:-}")" = "$python-$CPU.tar.gz" ] && [ -f "$2" ] \
                || fail_new "--python-file with $python-$CPU.tar.gz is needed."
            cp -f "$2" "$DRL_DIR/python.tar.gz"
            check_sha "$DRL_DIR/python.tar.gz" "${3:-}"
        fi
    fi
    rm -f "$DRL_DIR/previous"
    unpack "$DRL_DIR/program.tar.gz" "$DRL_DIR/$NEW"
    used="$(cat "$APP/python" 2>/dev/null || true)"
    for dir in "$PYTHONS"/*; do  # the kept version's
        [ ! -d "$dir" ] || [ "${dir##*/}" = "$used" ] || [ "${dir##*/}" = "$python" ] || rm -rf "$dir"
    done
    [ "$fetched" = true ] || return 0
    unpack "$DRL_DIR/python.tar.gz" "$PYTHONS/$python.new"
    mv "$PYTHONS/$python.new" "$PYTHONS/$python"
}

# The highest release in GitHub's list on stdin, not the last published: a stable one, or of any kind when $1 is true.
newest_release() {
    jq -c --argjson pre "$1" \
        '[.[] | select(.draft | not) | select($pre or ((.prerelease | not) and (.tag_name | test("-(pre|rc)") | not)))
          | select(.tag_name | test("^v[0-9]+\\.[0-9]+\\.[0-9]+(-(pre|rc\\.?)[0-9]+)?$"))]
          | max_by(.tag_name | ltrimstr("v") | capture("^(?<a>[0-9]+)\\.(?<b>[0-9]+)\\.(?<c>[0-9]+)(-(pre|rc\\.?)(?<p>[0-9]+))?")
                   | [.a, .b, .c, (.p // "1e18")] | map(tonumber)) // empty'
}

# Sets RELEASES to GitHub's list of releases, once; on failure says why in FAILED, in plain words.
get_releases() {
    [ -z "${RELEASES:-}" ] || return 0
    local headers answer status left reset
    headers="$(mktemp)"
    # the token goes to curl on stdin, not among its arguments, which every process can read
    if ! answer="$(printf '%s\n' "${GITHUB_TOKEN:+Authorization: Bearer $GITHUB_TOKEN}" \
        | curl -sSL --max-time 30 -H @- -D "$headers" -w '\n%{http_code}' \
            "https://api.github.com/repos/$REPO/releases?per_page=100" 2>/dev/null)"; then
        rm -f "$headers"
        FAILED="could not reach GitHub: there is no network connection, or GitHub does not answer."
        return 1
    fi
    status="$(tail -n 1 <<<"$answer")"
    left="$(tr -d '\r' <"$headers" | sed -n 's/^x-ratelimit-remaining: *//Ip' | tail -1)"
    reset="$(tr -d '\r' <"$headers" | sed -n 's/^x-ratelimit-reset: *//Ip' | tail -1)"
    rm -f "$headers"
    if [ "$status" = 200 ]; then
        RELEASES="$(sed '$d' <<<"$answer")"
        return 0
    elif [ "$status" = 429 ] || { [ "$status" = 403 ] && [ "$left" = 0 ]; }; then
        reset="$( [[ "$reset" =~ ^[0-9]+$ ]] && date -d "@$reset" '+%H:%M' 2>/dev/null || true)"
        FAILED="GitHub takes no more requests from this network for now (a limit for everyone without a GitHub login). Try again ${reset:+after }${reset:-in an hour}."
    else
        FAILED="GitHub answered with error $status, so the releases could not be read."
    fi
    return 1
}

# Sets RELEASE (JSON) and TAG from RELEASES: release $2, or else the highest stable version (of any kind when $1 is true);
# before the first stable release the highest beta, and then ONLY_BETA=true. Fails when there is none.
pick_release() {
    local prerelease="$1" wanted="${2:-}"
    ONLY_BETA=false
    if [ -n "$wanted" ]; then
        RELEASE="$(jq -c --arg t "v${wanted#v}" '[.[] | select(.draft | not) | select(.tag_name == $t)][0] // empty' <<<"$RELEASES")"
    else
        RELEASE="$(newest_release "$prerelease" <<<"$RELEASES")"
        if [ -z "$RELEASE" ] && [ "$prerelease" = false ]; then
            RELEASE="$(newest_release true <<<"$RELEASES")"
            ONLY_BETA=true
        fi
    fi
    [ -n "$RELEASE" ] || return 1
    TAG="$(jq -r .tag_name <<<"$RELEASE")"
}

# Sets RELEASE (JSON) and TAG to release $2 (`--version`), or else to the highest stable version (or highest of any
# kind with --beta). Before the first stable release the highest beta, said plainly.
find_release() {
    local prerelease="$1" wanted="${2:-}"
    command -v jq >/dev/null || die "jq is required."
    get_releases || die "$FAILED"
    if ! pick_release "$prerelease" "$wanted"; then
        [ -z "$wanted" ] || die "release v${wanted#v} not found in $REPO."
        die "no release found in $REPO."
    fi
    [ "$ONLY_BETA" = false ] \
        || say "There is no stable release yet. $TAG is a beta: a test version, which may have problems."
    signed_sums || die "$FAILED"
}

# Sets SUMS to RELEASE's SHA256SUMS when it is signed with RELEASE_KEY; otherwise says why in FAILED.
signed_sums() {
    local name url files ok=true
    command -v openssl >/dev/null || { FAILED="openssl is required."; return 1; }
    files="$(mktemp -d)"
    for name in SHA256SUMS SHA256SUMS.sig; do
        url="$(jq -r --arg a "$name" '.assets[] | select(.name == $a) | .browser_download_url' <<<"$RELEASE")"
        [ -n "$url" ] || { FAILED="release $TAG is not signed: it has no $name."; ok=false; break; }
        curl -fsSL --max-time 30 -o "$files/$name" "$url" || { FAILED="download of $name failed."; ok=false; break; }
    done
    if [ "$ok" = true ]; then
        printf '%s\n' "$RELEASE_KEY" >"$files/key.pem"
        openssl pkeyutl -verify -pubin -inkey "$files/key.pem" -rawin -in "$files/SHA256SUMS" \
            -sigfile "$files/SHA256SUMS.sig" >/dev/null 2>&1 && SUMS="$(cat "$files/SHA256SUMS")" \
            || { FAILED="release $TAG is not signed with DeckyReloaded's key, nothing was changed."; ok=false; }
    fi
    rm -rf "$files"
    [ "$ok" = true ]
}

# The installer of the release the command would use, when that release is newer than this copy's: it has the fixes
# made since. It is checked like a release's files, runs in place of this copy with the same arguments, and does not do
# this again. Before anything is changed; with --version or --file, offline, or without such a release, this copy goes on.
update_myself() {
    local prerelease=false arg sha url dir rc=0
    [ -n "$INSTALLER_RELEASE" ] && [ -z "${DRL_INSTALLER_UPDATED:-}" ] && command -v jq >/dev/null || return 0
    for arg in "$@"; do
        case "$arg" in
            --version | --file) return 0 ;;
            --beta | --prerelease) prerelease=true ;;
        esac
    done
    get_releases || { say "Could not look for a newer installer: $FAILED"; return 0; }
    pick_release "$prerelease" && is_newer_release "$TAG" "$INSTALLER_RELEASE" || return 0
    signed_sums || { say "The installer of $TAG is not used: $FAILED"; return 0; }
    sha="$(awk '$2 == "decky-reloaded.sh" || $2 == "*decky-reloaded.sh" { print tolower($1); exit }' <<<"$SUMS")"
    url="$(jq -r '.assets[] | select(.name == "decky-reloaded.sh") | .browser_download_url' <<<"$RELEASE")"
    [[ "$sha" =~ ^[0-9a-f]{64}$ ]] && [ -n "$url" ] || return 0
    dir="$(mktemp -d)"
    if curl -fsSL --max-time 30 -o "$dir/decky-reloaded.sh" "$url" \
        && [ "$(sha256sum "$dir/decky-reloaded.sh" | cut -d' ' -f1)" = "$sha" ]; then
        say "Using the installer of $TAG, newer than this one ($INSTALLER_RELEASE)"
        DRL_INSTALLER_UPDATED=1 bash "$dir/decky-reloaded.sh" "$@" || rc=$?
        rm -rf "$dir"
        exit "$rc"
    fi
    rm -rf "$dir"
    say "Could not download the installer of $TAG; going on with this one."
}

# Is DeckyReloaded's version $1 newer than $2? Tags as find_release reads them; anything else (dev, local) is never newer.
is_newer_release() {
    jq -en --arg a "$1" --arg b "$2" 'def k: ltrimstr("v")
        | capture("^(?<a>[0-9]+)\\.(?<b>[0-9]+)\\.(?<c>[0-9]+)(-(pre|rc\\.?)(?<p>[0-9]+))?$")
        | [.a, .b, .c, (.p // "1e18")] | map(tonumber); ($a | k) > ($b | k)' >/dev/null 2>&1
}

check_sha() {  # file, expected sha256 (empty: no check)
    [ -z "$2" ] || [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ] \
        || fail_new "checksum mismatch for $(basename "$1" .tar.gz), nothing was changed."
}

# Downloads asset $1 of RELEASE to $2, checking its size and its checksum in the signed SUMS.
fetch_asset() {
    local name="$1" dest="$2" url="" size="" sha
    read -r url size < <(jq -r --arg a "$name" '.assets[] | select(.name == $a)
        | "\(.browser_download_url) \(.size)"' <<<"$RELEASE") || true
    [ -n "$url" ] || fail_new "release $TAG has no $name build."
    sha="$(awk -v n="$name" '$2 == n || $2 == "*" n { print tolower($1); exit }' <<<"$SUMS")"
    [[ "$sha" =~ ^[0-9a-f]{64}$ ]] || fail_new "$name is not in the signed checksums of release $TAG."
    curl -fL --max-time 600 -o "$dest" "$url" || fail_new "download of $name failed."
    [ "$(stat -c %s "$dest")" = "$size" ] || fail_new "download of $name is incomplete."
    check_sha "$dest" "$sha"
}

write_unit() {
    mkdir -p "$UNIT_DIR"
    sed "s|\${HOMEBREW_FOLDER}|$HOMEBREW|g" "$APP/$UNIT" >"$UNIT_DIR/$UNIT.tmp"
    mv -f "$UNIT_DIR/$UNIT.tmp" "$UNIT_DIR/$UNIT"
}

# Is plugin_loader.service our other name, not Decky Loader's own service?
has_decky_name() { [ "$(readlink "$UNIT_DIR/$DECKY_UNIT" 2>/dev/null)" = "$UNIT" ]; }

take_decky_name() {
    has_decky_name && return 0
    if [ -e "$UNIT_DIR/$DECKY_UNIT" ] || [ -L "$UNIT_DIR/$DECKY_UNIT" ]; then
        mv -f "$UNIT_DIR/$DECKY_UNIT" "$DRL_DIR/$DECKY_UNIT.decky"
    fi
    ln -s "$UNIT" "$UNIT_DIR/$DECKY_UNIT"
}

give_decky_name_back() {
    ! has_decky_name || rm -f "$UNIT_DIR/$DECKY_UNIT"
    [ -e "$UNIT_DIR/$DECKY_UNIT" ] || [ ! -e "$DRL_DIR/$DECKY_UNIT.decky" ] \
        || mv -f "$DRL_DIR/$DECKY_UNIT.decky" "$UNIT_DIR/$DECKY_UNIT"
}

healthy() {
    local end=$((SECONDS + HEALTH_TIMEOUT)) answers=0
    while [ "$SECONDS" -lt "$end" ]; do
        if curl -fs --max-time 2 "http://127.0.0.1:$PORT/auth/token" >/dev/null 2>&1; then
            answers=$((answers + 1))
            [ "$answers" -lt "$HEALTH_STEADY" ] || return 0
        else
            answers=0
        fi
        sleep 1
    done
    return 1
}

cmd_install() {
    local prerelease=false version="" file="" sha="" python_file="" python_sha="" tag
    while [ $# -gt 0 ]; do
        case "$1" in
            --beta | --prerelease) prerelease=true ;;  # --prerelease: the old name
            --version) version="${2:?}"; shift ;;
            --file) file="${2:?}"; shift ;;
            --sha256) sha="${2:?}"; shift ;;
            --python-file) python_file="${2:?}"; shift ;;
            --python-sha256) python_sha="${2:?}"; shift ;;
            *) die "unknown option $1" ;;
        esac
        shift
    done
    resolve_user
    find_cpu
    mkdir -p "$DRL_DIR" "$PYTHONS"
    [ -n "$SYSROOT" ] || { chown root:root "$DRL_DIR" "$PYTHONS"; chmod 755 "$DRL_DIR" "$PYTHONS"; }
    slot_lock
    find_slots
    (check_switch_to_drl) || { drop_new; exit 1; }

    if [ -n "$file" ]; then
        [ -f "$file" ] || die "$file not found."
        tag="local"
        cp -f "$file" "$DRL_DIR/program.tar.gz"
        check_sha "$DRL_DIR/program.tar.gz" "$sha"
        prepare_new file "$python_file" "$python_sha"
    else
        find_release "$prerelease" "$version"
        tag="$TAG"
        local installed
        installed="$(sed -n 's/^Version: //p' "$DRL_DIR"/app/backend/decky_loader-*.dist-info/METADATA 2>/dev/null | head -1)" || true
        if [ -z "$version" ] && [ -n "$installed" ] && is_newer_release "$installed" "$tag"; then
            say "DeckyReloaded $installed is installed, newer than $tag: this goes back to $tag."
            # without a terminal no one can be asked: going back takes a release named on purpose
            [ -t 0 ] || die "nothing goes back without asking. To go back, run: install --version $tag"
            local answer
            read -rp "Go back to $tag? [y/N] " answer
            case "$answer" in [yY]*) ;; *) say "Nothing was changed."; exit 0 ;; esac
        fi
        say "Downloading DeckyReloaded $tag"
        fetch_asset "decky-reloaded-$CPU.tar.gz" "$DRL_DIR/program.tar.gz"
        prepare_new release
    fi

    # Remember once whether Decky Loader was in use, so going back restores exactly that.
    if [ ! -f "$DRL_DIR/decky-was-enabled" ]; then
        if "$SYSTEMCTL" is-enabled --quiet "$DECKY_UNIT" 2>/dev/null; then echo yes; else echo no; fi \
            >"$DRL_DIR/decky-was-enabled"
    fi

    # Ctrl+C or a closed window while ~/homebrew is copied: Decky Loader comes back as it was
    trap 'rm -rf "$HOMEBREW.drl-copy"; drop_new; start_decky_if_it_was_on; exit 130' INT TERM HUP
    if ! has_decky_name; then
        say "Stopping Decky Loader"
        "$SYSTEMCTL" stop "$DECKY_UNIT" >/dev/null 2>&1 || true  # still enabled: it is back if the device turns off now
    fi
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true

    if ! switch_to_drl; then
        drop_new
        start_decky_if_it_was_on
        die "could not copy ~/homebrew; Decky Loader is back as it was."
    fi
    trap - INT TERM HUP

    local updating=false
    if [ -n "$OLD" ] && [ -f "$UNIT_DIR/$UNIT" ]; then
        updating=true
        cp -f "$UNIT_DIR/$UNIT" "$DRL_DIR/$UNIT.prev"
    fi
    if [ -z "$SYSROOT" ] && command -v getenforce >/dev/null && [ "$(getenforce)" = Enforcing ]; then
        chcon -t bin_t "$DRL_DIR/$NEW/drl-core"
    fi
    use_slot "$NEW"

    own_plugins || die "could not move the plugins to $PLUGINS_DIR."
    if [ ! -f "$DRL_DIR/trusted.json" ] && [ -f "$HOMEBREW/settings/.drl-trusted.json" ]; then
        mv -f "$HOMEBREW/settings/.drl-trusted.json" "$DRL_DIR/trusted.json"
        [ -n "$SYSROOT" ] || chown root:root "$DRL_DIR/trusted.json"
    fi
    for steam in "$USER_HOME/.steam/steam" "$USER_HOME/.var/app/com.valvesoftware.Steam/data/Steam"; do
        [ -d "$steam" ] && as_user touch "$steam/.cef-enable-remote-debugging"
    done

    write_unit
    has_decky_name || "$SYSTEMCTL" disable "$DECKY_UNIT" >/dev/null 2>&1 || true
    take_decky_name
    "$SYSTEMCTL" daemon-reload
    say "Starting DeckyReloaded"
    "$SYSTEMCTL" enable --now "$UNIT" >/dev/null

    if ! healthy; then
        if [ "$updating" = true ] && back_to_previous; then
            die "DeckyReloaded $tag did not start. The version before is running again."
        fi
        printf 'DeckyReloaded did not start. Going back to Decky Loader.\n' >&2
        cmd_uninstall --keep-files
        exit 1
    fi
    remove_unused
    write_shortcuts
    say "DeckyReloaded $tag is running."
    [ -d "$PARK_DECKY" ] && say "Decky Loader's folder is kept unchanged in $PARK_DECKY."
    true
}

cmd_uninstall() {
    local keep=false
    [ "${1:-}" = --keep-files ] && keep=true
    resolve_user
    if [ -f "$MARKER" ] && [ -e "$PARK_DRL" ]; then
        die "$PARK_DRL already exists. Move it away and run this again; nothing was changed."
    fi
    slot_lock
    tell_what_decky_lacks
    say "Stopping DeckyReloaded"
    "$SYSTEMCTL" disable --now "$UNIT" >/dev/null 2>&1 || true
    rm -f "$UNIT_DIR/$UNIT"
    give_decky_name_back
    "$SYSTEMCTL" daemon-reload
    give_plugins_back || say "Could not move the plugins back to ~/homebrew/plugins: they are in $PLUGINS_DIR."
    # where plugins' updates may come from goes with their settings, for a later install of DeckyReloaded
    if [ -f "$DRL_DIR/trusted.json" ] && [ -d "$HOMEBREW/settings" ]; then
        cp -f "$DRL_DIR/trusted.json" "$HOMEBREW/settings/.drl-trusted.json" || true
    fi
    switch_to_decky
    remove_shortcuts  # also with --keep-files: DeckyReloaded is no longer the loader
    start_decky_if_it_was_on
    if [ "$keep" = false ]; then
        rm -rf "$DRL_DIR" "$PYTHONS"
    fi
    [ -d "$PARK_DRL" ] && say "DeckyReloaded's plugins and settings are kept in $PARK_DRL."
    say "Done."
}

start_decky_if_it_was_on() {
    local was=yes
    [ -f "$DRL_DIR/decky-was-enabled" ] && was="$(cat "$DRL_DIR/decky-was-enabled")"
    if [ ! -f "$UNIT_DIR/$DECKY_UNIT" ]; then
        local saved
        saved="$(ls "$HOMEBREW"/services/.systemd/plugin_loader-*.service 2>/dev/null | grep -v backup | head -1 || true)"
        [ -n "$saved" ] && cp "$saved" "$UNIT_DIR/$DECKY_UNIT" && "$SYSTEMCTL" daemon-reload
    fi
    if [ -x "$HOMEBREW/services/PluginLoader" ] && [ -f "$UNIT_DIR/$DECKY_UNIT" ]; then
        if [ "$was" = yes ]; then
            say "Starting Decky Loader"
            "$SYSTEMCTL" enable --now "$DECKY_UNIT" >/dev/null
        else
            say "Decky Loader is installed but was off before; left off."
        fi
    else
        say "Decky Loader is not installed. Install it from https://decky.xyz to get it back."
    fi
}

cmd_status() {
    "$SYSTEMCTL" is-active --quiet "$UNIT" && echo "DeckyReloaded: running" || echo "DeckyReloaded: not running"
    ! has_decky_name && "$SYSTEMCTL" is-active --quiet "$DECKY_UNIT" && echo "Decky Loader: running" || echo "Decky Loader: not running"
    # Decky Loader's installer (also `ujust setup-decky` on Bazzite) writes its own service over our other name and
    # installs into the folder in use, ours. No resolve_user: status runs without root and changes nothing.
    local user="${DRL_USER:-${SUDO_USER:-$(id -un)}}" home
    home="${DRL_USER_HOME:-$(getent passwd "$user" | cut -d: -f6)}"
    if [ -f "$UNIT_DIR/$UNIT" ] && ! has_decky_name && [ -f "$UNIT_DIR/$DECKY_UNIT" ] && [ -f "$home/homebrew/.decky-reloaded" ]; then
        echo "Decky Loader was installed over DeckyReloaded and uses DeckyReloaded's folder; its own is in ~/homebrew-decky."
        echo "Run 'install' to use DeckyReloaded again; to go back to Decky Loader with its own folder, then run 'uninstall'."
    fi
}

# The plugins in homebrew folder $1, one line each: name, version, folder (tab-separated). Read as the user: the folder
# is theirs. Needs jq; without it nothing.
plugins_in() {
    local dir
    command -v jq >/dev/null || return 0
    for dir in "$1"/plugins/*/; do
        [ -f "$dir/plugin.json" ] && [ ! -L "${dir%/}" ] || continue
        as_user jq -r --arg folder "$(basename "$dir")" --arg version \
            "$(as_user jq -r '.version // "?"' "$dir/package.json" 2>/dev/null || echo '?')" \
            '[(.name // $folder | tostring), $version, $folder] | @tsv' "$dir/plugin.json" 2>/dev/null || true
    done
}

# Is version $1 newer than $2?
is_newer() { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]; }

# Before going back: the plugins Decky Loader's folder does not have, or has older. Its folder is not changed.
tell_what_decky_lacks() {
    [ -f "$MARKER" ] && [ -d "$PARK_DECKY" ] && command -v jq >/dev/null || return 0
    local name version folder only=() newer=()
    declare -A decky
    while IFS=$'\t' read -r name version folder; do decky[$name]="$version"; done < <(plugins_in "$PARK_DECKY")
    while IFS=$'\t' read -r name version folder; do
        if [ -z "${decky[$name]+set}" ]; then
            only+=("$name $version")
        elif is_newer "$version" "${decky[$name]}"; then
            newer+=("$name $version (Decky Loader has ${decky[$name]})")
        fi
    done < <(plugins_in "$HOMEBREW")
    if [ ${#only[@]} -gt 0 ]; then
        say "Only in DeckyReloaded, so not in Decky Loader (they stay in $PARK_DRL):"
        printf '    %s\n' "${only[@]}"
    fi
    if [ ${#newer[@]} -gt 0 ]; then
        say "Newer in DeckyReloaded than in Decky Loader:"
        printf '    %s\n' "${newer[@]}"
    fi
}

# Like the panel's report (docs/design/report.md), for when the panel or the loader does not start: written to the
# user's ~/homebrew/logs (or home), sent nowhere. Steam's and the hardware's details only the panel can add.
cmd_report() {
    TARGET_USER="${DRL_USER:-${SUDO_USER:-$(id -un)}}"
    local home logs out dir log disabled="" installed name version folder
    home="${DRL_USER_HOME:-$(getent passwd "$TARGET_USER" | cut -d: -f6)}"
    logs="$home/homebrew/logs"
    [ -d "$logs" ] && [ ! -L "$logs" ] && [ ! -L "$home/homebrew" ] || logs="$home"
    out="$logs/report-$(date '+%Y-%m-%d %H.%M.%S').txt"
    command -v jq >/dev/null && disabled="$(as_user jq -r '.disabled_plugins[]?' "$home/homebrew/settings/loader.json" 2>/dev/null || true)"
    installed="$(ls -d "$APP"/backend/decky_loader-*.dist-info 2>/dev/null || true)"
    installed="${installed%%$'\n'*}" && installed="${installed##*/decky_loader-}" && installed="${installed%.dist-info}"
    {
        echo "DeckyReloaded problem report from decky-reloaded.sh report, $(date -Is)"
        echo "(the panel's report also has Steam's version and the hardware)"
        echo
        echo "Installed: ${installed:-none}, Python $(cat "$APP/python" 2>/dev/null || echo none)"
        cmd_status
        echo "System: $( . /etc/os-release 2>/dev/null; echo "${PRETTY_NAME:-} ${VERSION_ID:-} ${BUILD_ID:-}")"
        echo "Kernel: $(uname -r), CPU: $(grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2- | sed 's/^ //')"
        echo
        echo "Plugins:"
        while IFS=$'\t' read -r name version folder; do
            grep -qxF "$name" <<<"$disabled" && echo "$name $version (off)" || echo "$name $version"
        done < <(plugins_in "$home/homebrew")
        echo
        echo "Loader log, this boot:"
        journalctl -u "$UNIT" -b -o short-iso --no-pager -q -n 2000 2>&1 || echo "(cannot read the journal)"
        for dir in "$home"/homebrew/logs/*/; do
            [ ! -L "${dir%/}" ] || continue
            log="$(ls -t "$dir"*.log 2>/dev/null | head -1 || true)"
            [ -n "$log" ] && [ -f "$log" ] && [ ! -L "$log" ] || continue
            printf '\n%s:\n' "${log#"$home"/homebrew/logs/}"
            as_user tail -n 300 -- "$log" 2>&1 | tail -c 32768
        done
    } 2>&1 | sed -E 's/gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|[Bb][Ee][Aa][Rr][Ee][Rr][[:space:]]+[A-Za-z0-9._~+/=-]{16,}/[hidden]/g' \
        | as_user bash -c 'set -o noclobber; cat > "$1"' _ "$out" || die "could not write $out"
    say "Report saved: $out"
    say "It has your plugins' logs: look through it before you pass it on."
}

cmd_menu() {
    local choice kept
    if [ -f "$UNIT_DIR/$UNIT" ]; then
        kept="$(kept_version)"
        printf '1) Update DeckyReloaded\n2) Update to the latest beta\n3) Go back to Decky Loader\n4) Save a problem report\n'
        [ -z "$kept" ] || printf '5) Switch to version %s (works offline)\n' "$kept"
        printf '%s) Cancel\n' "$([ -z "$kept" ] && echo 5 || echo 6)"
        read -rp 'Choose: ' choice
        case "$choice" in
            1) cmd_install ;; 2) cmd_install --beta ;; 3) cmd_uninstall ;; 4) cmd_report ;;
            5) [ -n "$kept" ] && cmd_rollback || exit 0 ;;
            *) exit 0 ;;
        esac
    else
        printf '1) Install DeckyReloaded\n2) Install the latest beta\n3) Cancel\n'
        read -rp 'Choose: ' choice
        case "$choice" in
            1) cmd_install ;; 2) cmd_install --beta ;; *) exit 0 ;;
        esac
    fi
}

# Switches to the version kept before (docs/design/rescue.md), offline. The version left is kept in its place, so a second
# switch goes forward again. A version that does not start is dropped, and the one before runs again.
cmd_rollback() {
    local version keep_unit=false
    resolve_user
    slot_lock
    find_slots
    version="$(kept_version)"
    [ -n "$version" ] && [ "$(cat "$DRL_DIR/previous")" = "$NEW" ] \
        || die "no other version is kept to switch to; nothing was changed."
    # a service file of the user's own stays, as the loader's own updates leave it
    grep -q '^Environment=KEEP_SYSTEMD_SERVICE=1' "$UNIT_DIR/$UNIT" 2>/dev/null && keep_unit=true
    say "Switching to DeckyReloaded $version"
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true
    [ "$keep_unit" = true ] || cp -f "$UNIT_DIR/$UNIT" "$DRL_DIR/$UNIT.prev"
    use_slot "$NEW"
    [ "$keep_unit" = true ] || write_unit
    "$SYSTEMCTL" daemon-reload
    "$SYSTEMCTL" start "$UNIT" >/dev/null 2>&1 || true
    if healthy; then
        remove_unused
        say "DeckyReloaded $version is running. The version before is kept: switching again goes back to it."
        return 0
    fi
    echo "$version" >"$DRL_DIR/.update-failed"  # the panel tells about it at its next start
    if back_to_previous; then
        die "DeckyReloaded $version did not start. The version before is running again."
    fi
    die "DeckyReloaded $version did not start, and the version before does not either. Install it again: install"
}

# The shortcut to the rescue page: from the desktop or the application menu, also offline.
shortcut_places() {
    local desktop
    printf '%s\n' "$USER_HOME/.local/share/applications"
    desktop="$(as_user env HOME="$USER_HOME" xdg-user-dir DESKTOP 2>/dev/null || true)"
    [ -n "$desktop" ] && [ "$desktop" != "$USER_HOME" ] || desktop="$USER_HOME/Desktop"
    [ ! -d "$desktop" ] || printf '%s\n' "$desktop"
}

# Written as the user, so a link put there cannot lead root's write elsewhere.
write_shortcuts() {
    local dir
    [ -f "$APP/$SHORTCUT" ] && [ -f "$APP/decky-reloaded.sh" ] || { remove_shortcuts; return 0; }
    while IFS= read -r dir; do
        as_user mkdir -p "$dir" && as_user install -m 755 "$APP/$SHORTCUT" "$dir/$SHORTCUT" \
            || say "Could not put the rescue shortcut into $dir."
    done < <(shortcut_places)
}

remove_shortcuts() {
    local dir
    while IFS= read -r dir; do rm -f "$dir/$SHORTCUT"; done < <(shortcut_places)
}

# Does the loader itself answer on its port? Root listens there and its service runs: while it is down, another program
# could take the port and show a page of its own.
loader_answers() {
    "$SYSTEMCTL" is-active --quiet "$UNIT" || return 1
    awk -v at="0100007F:$(printf '%04X' "$PORT")" 'NR > 1 && $2 == at && $4 == "0A" && $8 == 0 { found = 1 }
        END { exit !found }' "$PROC_NET_TCP" 2>/dev/null || return 1
    curl -fs --max-time 3 -o /dev/null "http://127.0.0.1:$PORT/rescue"
}

# The file of the application entry $1 (e.g. firefox.desktop), where xdg-open looks for it.
desktop_file() {
    local dir dirs
    IFS=: read -ra dirs <<<"${XDG_DATA_HOME:-$HOME/.local/share}:$HOME/.local/share/flatpak/exports/share:$SYSROOT/var/lib/flatpak/exports/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
    for dir in "${dirs[@]}"; do
        [ ! -f "$dir/applications/$1" ] || { echo "$dir/applications/$1"; return 0; }
    done
    return 1
}

# How to open a page in a browser: `xdg-open`, `flatpak run <id>` or a program; nothing (and 1) with no browser. The
# default entry counts only when it starts something itself: SteamOS sets steamdeck-kde-presets' "Install Firefox" as the
# default, whose command hands the link on with xdg-open to appstream://, which opens Discover. Its name is translated
# and its package is one of many that could do this; handing on to xdg-open or appstream is what no browser does.
find_browser() {
    local name file run id
    name="$(xdg-settings get default-web-browser 2>/dev/null || true)"
    [ -n "$name" ] || name="$(xdg-mime query default x-scheme-handler/http 2>/dev/null || true)"
    if [ -n "$name" ] && file="$(desktop_file "$name")"; then
        run="$(sed -n '/^\[Desktop Entry\]/,/^\[Desktop Action/s/^Exec=//p' "$file" | head -1)"
        case "$run" in
            ""|*xdg-open*|*appstream:*) ;;
            *) echo xdg-open; return 0 ;;
        esac
    fi
    while IFS= read -r id; do
        file="$(desktop_file "$id.desktop")" && grep -qE '^Categories=(.*;)?WebBrowser(;|$)' "$file" \
            && { echo "flatpak run $id"; return 0; }
    done < <(flatpak list --app --columns=application 2>/dev/null || true)
    for name in $NATIVE_BROWSERS; do
        ! command -v "$name" >/dev/null || { echo "$name"; return 0; }
    done
    return 1
}

# What the shortcut runs, as the user: the rescue page in a browser, else the menu in this terminal.
cmd_rescue() {
    local url="http://127.0.0.1:$PORT/rescue" browser=""
    browser="$(find_browser)" || true
    if [ -z "$browser" ]; then
        say "No web browser is installed. Install Firefox or Chrome from Discover to use the rescue page ($url)."
    elif ! loader_answers; then
        say "DeckyReloaded does not answer, so the rescue page cannot open."
    else
        say "Opening the rescue page: $url"
        # its own session: the browser stays when this terminal closes
        # shellcheck disable=SC2086  # a command and its arguments, none with spaces
        setsid -f $browser "$url" >/dev/null 2>&1 </dev/null && return 0
        say "Could not open the browser."
    fi
    say "The menu instead:"
    bash "$0" menu || true
    read -rp "Press Enter to close. " _ || true
}

main() {
    local cmd="${1:-}"
    [ $# -gt 0 ] && shift
    case "$cmd" in
        install|uninstall|menu) become_root "$cmd" "$@"; update_myself "$cmd" "$@"; find_pythons; "cmd_$cmd" "$@" ;;
        # never replaced by a downloaded installer: it works offline, with this version's own
        rollback) become_root "$cmd" "$@"; find_pythons; cmd_rollback ;;
        rescue) cmd_rescue ;;
        status) cmd_status ;;
        report) cmd_report ;;
        *) sed -n '2,11p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 2 ;;
    esac
}

main "$@"
