#!/usr/bin/env bash
# DeckyReloaded installer.
#
#   decky-reloaded.sh install [--beta | --version TAG]   TAG: a release, also an older one to go back to
#   decky-reloaded.sh install --file PATH --python-file PATH [--sha256 HASH] [--python-sha256 HASH]   local build
#   decky-reloaded.sh uninstall [--keep-files] [--anyway]   go back to Decky Loader; --anyway: also when that one does not start
#   decky-reloaded.sh rollback                   switch to the version kept before (offline)
#   decky-reloaded.sh status
#   decky-reloaded.sh report                     a problem report, when the panel or the loader does not start
#   decky-reloaded.sh window                     the installer's window, else the menu in a terminal (its shortcut)
#   decky-reloaded.sh menu                       the menu in this terminal
#   decky-reloaded.sh rescue                     the rescue page in the browser, else the menu (its shortcut)
#
# One-line install:  curl -fsSLO <release>/decky-reloaded.sh && bash decky-reloaded.sh install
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
UNIT="decky-reloaded.service"
DECKY_UNIT=plugin_loader.service
WORK_UNIT="decky-reloaded-work.service"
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
# The shortcuts to the rescue page (docs/design/rescue.md) and to the installer's window, named as the window's program is.
SHORTCUT="decky-reloaded-rescue.desktop"
WINDOW_SHORTCUT=io.github.deckyreloaded.installer.desktop
# Browsers not from Flatpak, for the rescue page when the default one is none.
NATIVE_BROWSERS="firefox chromium google-chrome-stable brave vivaldi-stable microsoft-edge-stable"
[ -z "$SYSROOT" ] || NATIVE_BROWSERS="${DRL_NATIVE_BROWSERS-$NATIVE_BROWSERS}"  # tests only
PROC_NET_TCP=/proc/net/tcp
[ -z "$SYSROOT" ] || PROC_NET_TCP="${DRL_PROC_NET_TCP:-/proc/net/tcp}"  # tests only

find_pythons() {
    [ -d "$PYTHONS" ] || [ ! -d "$SYSROOT/var/opt/decky-reloaded" ] || PYTHONS="$SYSROOT/var/opt/decky-reloaded"
}

# Releases are signed offline with one of these keys, the other is a spare (docs/design/installer.md, "Signed releases");
# the same as dist/release-key.pem.
RELEASE_KEY='-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAGL6/1/tiM+cf6wzqKmf41NIn81G3gjr6Yfsfi9MY1hU=
-----END PUBLIC KEY-----
-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAGppd1xmgkLu9yQrLcij2YolPSmoYMmeEMfYQoQpaMuU=
-----END PUBLIC KEY-----'
# tests only, like SYSROOT: their own key
[ -z "$SYSROOT" ] || [ -z "${DRL_TEST_RELEASE_KEY:-}" ] || RELEASE_KEY="$DRL_TEST_RELEASE_KEY"

say() { printf '==> %s\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }
exists() { [ -e "$1" ] || [ -L "$1" ]; }

# For the installer's window (docs/design/installer-window.md): the step that starts now, of STEPS, and an error it knows.
next_step() { AT=$((AT + 1)); [ -z "${DRL_WINDOW:-}" ] || echo "@step $AT/$STEPS"; }
error_code() { [ -z "${DRL_WINDOW:-}" ] || echo "@error $1"; }

TEMP_PASS='Decky!'

# What root runs first, from its own argument and not from a file: it takes a copy of the installer that only root can
# change, and only the one that asked for root. 3 means that the work itself has said what went wrong.
ROOT_START='set -eu; PATH=/usr/sbin:/usr/bin:/sbin:/bin; umask 077; d=/run/decky-reloaded-work; mkdir -p "$d"
cp -- "$1" "$d/new.$$"
[ "$(sha256sum <"$d/new.$$")" = "$2" ] || { rm -f "$d/new.$$"; echo "Error: the installer was changed while it started. Download it again; nothing was changed."; exit 3; }
mv -f "$d/new.$$" "$d/decky-reloaded.sh"
export DRL_WINDOW="$3" DRL_TEMPORARY="$4"; shift 4
bash "$d/decky-reloaded.sh" work "$@" || exit 3'

# Runs this command again as root, as a service of the system (cmd_work), and ends with its result. Without a password on
# the account (SteamOS default) it sets a temporary one, like Decky Loader. The service removes it; the note says that it
# is set, for the next run when the device was turned off or everything was killed.
become_root() {
    [ -n "$SYSROOT" ] || [ "$(id -u)" -eq 0 ] && return 0
    [ -f "$0" ] || die "download it first: curl -fsSLO <url> && bash decky-reloaded.sh $*"
    local me sum temporary="" answer run rc=0
    find_user
    me="$(id -un)"
    sum="$(sha256sum <"$0")"
    # the work before may have ended but still be removing its password and note (cmd_forget_password), and would take ours
    while [ "$(systemctl is-active "$WORK_UNIT")" = deactivating ]; do sleep 0.2; done
    if [ "$(passwd -S "$me" 2>/dev/null | cut -d' ' -f2)" = NP ]; then
        if [ "${DRL_TEMP_PASSWORD:-}" != yes ]; then
            answer=""
            [ -n "${DRL_WINDOW:-}" ] || read -rp "You have no admin password. Set the temporary password '$TEMP_PASS' and remove it when done? [y/N] " answer || true
            case "$answer" in
                [yY]*) ;;
                *) die "an admin password is needed. Set one with 'passwd', then run this again." ;;
            esac
        fi
        remove_password_at_exit
        { touch "$PASSWORD_NOTE" && sync "$PASSWORD_NOTE"; } || { rm -f "$PASSWORD_NOTE"; die "could not write to $USER_HOME."; }
        printf '%s\n%s\n' "$TEMP_PASS" "$TEMP_PASS" | passwd "$me" >/dev/null 2>&1 \
            || { rm -f "$PASSWORD_NOTE"; die "could not set the temporary password."; }
        temporary=yes
    elif [ -e "$PASSWORD_NOTE" ]; then  # an earlier run did not get to remove it
        if has_temp_pass; then temporary=yes; remove_password_at_exit; else rm -f "$PASSWORD_NOTE"; fi
    fi
    run=(/usr/bin/bash -c "$ROOT_START" start "$(realpath -- "$0")" "$sum" "${DRL_WINDOW:-}" "$temporary" "$@")
    if [ -n "$temporary" ]; then
        with_temp_pass "${run[@]}" || rc=$?
    elif [ -n "${DRL_WINDOW:-}" ]; then
        command -v pkexec >/dev/null || die "pkexec is needed to ask for your password."
        pkexec "${run[@]}" || rc=$?
        [ "$rc" != 126 ] || exit 126  # its password window was closed
    else
        sudo "${run[@]}" || rc=$?
    fi
    case "$rc" in
        0) exit 0 ;;
        3) exit 1 ;;
        1 | 126 | 127) die "the system did not give administrator rights; nothing was changed." ;;
        *) die "this program was stopped; its work may still go on. See: bash decky-reloaded.sh status" ;;
    esac
}

with_temp_pass() { printf '%s\n' "$TEMP_PASS" | sudo -S -k -p "" "$@"; }

# Is the account's password still the temporary one, and not one the user has set since? sudo cannot tell: its rules may ask
# for no password, or refuse this user.
has_temp_pass() { printf '%s\n' "$TEMP_PASS" | as_user su "$TARGET_USER" -c true >/dev/null 2>&1; }

remove_password_at_exit() {
    trap remove_temp_pass EXIT
    trap 'exit 130' INT TERM
}

# When the service did not come to it.
remove_temp_pass() {
    [ -e "$PASSWORD_NOTE" ] || return 0
    if ! has_temp_pass; then
        rm -f "$PASSWORD_NOTE"
    elif with_temp_pass passwd -d "$TARGET_USER" >/dev/null 2>&1; then
        rm -f "$PASSWORD_NOTE"
        say "Temporary password removed."
    else
        say "The temporary password '$TEMP_PASS' is still set. Run this again to remove it, or set your own with: passwd"
    fi
}

# As root, from root's own copy: the command as a service of the system, which goes on when this terminal or window closes,
# the user logs out or this script is killed. One at a time: the service has one name. Its output is shown here.
cmd_work() {
    local log rc=0 waiter options=()
    find_user
    if systemctl is-active --quiet "$WORK_UNIT"; then
        error_code busy
        die "DeckyReloaded is being changed by another installer right now. Try again in a few minutes; nothing was changed."
    fi
    log="$(mktemp "${0%/*}/log.XXXXXX")"
    [ -z "${DRL_TEMPORARY:-}" ] || options=(-p "ExecStopPost=/usr/bin/bash $0 forget-password")
    trap 'systemctl stop "$WORK_UNIT"' INT
    systemd-run --unit="$WORK_UNIT" --collect --wait --quiet --same-dir -p "StandardOutput=append:$log" \
        -p "StandardError=append:$log" "${options[@]}" --setenv=SUDO_USER="$TARGET_USER" \
        --setenv=DRL_WINDOW="${DRL_WINDOW:-}" --setenv=DRL_INSTALLER_UPDATED=1 /usr/bin/bash "$0" "$@" </dev/null &
    waiter=$!
    tail -n +1 -f -s 0.2 --pid="$waiter" "$log" || true
    wait "$waiter" || rc=$?
    [ "$rc" = 0 ] || grep -q '^Error: ' "$log" || echo "Error: the work stopped before its end. Run this again to finish it."
    rm -f "$log"
    [ "$rc" = 0 ]
}

# After the service has ended, however it did.
cmd_forget_password() {
    find_user
    if has_temp_pass; then
        passwd -d "$TARGET_USER" >/dev/null
        say "Temporary password removed."
    fi
    rm -f "$PASSWORD_NOTE"
}

# Whose device this is, and their folders. Changes nothing.
find_user() {
    TARGET_USER="${DRL_USER:-${SUDO_USER:-$(id -nu "${PKEXEC_UID:-$(id -u)}")}}"
    USER_HOME="${DRL_USER_HOME:-$(getent passwd "$TARGET_USER" | cut -d: -f6)}"
    HOMEBREW="$USER_HOME/homebrew"
    PARK_DECKY="$USER_HOME/homebrew-decky"
    PARK_DRL="$USER_HOME/homebrew-reloaded"
    MARKER="$HOMEBREW/.decky-reloaded"  # present only in DeckyReloaded's folder
    PASSWORD_NOTE="$USER_HOME/.decky-reloaded-password"
}

resolve_user() {
    find_user
    [ "$TARGET_USER" != root ] || die "run this with sudo from your normal user account, not as root."
    [ -d "$USER_HOME" ] || die "home folder of $TARGET_USER not found."
}

# A loader the user's own systemd starts takes the same port and starts the same plugins, next to ours.
check_user_loader() {
    local link
    for link in {"$USER_HOME/.config","$SYSROOT/etc"}/systemd/user/*.wants/"$DECKY_UNIT"; do
        [ -L "$link" ] || [ -e "$link" ] || continue
        die "another plugin loader starts with $TARGET_USER's session ($DECKY_UNIT of systemd --user). Turn it off as $TARGET_USER with: systemctl --user disable --now $DECKY_UNIT - then run this again; nothing was changed."
    done
}

# What a switch that was cut off left half done, so that this one can start.
finish_cut_switch() {
    rm -rf "$HOMEBREW.drl-copy"
    [ -f "$MARKER" ] || ! is_ours || as_user touch "$MARKER"
    if ! exists "$HOMEBREW" && exists "$PARK_DECKY"; then
        say "The last switch was interrupted: putting Decky Loader's folder back first"
        mv -T "$PARK_DECKY" "$HOMEBREW"
    fi
}

# Is ~/homebrew DeckyReloaded's? Also when the user deleted it and the loader began a new one, which has no marker: Decky
# Loader's is parked then, or there is none and the service is ours.
is_ours() {
    [ -f "$MARKER" ] || { [ -d "$PLUGINS_DIR" ] && [ -d "$HOMEBREW" ] && ! exists "$HOMEBREW/services/PluginLoader" \
        && { exists "$PARK_DECKY" || { [ -f "$UNIT_DIR/$UNIT" ] && ! has_decky_unit; }; }; }
}

# Is DeckyReloaded the loader in use? Its folder is in place and its service is there.
in_place() { [ -f "$UNIT_DIR/$UNIT" ] && is_ours; }

# Is there a service file of Decky Loader's own, not our other name? An empty one is what a power cut can leave.
has_decky_unit() { [ -s "$UNIT_DIR/$DECKY_UNIT" ] && ! has_decky_name; }

# The file that Decky Loader's service comes back from: its own, the one saved at the install, or the one in its folder $1.
decky_service() {
    local file files=("$BESIDE/$DECKY_UNIT.decky" "$DRL_DIR/$DECKY_UNIT.decky"
        "$1"/services/.systemd/plugin_loader-{release,prerelease,testing,backup}.service)
    ! has_decky_unit || files=("$UNIT_DIR/$DECKY_UNIT")
    for file in "${files[@]}"; do
        [ ! -s "$file" ] || { echo "$file"; return 0; }
    done
    return 1
}

# Sets what the installer's window and the menu show (docs/design/installer-window.md): DRL, DECKY, BACK (yes or no) and WHY
# Decky Loader could not start again. Changes nothing and needs no root.
look() {
    local folder="" program=""
    DRL=none DECKY=none BACK=no WHY=""
    if in_place; then
        DRL=stopped
        ! runs "$UNIT" || DRL=running
    fi
    if exists "$PARK_DECKY" && { is_ours || ! exists "$HOMEBREW"; }; then
        folder="$PARK_DECKY" DECKY=parked
    elif ! is_ours || has_decky_unit || exists "$HOMEBREW/services/PluginLoader"; then  # installed later, over ours
        folder="$HOMEBREW" DECKY=stopped
    fi
    if [ -n "$folder" ]; then
        program="$(find -L "$folder/services/PluginLoader" -maxdepth 0 -type f -perm /111 2>/dev/null || true)"
        if [ -z "$program" ]; then
            WHY="Decky Loader cannot start again: its program $folder/services/PluginLoader is missing. If it is on an SD card, insert the card. Otherwise Decky Loader has to be installed again after going back (https://decky.xyz)."
            decky_service "$folder" >/dev/null || DECKY=none
        elif ! decky_service "$folder" >/dev/null; then
            WHY="Decky Loader cannot start again: its service file is lost. It has to be installed again after going back (https://decky.xyz); its plugins and settings stay."
        fi
    fi
    if [ "$DECKY" = none ]; then
        WHY="Decky Loader is not installed."
    elif { [ "$DRL" != none ] || [ "$DECKY" = stopped ]; } && has_decky_unit && runs "$DECKY_UNIT"; then
        DECKY=running
    fi
    [ -z "$WHY" ] || return 0
    # only a switch that did not finish leaves the note behind; Decky Loader may also just be off
    if [ "$DRL" != none ] || [ "$DECKY" = parked ] \
        || { [ "$DECKY" = stopped ] && [ "$(cat "$DRL_DIR/decky-was-enabled" 2>/dev/null)" = yes ]; }; then
        BACK=yes
    fi
}

cmd_state() {
    local version kept
    find_user
    look
    printf 'drl=%s\ndecky=%s\ncan_go_back=%s\n' "$DRL" "$DECKY" "$BACK"
    [ -z "$WHY" ] || printf 'why_not=%s\n' "$WHY"
    version="$(version_in "$APP")"
    [ "$DRL" = none ] || [ -z "$version" ] || printf 'drl_version=%s\n' "$version"
    version="$(cat "$PARK_DECKY/services/.loader.version" 2>/dev/null || cat "$HOMEBREW/services/.loader.version" 2>/dev/null || true)"
    [ "$DECKY" = none ] || [ -z "$version" ] || printf 'decky_version=%s\n' "${version#v}"
    kept="$(other_version)"
    [ -z "$kept" ] || printf 'kept_version=%s\n' "$kept"
}

# Checks that switching to DeckyReloaded can finish, before anything is stopped or moved.
check_switch_to_drl() {
    [ -f "$MARKER" ] && return 0
    exists "$PARK_DECKY" && die "$PARK_DECKY already exists. Move it away and run this again; nothing was changed."
    local dir need free
    # the folders in it too: systemd mounts nothing over a link, which ~/homebrew/plugins becomes, and can stop the boot there
    for dir in "$HOMEBREW" "$HOMEBREW"/{plugins,settings,data,logs}; do
        [ -L "$dir" ] || ! mountpoint -q "$dir" 2>/dev/null \
            || die "$dir is a mount point and cannot be moved aside for Decky Loader. Mount the drive elsewhere and make $dir a link to it; nothing was changed."
    done
    [ -e "$PARK_DRL" ] || [ ! -d "$HOMEBREW" ] && return 0
    need=$(( $(du -skcH "$HOMEBREW" "$HOMEBREW"/{plugins,settings,data,logs} 2>/dev/null | tail -1 | cut -f1) + 102400 ))
    free="${DRL_FREE_KB:-$(df -Pk "$USER_HOME" | awk 'NR==2 {print $4}')}"
    [ "$free" -gt "$need" ] || error_code no-space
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
        # as the user: a link put there cannot lead root's write elsewhere
        as_user bash -c 'rm -f "$1.drl"; jq "del(.branch)" "$1" >"$1.drl" && mv -f "$1.drl" "$1" || rm -f "$1.drl"' _ "$settings" || true
    fi
    as_user touch "$1/${MARKER##*/}"
}

switch_to_drl() {
    [ -f "$MARKER" ] && return 0
    if [ -d "$PARK_DRL" ]; then
        say "Restoring DeckyReloaded's plugins and settings"
        as_user touch "$PARK_DRL/${MARKER##*/}" || return 1
        if [ -d "$HOMEBREW" ]; then mv -T "$HOMEBREW" "$PARK_DECKY" || return 1; fi
        mv -T "$PARK_DRL" "$HOMEBREW" || return 1
    elif [ -d "$HOMEBREW" ]; then
        say "Copying ~/homebrew for DeckyReloaded; Decky Loader keeps the original"
        rm -rf "$HOMEBREW.drl-copy"
        # whole on the disk before it takes the original's place
        if ! copy_homebrew "$HOMEBREW.drl-copy" || ! sync -f "$HOMEBREW.drl-copy"; then
            rm -rf "$HOMEBREW.drl-copy"
            return 1
        fi
        mv -T "$HOMEBREW" "$PARK_DECKY" || { rm -rf "$HOMEBREW.drl-copy"; return 1; }
        mv -T "$HOMEBREW.drl-copy" "$HOMEBREW" || return 1
        COPIED=1
    else
        as_user mkdir -p "$HOMEBREW.drl-copy" && as_user touch "$HOMEBREW.drl-copy/${MARKER##*/}" || return 1
        mv -T "$HOMEBREW.drl-copy" "$HOMEBREW" || return 1
    fi
}

switch_to_decky() {
    [ -f "$MARKER" ] || return 0
    if ! exists "$PARK_DECKY" && [ -x "$HOMEBREW/services/PluginLoader" ] && decky_service "$HOMEBREW" >/dev/null; then
        rm "$MARKER"  # Decky Loader was installed later, into this folder: it is its folder now
        return 0
    fi
    if exists "$PARK_DRL"; then
        local old
        old="$PARK_DRL-$(date '+%Y-%m-%d_%H.%M.%S')"
        mv -T "$PARK_DRL" "$old" || return 1
        say "An older $PARK_DRL is kept as $old."
    fi
    mv -T "$HOMEBREW" "$PARK_DRL" || return 1
    if exists "$PARK_DECKY"; then
        mv -T "$PARK_DECKY" "$HOMEBREW" || return 1
        # A copy made by this run, which did not start: the next install copies Decky Loader's folder as it is then
        [ -z "${COPIED:-}" ] || rm -rf "$PARK_DRL"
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
    local link="$HOMEBREW/plugins" entry
    [ -d "$PLUGINS_DIR" ] && [ -f "$MARKER" ] || return 0
    [ ! -L "$link" ] || rm "$link"
    if [ ! -d "$link" ]; then
        mv "$PLUGINS_DIR" "$link" || return 1
    else  # own_plugins was cut off half way
        for entry in "$PLUGINS_DIR"/* "$PLUGINS_DIR"/.[!.]*; do
            exists "$link/${entry##*/}" || ! exists "$entry" || mv "$entry" "$link/" || return 1
        done
    fi
    if [ -d "$BESIDE/.drl-previous" ] && [ ! -e "$HOMEBREW/.drl-previous" ]; then
        mv "$BESIDE/.drl-previous" "$HOMEBREW/" || return 1
    fi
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

# A delete that is cut off leaves no half of the folder under its name.
remove_whole() {
    rm -rf "$1.removed"
    ! exists "$1" || mv -T "$1" "$1.removed" || return 1
    rm -rf "$1.removed"
}

use_slot() {
    rm -f "$APP.new"
    ln -s "$1" "$APP.new"
    mv -fT "$APP.new" "$APP"
}

# A service file of the user's own stays, as the loader's own updates leave it.
keeps_own_unit() { grep -q '^Environment=KEEP_SYSTEMD_SERVICE=1' "$UNIT_DIR/$UNIT" 2>/dev/null; }

# Puts version NEW in use in place of OLD, which ran. Until NEW works, `previous` leads back to OLD, also when the device
# is turned off now; `trial` says that NEW has not shown yet that it works (as crates/drl-core/src/updater.rs, `replace`).
start_trial() {
    rm -f "$DRL_DIR/$UNIT.prev"
    if ! keeps_own_unit; then  # whole or not at all: an empty service file never starts
        cp "$UNIT_DIR/$UNIT" "$DRL_DIR/$UNIT.prev.new"
        sync "$DRL_DIR/$UNIT.prev.new"
        mv -f "$DRL_DIR/$UNIT.prev.new" "$DRL_DIR/$UNIT.prev"
    fi
    echo "$OLD" >"$DRL_DIR/previous"
    sync "$DRL_DIR/previous" || true  # the loader is stopped here: go on
    touch "$DRL_DIR/trial"
    use_slot "$NEW"
}

# The version in use does not run, and the device was turned off during its trial or it is what was downloaded again: the one
# before is in use again, so the new files do not take its place. Sets OLD and NEW again.
leave_broken_trial() {
    [ -f "$DRL_DIR/trial" ] || [ "v$(version_in "$APP")" = "${TAG:-}" ] || return 0
    [ -n "$(kept_version)" ] && ! runs "$UNIT" || return 0
    use_slot "$NEW"
    [ ! -f "$DRL_DIR/$UNIT.prev" ] || keeps_own_unit || mv -f "$DRL_DIR/$UNIT.prev" "$UNIT_DIR/$UNIT"
    find_slots
}

# Puts the version before back after the new one did not start; fails when that one does not start either.
back_to_previous() {
    local used
    used="$(readlink "$APP" || true)"
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true
    [ "$used" = "$OLD" ] || use_slot "$OLD" || return 1
    [ ! -f "$DRL_DIR/$UNIT.prev" ] || mv -f "$DRL_DIR/$UNIT.prev" "$UNIT_DIR/$UNIT"
    "$SYSTEMCTL" reset-failed "$UNIT" >/dev/null 2>&1 || true
    "$SYSTEMCTL" daemon-reload
    "$SYSTEMCTL" start "$UNIT" >/dev/null 2>&1 || true
    # only a version that ran is kept: not a new one, nor the kept one when it was tried now
    [ -z "${UNPACKED:-}" ] && [ "$used" = "$OLD" ] || rm -rf "${DRL_DIR:?}/$NEW" "$DRL_DIR/previous"
    remove_unused
    healthy "$UNIT" "$HEALTH_STEADY"
}

# Leaves the version in use and its Python, and the other version with its Python as `previous` when it can switch back
# by itself, also offline: it has decky-reloaded.sh (docs/design/rescue.md).
remove_unused() {
    local used other python kept="" dir
    used="$(readlink "$APP")"
    python="$(cat "$APP/python")"
    other=app-a; [ "$used" != app-a ] || other=app-b
    rm -f "$DRL_DIR/$UNIT.prev" "$DRL_DIR/$UNIT.prev.new" "$DRL_DIR/trial"
    if [ -f "$DRL_DIR/$other/decky-reloaded.sh" ] && kept="$(cat "$DRL_DIR/$other/python" 2>/dev/null)" && [ -n "$kept" ]; then
        echo "$other" >"$DRL_DIR/previous"
    else
        kept=""
        rm -rf "${DRL_DIR:?}/$other" "$DRL_DIR/previous"
    fi
    for dir in "$PYTHONS"/*; do
        [ "${dir##*/}" = "$python" ] || [ "${dir##*/}" = "$kept" ] || remove_whole "$dir"
    done
}

# The version in folder $1, as scripts/pack.sh wrote it.
version_in() {
    sed -n 's/^Version: //p' "$1"/backend/decky_loader-*.dist-info/METADATA 2>/dev/null | head -1 || true
}

# The version in $1 (app-a or app-b), when it is whole and can go back by itself (empty: not).
whole_version() {
    local python version
    { [ "$1" = app-a ] || [ "$1" = app-b ]; } && [ -f "$DRL_DIR/$1/decky-reloaded.sh" ] \
        && python="$(cat "$DRL_DIR/$1/python" 2>/dev/null)" && [ -n "$python" ] && [ -d "$PYTHONS/$python" ] || return 0
    version="$(version_in "$DRL_DIR/$1")"
    echo "${version:-?}"
}

# The user goes back from version $1: the core does not put it in again by itself (crates/drl-core/src/updater.rs, `tried`).
note_left() { [ -z "$1" ] || echo "$1" >>"$DRL_DIR/.tried-for-steam" || true; }

# The version kept to switch to (empty: none).
kept_version() {
    local slot
    slot="$(cat "$DRL_DIR/previous" 2>/dev/null || true)"
    [ "$slot" = "$(readlink "$APP" 2>/dev/null)" ] || whole_version "$slot"
}

# Can the version be switched while DeckyReloaded stays the loader in use? Not when Decky Loader was installed over it.
can_switch() { in_place && ! has_decky_unit; }

# What `rollback` starts: the version kept or, while DeckyReloaded is not the loader in use (going back to Decky Loader did
# not finish, or Decky Loader was installed over it), the version that was in use.
other_version() { if can_switch; then kept_version; else whole_version "$(readlink "$APP" 2>/dev/null)"; fi; }

# One change of the versions' folders at a time: the loader's own update holds the same lock until its watcher runs, and
# the watcher until it has decided (crates/drl-core/src/updater.rs, `lock_slots`).
slot_lock() {
    [ -z "${SLOT_LOCKED:-}" ] && [ -d "$DRL_DIR" ] || return 0
    exec 9>"$DRL_DIR/.slots.lock"
    if ! flock -n 9 || "$SYSTEMCTL" is-active --quiet decky-reloaded-update 2>/dev/null; then
        error_code busy
        die "DeckyReloaded is installing an update right now. Try again in a few minutes; nothing was changed."
    fi
    SLOT_LOCKED=1
}

fail_new() { drop_new; die "$@"; }
# The new version's folder is the kept one until `previous` is gone: then it is the new version's. One that is in use
# goes only when this run unpacked it: then the version from before is in use again, or none.
drop_new() {
    if [ -n "${UNPACKED:-}" ] && [ "$(readlink "$APP")" = "$NEW" ]; then
        if [ -n "$OLD" ]; then use_slot "$OLD"; else rm -f "$APP"; fi
    fi
    [ -f "$DRL_DIR/previous" ] || [ "$(readlink "$APP")" = "$NEW" ] || rm -rf "${DRL_DIR:?}/$NEW"
    rm -rf "$DRL_DIR"/*.tar.gz "$PYTHONS"/*.new
}

unpack() {  # packed file, folder
    rm -rf "$2"
    mkdir -p "$2"
    tar -xzf "$1" -C "$2" --strip-components=1 --no-same-owner || fail_new "could not unpack $(basename "$1")."
    sync -f "$2" || fail_new "could not write $(basename "$1") to the disk."  # whole before anything leads there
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
    leave_broken_trial
    rm -f "$DRL_DIR/previous"
    UNPACKED=1
    unpack "$DRL_DIR/program.tar.gz" "$DRL_DIR/$NEW"
    used="$(cat "$APP/python" 2>/dev/null || true)"
    for dir in "$PYTHONS"/*; do  # the kept version's
        [ ! -d "$dir" ] || [ "${dir##*/}" = "$used" ] || [ "${dir##*/}" = "$python" ] || remove_whole "$dir"
    done
    [ "$fetched" = true ] || return 0
    unpack "$DRL_DIR/python.tar.gz" "$PYTHONS/$python.new"
    mv "$PYTHONS/$python.new" "$PYTHONS/$python"
    sync -f "$PYTHONS" || fail_new "could not write $python to the disk."  # the new name too
}

# The highest release in GitHub's list on stdin, not the last published: a stable one, or of any kind when $1 is true.
newest_release() {
    jq -c --argjson pre "$1" \
        '[.[] | select(.draft | not) | select($pre or ((.prerelease | not) and (.tag_name | test("-pre") | not)))
          | select(.tag_name | test("^v[0-9]+\\.[0-9]+\\.[0-9]+(-pre\\.?[0-9]+)?$"))]
          | max_by(.tag_name | ltrimstr("v") | capture("^(?<a>[0-9]+)\\.(?<b>[0-9]+)\\.(?<c>[0-9]+)(-pre\\.?(?<p>[0-9]+))?")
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
        FAILED_CODE=download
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
        LIMITED=true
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

# Over GitHub's limit for its list of releases the files can still be downloaded. Sets TAG and DIRECT to release $1
# (`--version`), or for a first install to the one this copy comes from; fails when neither is known.
known_release() {
    local tag="${1:+v${1#v}}"
    [ -n "$tag" ] || [ -n "$(version_in "$APP")" ] || tag="$INSTALLER_RELEASE"
    [ "${LIMITED:-false}" = true ] && [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-pre\.?[0-9]+)?$ ]] || return 1
    TAG="$tag"
    DIRECT="https://github.com/$REPO/releases/download/$TAG"
    say "GitHub does not list the releases for now (its limit for this network). Going on with $TAG."
}

# Prints the address of asset $1 of RELEASE and its size; without a list only the address.
asset() {
    if [ -n "${DIRECT:-}" ]; then
        echo "$DIRECT/$1"
    else
        jq -r --arg a "$1" '.assets[] | select(.name == $a) | "\(.browser_download_url) \(.size)"' <<<"$RELEASE"
    fi
}

# Sets RELEASE (JSON) and TAG to release $2 (`--version`), or else to the highest stable version (or highest of any
# kind with --beta). Before the first stable release the highest beta, said plainly.
find_release() {
    local prerelease="$1" wanted="${2:-}"
    command -v jq >/dev/null || die "jq is required."
    if ! get_releases; then
        known_release "$wanted" || { [ -z "${FAILED_CODE:-}" ] || error_code "$FAILED_CODE"; die "$FAILED"; }
        signed_sums || die "$FAILED"
        return 0
    fi
    if ! pick_release "$prerelease" "$wanted"; then
        [ -z "$wanted" ] || die "release v${wanted#v} not found in $REPO."
        die "no release found in $REPO."
    fi
    [ "$ONLY_BETA" = false ] \
        || say "There is no stable release yet. $TAG is a beta: a test version, which may have problems."
    signed_sums || die "$FAILED"
}

# Sets SUMS to RELEASE's SHA256SUMS when it is signed with a key in RELEASE_KEY; otherwise says why in FAILED.
signed_sums() {
    local name url _ files line key="" ok=true
    command -v openssl >/dev/null || { FAILED="openssl is required."; return 1; }
    files="$(mktemp -d)"
    for name in SHA256SUMS SHA256SUMS.sig; do
        url="" && read -r url _ < <(asset "$name") || true
        [ -n "$url" ] || { FAILED="release $TAG is not signed: it has no $name."; ok=false; break; }
        curl -fsSL --max-time 30 -o "$files/$name" "$url" || { FAILED="download of $name failed."; ok=false; break; }
    done
    if [ "$ok" = true ]; then
        ok=false
        while IFS= read -r line; do  # openssl reads one key from a file
            key+="$line"$'\n'
            [ "$line" = "-----END PUBLIC KEY-----" ] || continue
            printf '%s' "$key" >"$files/key.pem"
            key=""
            ! openssl pkeyutl -verify -pubin -inkey "$files/key.pem" -rawin -in "$files/SHA256SUMS" \
                -sigfile "$files/SHA256SUMS.sig" >/dev/null 2>&1 || { ok=true; break; }
        done <<<"$RELEASE_KEY"
        if [ "$ok" = true ]; then
            SUMS="$(cat "$files/SHA256SUMS")"
        else
            FAILED="release $TAG is not signed with DeckyReloaded's key, nothing was changed."
        fi
    fi
    rm -rf "$files"
    [ "$ok" = true ]
}

# The installer of the release the command would use, when that release is newer than this copy's: it has the fixes
# made since. It is checked like a release's files, runs in place of this copy with the same arguments, and does not do
# this again. Before anything is changed, and as the user; with --version or --file, offline, or without such a release,
# this copy goes on.
update_myself() {
    local prerelease arg sha url dir rc=0
    [ -n "$INSTALLER_RELEASE" ] && [ -z "${DRL_INSTALLER_UPDATED:-}" ] && command -v jq >/dev/null || return 0
    find_user
    prerelease="$(on_beta)"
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
        && [ "$(sha256sum "$dir/decky-reloaded.sh" | cut -d' ' -f1)" = "$sha" ] \
        && grep -qxF "INSTALLER_RELEASE=\"$TAG\"" "$dir/decky-reloaded.sh"; then  # not an old signed one under a new tag
        say "Using the installer of $TAG, newer than this one ($INSTALLER_RELEASE)"
        DRL_INSTALLER_UPDATED=1 bash "$dir/decky-reloaded.sh" "$@" || rc=$?
        rm -rf "$dir"
        exit "$rc"
    fi
    rm -rf "$dir"
    say "Could not get the installer of $TAG; going on with this one."
}

# Is DeckyReloaded's version $1 newer than $2? Tags as find_release reads them; anything else (dev, local) is never newer.
is_newer_release() {
    jq -en --arg a "$1" --arg b "$2" 'def k: ltrimstr("v")
        | capture("^(?<a>[0-9]+)\\.(?<b>[0-9]+)\\.(?<c>[0-9]+)(-pre\\.?(?<p>[0-9]+))?$")
        | [.a, .b, .c, (.p // "1e18")] | map(tonumber); ($a | k) > ($b | k)' >/dev/null 2>&1
}

# `true` when "the newest" is the newest beta or stable release: in the panel's channel Beta or, as long as the panel has
# noted none, when the version in use is a beta. As crates/drl-core/src/updater.rs, `channel`; needs find_user.
on_beta() {
    local branch=""
    ! is_ours || branch="$(as_user jq .branch "$HOMEBREW/settings/loader.json" 2>/dev/null || true)"
    case "$branch" in
        0) echo false ;;
        1) echo true ;;
        *) is_beta "$(version_in "$APP")" && echo true || echo false ;;
    esac
}

is_beta() { [[ "$1" == *-* ]]; }

check_sha() {  # file, expected sha256 (empty: no check)
    [ -z "$2" ] || [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ] \
        || fail_new "checksum mismatch for $(basename "$1" .tar.gz), nothing was changed."
}

# Downloads asset $1 of RELEASE to $2, checking its size and its checksum in the signed SUMS.
fetch_asset() {
    local name="$1" dest="$2" url="" size="" sha
    read -r url size < <(asset "$name") || true
    [ -n "$url" ] || fail_new "release $TAG has no $name build."
    sha="$(awk -v n="$name" '$2 == n || $2 == "*" n { print tolower($1); exit }' <<<"$SUMS")"
    [[ "$sha" =~ ^[0-9a-f]{64}$ ]] || fail_new "$name is not in the signed checksums of release $TAG."
    # shellcheck disable=SC2086  # no progress bar in the window's log
    curl -fL ${DRL_WINDOW:+-sS} --connect-timeout 20 --speed-limit 1000 --speed-time 60 -o "$dest" "$url" \
        || { error_code download; fail_new "download of $name failed."; }
    [ -z "$size" ] || [ "$(stat -c %s "$dest")" = "$size" ] || fail_new "download of $name is incomplete."
    check_sha "$dest" "$sha"
}

write_unit() {
    mkdir -p "$UNIT_DIR"
    sed "s|\${HOMEBREW_FOLDER}|$HOMEBREW|g" "$APP/$UNIT" >"$UNIT_DIR/$UNIT.tmp"
    mv -f "$UNIT_DIR/$UNIT.tmp" "$UNIT_DIR/$UNIT"
}

# Is plugin_loader.service our other name, not Decky Loader's own service?
has_decky_name() { [ "$(readlink "$UNIT_DIR/$DECKY_UNIT" 2>/dev/null)" = "$UNIT" ]; }

# The service file of Decky Loader is saved next to the plugins, on /home: SteamOS updates do not reach that.
take_decky_name() {
    has_decky_name && return 0
    local link="$UNIT_DIR/$DECKY_UNIT" saved="$BESIDE/$DECKY_UNIT.decky"
    if has_decky_unit; then
        cp --preserve=mode,timestamps "$link" "$saved.new" && sync "$saved.new" && mv -f "$saved.new" "$saved" || return 1
    fi
    ln -sfn "$UNIT" "$link.new"
    mv -fT "$link.new" "$link"
}

give_decky_name_back() {
    local link="$UNIT_DIR/$DECKY_UNIT" saved
    rm -f "$UNIT_DIR/$UNIT" "$link.new" || return 1
    ! has_decky_name || rm -f "$link"
    if ! has_decky_unit && saved="$(decky_service "$HOMEBREW")"; then
        cp --preserve=mode,timestamps "$saved" "$link.new" && sync "$link.new" && mv -fT "$link.new" "$link" \
            && sync -f "$UNIT_DIR"  # the saved one goes soon
    fi
}

token() { curl -fs --max-time 2 "http://127.0.0.1:$PORT/auth/token" 2>/dev/null; }

answers() { token >/dev/null; }

runs() { "$SYSTEMCTL" is-active --quiet "$1" && answers; }

# Waits until service $1 has answered $2 times in a row; fails when it does not. Each start of a loader makes a new token: one
# that crashes again and again can be back between two questions.
healthy() {
    local end=$((SECONDS + HEALTH_TIMEOUT)) in_a_row=0 now before=""
    while [ "$SECONDS" -lt "$end" ]; do
        if "$SYSTEMCTL" is-active --quiet "$1" && now="$(token)"; then
            [ "$now" = "$before" ] || in_a_row=0
            before="$now"
            in_a_row=$((in_a_row + 1))
            [ "$in_a_row" -lt "$2" ] || return 0
        else
            in_a_row=0
        fi
        # systemd has given up on it, so waiting longer only leaves the user without plugins
        ! "$SYSTEMCTL" is-failed --quiet "$1" 2>/dev/null || return 1
        sleep 1
    done
    return 1
}

cmd_install() {
    local prerelease="" version="" file="" sha="" python_file="" python_sha="" tag installed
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
    STEPS=5 AT=0
    next_step
    resolve_user
    check_user_loader
    find_cpu
    mkdir -p "$DRL_DIR"
    mkdir -p "$PYTHONS" 2>/dev/null || { PYTHONS="$SYSROOT/var/opt/decky-reloaded"; mkdir -p "$PYTHONS"; }
    [ -n "$SYSROOT" ] || { chown root:root "$DRL_DIR" "$PYTHONS"; chmod 755 "$DRL_DIR" "$PYTHONS"; }
    slot_lock
    finish_cut_switch
    find_slots
    (check_switch_to_drl) || { drop_new; exit 1; }

    if [ -n "$file" ]; then
        [ -f "$file" ] || die "$file not found."
        tag="local"
        next_step
        cp -f "$file" "$DRL_DIR/program.tar.gz"
        check_sha "$DRL_DIR/program.tar.gz" "$sha"
        prepare_new file "$python_file" "$python_sha"
    else
        installed="$(version_in "$APP")"
        [ -n "$prerelease" ] || prerelease="$(on_beta)"
        find_release "$prerelease" "$version"
        # in the channel Stable, a beta that does not run is still repaired with a beta
        if [ -z "$version" ] && [ "$prerelease" = false ] && is_beta "$installed" \
            && is_newer_release "$installed" "$TAG" && ! runs "$UNIT"; then
            find_release true
        fi
        tag="$TAG"
        if [ -z "$version" ] && [ -n "$installed" ] && is_newer_release "$installed" "$tag"; then
            say "DeckyReloaded $installed is installed and there is nothing newer. To go back to $tag, run: install --version $tag"
            runs "$UNIT" || die "DeckyReloaded $installed does not run, and there is no newer version."
            exit 0
        fi
        next_step
        if [ -z "$version" ] && [ "v$installed" = "$tag" ] && runs "$UNIT"; then
            say "DeckyReloaded $installed is the newest version. It is set up and started again, without a download."
            RAN=1
            turn_on_again "$tag"
            return 0
        fi
        say "Downloading DeckyReloaded $tag"
        fetch_asset "decky-reloaded-$CPU.tar.gz" "$DRL_DIR/program.tar.gz"
        prepare_new release
        ! is_newer_release "$installed" "$tag" || note_left "$installed"
    fi

    turn_on "$tag"
}

# Turns on the version that `app` leads to already, called $1 in the messages. The kept one stays.
turn_on_again() {
    drop_new  # what a run that was cut off left
    NEW="$OLD" OLD=""
    turn_on "$1"
}

# Makes version NEW the loader in use, called $1 in the messages. OLD, when it ran, comes back if NEW does not start.
turn_on() {
    local steam cef kept was=""
    # Remember whether Decky Loader was in use, so going back restores exactly that.
    if has_decky_unit && "$SYSTEMCTL" is-enabled --quiet "$DECKY_UNIT" 2>/dev/null; then
        was=yes
    elif [ ! -f "$DRL_DIR/decky-was-enabled" ]; then
        # DeckyReloaded's folder without this note: the system was installed again and /home kept, so systemd knows nothing
        # of Decky Loader any more
        was=no
        [ ! -f "$MARKER" ] || [ ! -x "$PARK_DECKY/services/PluginLoader" ] || was=yes
    fi
    if [ -n "$was" ]; then
        echo "$was" >"$DRL_DIR/decky-was-enabled.new"
        mv "$DRL_DIR/decky-was-enabled.new" "$DRL_DIR/decky-was-enabled"
    fi

    next_step
    UPDATING=false
    [ -z "$OLD" ] || ! in_place || UPDATING=true
    trap 'put_back "DeckyReloaded could not be put in use."' EXIT
    trap 'exit 130' INT TERM HUP
    if ! has_decky_name; then
        say "Stopping Decky Loader"
        "$SYSTEMCTL" stop "$DECKY_UNIT" >/dev/null 2>&1 || true  # still enabled: it is back if the device turns off now
    fi
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true

    switch_to_drl || put_back "could not copy ~/homebrew."
    trap 'trap - EXIT; exit 130' INT TERM HUP  # the device may be turning off: a second run finishes this

    if [ -z "$SYSROOT" ] && command -v getenforce >/dev/null && [ "$(getenforce)" = Enforcing ]; then
        chcon -t bin_t "$DRL_DIR/$NEW/drl-core"
    fi
    if [ "$UPDATING" = true ]; then start_trial; else use_slot "$NEW"; fi

    own_plugins || put_back "could not move the plugins to $PLUGINS_DIR."
    write_shortcuts  # before the start: they are the way back when this is cut off
    kept="$HOMEBREW/settings/.drl-trusted.json"
    if [ ! -f "$DRL_DIR/trusted.json" ] && [ -f "$kept" ]; then  # read as the user: it may be a link by now
        as_user cat "$kept" >"$DRL_DIR/trusted.json.new" && mv -f "$DRL_DIR/trusted.json.new" "$DRL_DIR/trusted.json" \
            && as_user rm -f "$kept" || rm -f "$DRL_DIR/trusted.json.new"
    fi
    for steam in "$USER_HOME/.steam/steam" "$USER_HOME/.var/app/com.valvesoftware.Steam/data/Steam"; do
        cef="$steam/.cef-enable-remote-debugging"
        [ -d "$steam" ] && [ ! -e "$cef" ] || continue
        echo "$cef" >>"$DRL_DIR/cef-made"
        as_user touch "$cef" || say "Could not turn on Steam's remote debugging ($cef): without it the panel does not show."
    done

    keeps_own_unit || write_unit
    has_decky_name || "$SYSTEMCTL" disable "$DECKY_UNIT" >/dev/null 2>&1 || true
    take_decky_name || put_back "could not save Decky Loader's service file."
    "$SYSTEMCTL" daemon-reload
    next_step
    say "Starting DeckyReloaded"
    "$SYSTEMCTL" enable --now "$UNIT" >/dev/null || true  # healthy tells

    next_step
    if ! healthy "$UNIT" "$HEALTH_STEADY"; then
        error_code not-started
        put_back "DeckyReloaded $1 did not start."
    fi
    trap - EXIT INT TERM HUP
    remove_unused
    say "DeckyReloaded $1 is running."
    ! exists "$PARK_DECKY" || say "Decky Loader's folder is kept unchanged in $PARK_DECKY."
}

# The end of an install or a switch that cannot go on, also when just a command of it failed: the version before runs again,
# or else Decky Loader.
put_back() {  # why
    trap - EXIT INT TERM HUP
    if [ "$UPDATING" = true ] && back_to_previous; then
        die "$1 The version before is running again."
    fi
    if [ -n "${RAN:-}" ]; then  # the version in use was only set up again
        "$SYSTEMCTL" reset-failed "$UNIT" >/dev/null 2>&1 || true
        "$SYSTEMCTL" daemon-reload || true
        "$SYSTEMCTL" enable --now "$UNIT" >/dev/null 2>&1 || true
        ! healthy "$UNIT" "$HEALTH_STEADY" || die "$1 It runs again as before."
        if [ -n "$(kept_version)" ]; then  # it crashes again and again
            OLD="$(cat "$DRL_DIR/previous")"
            ! back_to_previous || die "$1 The version before is running again."
        fi
    fi
    printf 'Error: %s Putting back what was there before.\n' "$1" >&2
    drop_new
    cmd_uninstall --keep-files
    exit 1
}

# Before anything changes, and before root is asked for: Decky Loader could not start again. The choice is the user's.
ask_before_leaving() {
    local answer=""
    find_user
    look
    [ -n "$WHY" ] && [ "$DECKY" != none ] || return 0
    [[ " $* " != *" --anyway "* ]] || return 0
    if [ -t 0 ] && [ -z "${DRL_WINDOW:-}" ]; then
        say "$WHY"
        read -rp "Go on? Then no plugin loader runs. [y/N] " answer || true
        [[ "$answer" == [yY]* ]] || { say "Nothing was changed."; exit 0; }
        LEAVE=--anyway
    elif [ "$(id -u)" -ne 0 ]; then
        die "$WHY Nothing was changed. To go on all the same, run: uninstall --anyway"
    else
        say "$WHY"  # the rescue page has asked
    fi
}

cmd_uninstall() {
    local keep=false cef again="" never=""
    [[ " $* " != *" --keep-files "* ]] || keep=true
    STEPS=3 AT=0
    next_step
    resolve_user
    rm -rf "$DRL_DIR.removed" "$SYSROOT"/{opt,var/opt}/decky-reloaded.removed
    if ! is_ours && ! { exists "$PARK_DECKY" && ! exists "$HOMEBREW"; }; then
        if [ ! -d "$DRL_DIR" ]; then
            remove_shortcuts
            remove_whole "$PYTHONS"
            say "DeckyReloaded is not installed."
            return 0
        fi
        # left by an install that never took over from Decky Loader: that one stays as it is, on or off
        [ -f "$UNIT_DIR/$UNIT" ] || [ -f "$DRL_DIR/decky-was-enabled" ] || never=yes
    fi
    slot_lock
    [ -z "$never" ] || echo no >"$DRL_DIR/decky-was-enabled" || true
    finish_cut_switch
    tell_what_decky_lacks
    say "Stopping DeckyReloaded"
    "$SYSTEMCTL" disable --now "$UNIT" >/dev/null 2>&1 || true
    if has_decky_unit && "$SYSTEMCTL" is-active --quiet "$DECKY_UNIT"; then  # started or installed since: in the folder that moves
        [ ! -d "$DRL_DIR" ] || echo yes >"$DRL_DIR/decky-was-enabled"
        "$SYSTEMCTL" stop "$DECKY_UNIT" >/dev/null 2>&1 || true
    fi

    next_step
    give_plugins_back || say "Could not move the plugins back to ~/homebrew/plugins: they are in $PLUGINS_DIR."
    # where plugins' updates may come from goes with their settings, for a later install of DeckyReloaded
    if [ -f "$MARKER" ] && [ -f "$DRL_DIR/trusted.json" ] && [ -d "$HOMEBREW/settings" ]; then
        as_user bash -c 'rm -f "$1"; cat >"$1"' _ "$HOMEBREW/settings/.drl-trusted.json" <"$DRL_DIR/trusted.json" || true
    fi
    switch_to_decky || die "could not move ~/homebrew. Run this again to finish."
    give_decky_name_back || die "could not write Decky Loader's service file. Run this again to finish."
    "$SYSTEMCTL" daemon-reload

    next_step
    # nothing of DeckyReloaded goes before Decky Loader runs: `uninstall` can try again, `rollback` turns DeckyReloaded on
    if ! start_decky_if_it_was_on; then
        [ -z "$(other_version)" ] || again=", or return to DeckyReloaded (rollback)"
        [[ " $* " == *" --anyway "* ]] \
            || die "Decky Loader is back in its place, but it does not start. Nothing was deleted: try again (uninstall)$again, also without internet. To remove DeckyReloaded all the same: uninstall --anyway"
        say "Decky Loader does not start. Its folder is as it was."
    fi
    if [ ! -e "$HOMEBREW/services/PluginLoader" ] && [ -f "$DRL_DIR/cef-made" ]; then
        while IFS= read -r cef; do as_user rm -f "$cef"; done <"$DRL_DIR/cef-made"
    fi
    remove_shortcuts  # also with --keep-files: DeckyReloaded is no longer the loader
    sync -f "$USER_HOME" || true  # Decky Loader's folder is back on the disk before the way to finish this goes
    rmdir "$PLUGINS_DIR" 2>/dev/null || true
    [ -d "$PLUGINS_DIR" ] || rm -rf "$BESIDE"  # still there: plugins that could not be moved
    if [ "$keep" = true ]; then
        rm -f "$DRL_DIR/decky-was-enabled"
    else
        remove_whole "$PYTHONS"
        remove_whole "$DRL_DIR"
    fi
    [ ! -d "$PARK_DRL" ] || say "DeckyReloaded's plugins and settings are kept in $PARK_DRL."
    say "Done."
}

# Fails when Decky Loader should run and does not answer.
start_decky_if_it_was_on() {
    if [ ! -x "$HOMEBREW/services/PluginLoader" ] || [ ! -f "$UNIT_DIR/$DECKY_UNIT" ]; then
        say "Decky Loader is not installed. Install it from https://decky.xyz to get it back."
    elif [ "$(cat "$DRL_DIR/decky-was-enabled" 2>/dev/null)" = no ]; then
        say "Decky Loader is installed but was off before; left off."
    else
        say "Starting Decky Loader"
        "$SYSTEMCTL" reset-failed "$DECKY_UNIT" >/dev/null 2>&1 || true
        "$SYSTEMCTL" enable --now "$DECKY_UNIT" >/dev/null || return 1
        healthy "$DECKY_UNIT" 3
    fi
}

cmd_status() {
    "$SYSTEMCTL" is-active --quiet "$UNIT" && echo "DeckyReloaded: running" || echo "DeckyReloaded: not running"
    ! has_decky_name && "$SYSTEMCTL" is-active --quiet "$DECKY_UNIT" && echo "Decky Loader: running" || echo "Decky Loader: not running"
    # Decky Loader's installer (also `ujust setup-decky` on Bazzite) writes its own service over our other name and
    # installs into the folder in use, ours.
    find_user
    if in_place && has_decky_unit; then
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
    find_user
    local home="$USER_HOME" logs out dir log disabled="" installed name version folder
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
        log="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/decky-reloaded/installer.log"
        [ ! -f "$log" ] || { printf '\nThe last work of the installer'"'"'s window:\n'; tail -n 200 "$log"; }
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
    local choice="" kept leave="Go back to Decky Loader"
    find_user
    look
    if [ "$DRL" != none ] || [ "$BACK" = yes ]; then
        kept="$(other_version)"
        [ "$DECKY" != none ] || leave="Remove DeckyReloaded (your plugins and settings are kept)"
        printf '1) Update DeckyReloaded\n2) Update to the latest beta\n3) %s\n4) Save a problem report\n' "$leave"
        [ -z "$kept" ] || printf '5) Switch to version %s (works offline)\n' "$kept"
        printf '%s) Cancel\n' "$([ -z "$kept" ] && echo 5 || echo 6)"
        read -rp 'Choose: ' choice || true
        case "$choice" in
            1) main install ;; 2) main install --beta ;; 3) main uninstall ;; 4) main report ;;
            5) [ -z "$kept" ] || main rollback ;;
        esac
    else
        printf '1) Install DeckyReloaded\n2) Install the latest beta\n3) Cancel\n'
        read -rp 'Choose: ' choice || true
        case "$choice" in
            1) main install ;; 2) main install --beta ;;
        esac
    fi
}

# The installer's window. It is a Python program at the end of this file (scripts/pack.sh), or next to it in the
# repository. Whatever keeps it from opening, the menu in a terminal does the same.
cmd_window() {
    local script code=0 terminal
    script="$(realpath -s -- "$0")"
    { if [ -f "${script%/*}/installer-window.py" ]; then cat "${script%/*}/installer-window.py"
        else sed '1,/^#WINDOW$/d' "$script"; fi; } | /usr/bin/python3 -I - "$script" || code=$?
    [ "$code" != 0 ] || return 0
    [ ! -t 0 ] || { cmd_menu; return; }
    for terminal in "konsole -e" "ptyxis --" "gnome-terminal --" "xterm -e"; do
        command -v "${terminal%% *}" >/dev/null || continue
        # shellcheck disable=SC2086,SC2016  # a command and its option; $0 is for the new shell
        exec $terminal bash -c 'bash "$0" menu; read -rp "Press Enter to close. " _' "$script"
    done
    die "no window and no terminal can be opened. In a terminal, run: bash $script menu"
}

# Switches to the version kept before (docs/design/rescue.md), offline. The version left is kept in its place, so a second
# switch goes forward again. A version that does not start is dropped, and the one before runs again.
cmd_rollback() {
    local version
    STEPS=3 AT=0
    resolve_user
    slot_lock
    find_slots
    version="$(other_version)"
    [ -n "$version" ] && { ! can_switch || [ "$(cat "$DRL_DIR/previous")" = "$NEW" ]; } \
        || die "no other version is kept to switch to; nothing was changed."
    if ! can_switch; then
        finish_cut_switch
        check_switch_to_drl
        say "Turning DeckyReloaded $version on again"
        turn_on_again "$version"
        return 0
    fi
    next_step
    say "Switching to DeckyReloaded $version"
    note_left "$(version_in "$APP")"
    UPDATING=true
    trap 'put_back "The other version could not be put in use."' EXIT
    trap 'trap - EXIT; exit 130' INT TERM HUP
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true
    next_step
    start_trial
    keeps_own_unit || write_unit
    "$SYSTEMCTL" daemon-reload
    "$SYSTEMCTL" start "$UNIT" >/dev/null 2>&1 || true
    next_step
    if healthy "$UNIT" "$HEALTH_STEADY"; then
        trap - EXIT INT TERM HUP
        remove_unused
        say "DeckyReloaded $version is running. The version before is kept: switching again goes back to it."
        return 0
    fi
    error_code not-started
    echo "$version" >"$DRL_DIR/.update-failed"  # the panel tells about it at its next start
    put_back "DeckyReloaded $version did not start."
}

# Where the shortcuts go: the application menu and the desktop.
shortcut_places() {
    local desktop
    printf '%s\n' "$USER_HOME/.local/share/applications"
    desktop="$(as_user env HOME="$USER_HOME" xdg-user-dir DESKTOP 2>/dev/null || true)"
    [ -n "$desktop" ] && [ "$desktop" != "$USER_HOME" ] || desktop="$USER_HOME/Desktop"
    [ ! -d "$desktop" ] || printf '%s\n' "$desktop"
}

# Written as the user, so a link put there cannot lead root's write elsewhere. The installer's window has its shortcut in the
# application menu only. Both look for the script in more places than `app`: a copy stays next to the plugins.
write_shortcuts() {
    local dir
    [ -f "$APP/$SHORTCUT" ] && [ -f "$APP/decky-reloaded.sh" ] || { remove_shortcuts; return 0; }
    cp "$APP/decky-reloaded.sh" "$BESIDE/decky-reloaded.sh.new" && mv -f "$BESIDE/decky-reloaded.sh.new" "$BESIDE/decky-reloaded.sh" || true
    while IFS= read -r dir; do
        as_user mkdir -p "$dir" && as_user install -m 755 "$APP/$SHORTCUT" "$dir/$SHORTCUT" \
            || say "Could not put the rescue shortcut into $dir."
    done < <(shortcut_places)
    dir="$USER_HOME/.local/share/applications"
    [ ! -f "$APP/$WINDOW_SHORTCUT" ] || as_user install -m 755 "$APP/$WINDOW_SHORTCUT" "$dir/$WINDOW_SHORTCUT" \
        || say "Could not put the installer's shortcut into $dir."
}

remove_shortcuts() {
    local dir
    while IFS= read -r dir; do rm -f "$dir/$SHORTCUT" "$dir/$WINDOW_SHORTCUT"; done < <(shortcut_places)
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
    local cmd="${1:-}" LEAVE=""
    [ $# -gt 0 ] && shift
    find_pythons
    case "$cmd" in
        install) update_myself "$cmd" "$@"; become_root "$cmd" "$@"; cmd_install "$@" ;;
        # never replaced by a downloaded installer: these work offline
        uninstall) ask_before_leaving "$@"; become_root "$cmd" "$@" ${LEAVE:+"$LEAVE"}; cmd_uninstall "$@" ;;
        rollback) become_root "$cmd" "$@"; cmd_rollback ;;
        work) cmd_work "$@" ;;
        forget-password) cmd_forget_password ;;
        state) cmd_state ;;
        status) cmd_status ;;
        report) cmd_report ;;
        menu) cmd_menu ;;
        window) cmd_window ;;
        rescue) cmd_rescue ;;
        *) sed -n '2,13p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 2 ;;
    esac
}

main "$@"; exit
