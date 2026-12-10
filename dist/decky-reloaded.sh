#!/usr/bin/env bash
# DeckyReloaded installer.
#
#   decky-reloaded.sh install [--prerelease]
#   decky-reloaded.sh install --file PATH --core-file PATH [--sha256 HASH] [--core-sha256 HASH]   local build
#   decky-reloaded.sh uninstall [--keep-files]   go back to Decky Loader
#   decky-reloaded.sh status
#   decky-reloaded.sh menu                       interactive (used by the desktop launcher)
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
SYSROOT="${DRL_SYSROOT:-}"  # tests only: prefix for system paths, skips ownership and SELinux changes
SYSTEMCTL="${DRL_SYSTEMCTL:-systemctl}"
PORT="${DRL_PORT:-1337}"
HEALTH_TIMEOUT="${DRL_HEALTH_TIMEOUT:-60}"
UNIT=decky-reloaded.service
DECKY_UNIT=plugin_loader.service
UNIT_DIR="$SYSROOT/etc/systemd/system"
DRL_DIR="$SYSROOT/var/lib/decky-reloaded"
BIN="$DRL_DIR/PluginLoader"
CORE="$DRL_DIR/drl-core"  # Rust core; starts PluginLoader behind it

say() { printf '==> %s\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

TEMP_PASS='Decky!'

become_root() {
    [ -n "$SYSROOT" ] || [ "$(id -u)" -eq 0 ] && return 0
    [ -f "$0" ] || die "run it with sudo: curl -fsSL <url> | sudo bash -s -- $*"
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
}

# Checks that switching to DeckyReloaded can finish, before anything is stopped or moved.
check_switch_to_drl() {
    [ -f "$MARKER" ] && return 0
    [ -e "$PARK_DECKY" ] && die "$PARK_DECKY already exists. Move it away and run this again; nothing was changed."
    [ -e "$PARK_DRL" ] || [ ! -d "$HOMEBREW" ] && return 0
    local need free
    need=$(( $(du -sk "$HOMEBREW" | cut -f1) + 102400 ))
    free="${DRL_FREE_KB:-$(df -Pk "$USER_HOME" | awk 'NR==2 {print $4}')}"
    [ "$free" -gt "$need" ] \
        || die "not enough free space to copy ~/homebrew (needs $(( need / 1024 )) MB); nothing was changed."
}

switch_to_drl() {
    [ -f "$MARKER" ] && return 0
    if [ -d "$PARK_DRL" ]; then
        say "Restoring DeckyReloaded's plugins and settings"
        [ -d "$HOMEBREW" ] && mv "$HOMEBREW" "$PARK_DECKY"
        mv "$PARK_DRL" "$HOMEBREW"
    elif [ -d "$HOMEBREW" ]; then
        say "Copying ~/homebrew for DeckyReloaded; Decky Loader keeps the original"
        rm -rf "$HOMEBREW.drl-copy"
        if ! cp -a --reflink=auto "$HOMEBREW" "$HOMEBREW.drl-copy"; then
            rm -rf "$HOMEBREW.drl-copy"
            return 1
        fi
        mv "$HOMEBREW" "$PARK_DECKY"
        mv "$HOMEBREW.drl-copy" "$HOMEBREW"
    else
        as_user mkdir -p "$HOMEBREW"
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

as_user() {
    if [ -n "$SYSROOT" ]; then "$@"; else sudo -u "$TARGET_USER" "$@"; fi
}

# Release assets: PluginLoader / drl-core on x86_64, PluginLoader-arm64 / drl-core-arm64 on ARM.
asset_suffix() {
    case "${DRL_ARCH:-$(uname -m)}" in
        x86_64|amd64) echo "" ;;
        aarch64|arm64) echo "-arm64" ;;
        *) die "unsupported CPU architecture $(uname -m)." ;;
    esac
}

# An update keeps the version before, as the loader's own updates do (crates/drl-core/src/updater.rs).
keep_previous() {
    ln -f "$CORE" "$CORE.prev"
    ln -f "$BIN" "$BIN.prev"
    cp -f "$UNIT_DIR/$UNIT" "$DRL_DIR/$UNIT.prev"
    [ ! -f "$DRL_DIR/.loader.version" ] || cp -f "$DRL_DIR/.loader.version" "$DRL_DIR/.loader.version.prev"
}

# Puts it back after the new version did not start; fails when that one does not start either.
back_to_previous() {
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true
    mv -f "$CORE.prev" "$CORE"
    mv -f "$BIN.prev" "$BIN"
    mv -f "$DRL_DIR/$UNIT.prev" "$UNIT_DIR/$UNIT"
    [ ! -f "$DRL_DIR/.loader.version.prev" ] || mv -f "$DRL_DIR/.loader.version.prev" "$DRL_DIR/.loader.version"
    "$SYSTEMCTL" reset-failed "$UNIT" >/dev/null 2>&1 || true
    "$SYSTEMCTL" daemon-reload
    "$SYSTEMCTL" start "$UNIT" >/dev/null 2>&1 || true
    healthy
}

fail_new() { rm -f "$BIN.new" "$CORE.new"; die "$@"; }

# Sets RELEASE (JSON) and TAG to the newest stable release (or newest of any kind with --prerelease).
find_release() {
    local prerelease="$1" json auth=()
    command -v jq >/dev/null || die "jq is required."
    [ -n "${GITHUB_TOKEN:-}" ] && auth=(-H "Authorization: Bearer $GITHUB_TOKEN")
    json="$(curl -fsSL --max-time 30 "${auth[@]}" "https://api.github.com/repos/$REPO/releases")" \
        || die "could not reach GitHub."
    RELEASE="$(jq -c --argjson pre "$prerelease" \
        '[.[] | select(.draft | not) | select($pre or (.prerelease | not))][0] // empty' <<<"$json")"
    [ -n "$RELEASE" ] || die "no release found in $REPO."
    TAG="$(jq -r .tag_name <<<"$RELEASE")"
}

check_sha() {  # file, expected sha256 (empty: no check)
    [ -z "$2" ] || [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ] \
        || fail_new "checksum mismatch for $(basename "$1" .new), nothing was changed."
}

# Downloads asset $1 of RELEASE to $2, checking its size and checksum.
fetch_asset() {
    local name="$1" dest="$2" url="" size="" sha=""
    read -r url size sha < <(jq -r --arg a "$name" '.assets[] | select(.name == $a)
        | "\(.browser_download_url) \(.size) \(.digest // "" | sub("^sha256:"; ""))"' <<<"$RELEASE") || true
    [ -n "$url" ] || fail_new "release $TAG has no $name build."
    [ -n "$sha" ] || fail_new "release $TAG has no checksum for $name."
    curl -fL --max-time 600 -o "$dest" "$url" || fail_new "download of $name failed."
    [ "$(stat -c %s "$dest")" = "$size" ] || fail_new "download of $name is incomplete."
    check_sha "$dest" "$sha"
}

write_unit() {
    mkdir -p "$UNIT_DIR"
    sed "s|\${HOMEBREW_FOLDER}|$HOMEBREW|g" >"$UNIT_DIR/$UNIT.tmp" <<'EOF'
[Unit]
Description=DeckyReloaded plugin loader
After=network.target
[Service]
Type=simple
User=root
Restart=always
KillMode=process
TimeoutStopSec=15
ExecStart=/var/lib/decky-reloaded/drl-core -- /var/lib/decky-reloaded/PluginLoader
WorkingDirectory=/var/lib/decky-reloaded
Environment=UNPRIVILEGED_PATH=${HOMEBREW_FOLDER}
Environment=PRIVILEGED_PATH=${HOMEBREW_FOLDER}
Environment=LOG_LEVEL=INFO
[Install]
WantedBy=multi-user.target
EOF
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
    local end=$((SECONDS + HEALTH_TIMEOUT))
    while [ "$SECONDS" -lt "$end" ]; do
        curl -fs --max-time 2 "http://127.0.0.1:$PORT/auth/token" >/dev/null 2>&1 && return 0
        sleep 1
    done
    return 1
}

cmd_install() {
    local prerelease=false file="" sha="" core_file="" core_sha="" tag
    while [ $# -gt 0 ]; do
        case "$1" in
            --prerelease) prerelease=true ;;
            --file) file="${2:?}"; shift ;;
            --sha256) sha="${2:?}"; shift ;;
            --core-file) core_file="${2:?}"; shift ;;
            --core-sha256) core_sha="${2:?}"; shift ;;
            *) die "unknown option $1" ;;
        esac
        shift
    done
    resolve_user
    mkdir -p "$DRL_DIR"
    [ -n "$SYSROOT" ] || { chown root:root "$DRL_DIR"; chmod 755 "$DRL_DIR"; }

    if [ -n "$file" ]; then
        [ -f "$file" ] || die "$file not found."
        [ -n "$core_file" ] && [ -f "$core_file" ] || die "--file also needs --core-file with the matching drl-core."
        tag="local"
        cp -f "$file" "$BIN.new"
        cp -f "$core_file" "$CORE.new"
        check_sha "$BIN.new" "$sha"
        check_sha "$CORE.new" "$core_sha"
    else
        find_release "$prerelease"
        tag="$TAG"
        say "Downloading DeckyReloaded $tag"
        fetch_asset "drl-core$(asset_suffix)" "$CORE.new"
        fetch_asset "PluginLoader$(asset_suffix)" "$BIN.new"
    fi
    chmod 755 "$BIN.new" "$CORE.new"
    check_switch_to_drl || { rm -f "$BIN.new" "$CORE.new"; exit 1; }

    # Remember once whether Decky Loader was in use, so going back restores exactly that.
    if [ ! -f "$DRL_DIR/decky-was-enabled" ]; then
        if "$SYSTEMCTL" is-enabled --quiet "$DECKY_UNIT" 2>/dev/null; then echo yes; else echo no; fi \
            >"$DRL_DIR/decky-was-enabled"
    fi

    if ! has_decky_name; then
        say "Stopping Decky Loader"
        "$SYSTEMCTL" disable --now "$DECKY_UNIT" >/dev/null 2>&1 || true
    fi
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true

    if ! switch_to_drl; then
        rm -f "$BIN.new" "$CORE.new"
        start_decky_if_it_was_on
        die "could not copy ~/homebrew; Decky Loader is back as it was."
    fi

    local updating=false
    if [ -f "$CORE" ] && [ -f "$BIN" ] && [ -f "$UNIT_DIR/$UNIT" ]; then
        updating=true
        keep_previous
    fi
    mv -f "$CORE.new" "$CORE"
    mv -f "$BIN.new" "$BIN"
    echo "$tag" >"$DRL_DIR/.loader.version"
    if [ -z "$SYSROOT" ] && command -v getenforce >/dev/null && [ "$(getenforce)" = Enforcing ]; then
        chcon -t bin_t "$BIN" "$CORE"
    fi

    as_user mkdir -p "$HOMEBREW/plugins"
    for steam in "$USER_HOME/.steam/steam" "$USER_HOME/.var/app/com.valvesoftware.Steam/data/Steam"; do
        [ -d "$steam" ] && as_user touch "$steam/.cef-enable-remote-debugging"
    done

    write_unit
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
    say "Stopping DeckyReloaded"
    "$SYSTEMCTL" disable --now "$UNIT" >/dev/null 2>&1 || true
    rm -f "$UNIT_DIR/$UNIT"
    give_decky_name_back
    "$SYSTEMCTL" daemon-reload
    switch_to_decky
    start_decky_if_it_was_on
    if [ "$keep" = false ]; then
        rm -rf "$DRL_DIR"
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
}

cmd_menu() {
    local choice
    if [ -f "$UNIT_DIR/$UNIT" ]; then
        printf '1) Update DeckyReloaded\n2) Update to the latest prerelease\n3) Go back to Decky Loader\n4) Cancel\n'
        read -rp 'Choose: ' choice
        case "$choice" in
            1) cmd_install ;; 2) cmd_install --prerelease ;; 3) cmd_uninstall ;; *) exit 0 ;;
        esac
    else
        printf '1) Install DeckyReloaded\n2) Install the latest prerelease\n3) Cancel\n'
        read -rp 'Choose: ' choice
        case "$choice" in
            1) cmd_install ;; 2) cmd_install --prerelease ;; *) exit 0 ;;
        esac
    fi
}

main() {
    local cmd="${1:-}"
    [ $# -gt 0 ] && shift
    case "$cmd" in
        install|uninstall|menu) become_root "$cmd" "$@"; "cmd_$cmd" "$@" ;;
        status) cmd_status ;;
        *) sed -n '2,8p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 2 ;;
    esac
}

main "$@"
