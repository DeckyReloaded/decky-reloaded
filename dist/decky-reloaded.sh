#!/usr/bin/env bash
# DeckyReloaded installer.
#
#   decky-reloaded.sh install [--prerelease] [--file PATH [--sha256 HASH]]
#   decky-reloaded.sh uninstall [--keep-files]   go back to Decky Loader
#   decky-reloaded.sh status
#   decky-reloaded.sh menu                       interactive (used by the desktop launcher)
#
# One-line install:  curl -fsSL <release>/decky-reloaded.sh | sudo bash -s -- install
#
# The active loader always owns the real ~/homebrew, so plugins find their usual paths. Switching to
# DeckyReloaded parks Decky Loader's folder untouched as ~/homebrew-decky and gives DeckyReloaded a copy;
# going back parks DeckyReloaded's folder as ~/homebrew-reloaded and puts Decky's back exactly as it was.
# The two services conflict in systemd, so they never run together.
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

asset_name() {
    case "${DRL_ARCH:-$(uname -m)}" in
        x86_64|amd64) echo PluginLoader ;;
        aarch64|arm64) echo PluginLoader-arm64 ;;
        *) die "unsupported CPU architecture $(uname -m)." ;;
    esac
}

# Prints "tag url size sha256" of the newest stable release (or newest of any kind with --prerelease).
find_release() {
    local prerelease="$1" asset json auth=()
    command -v jq >/dev/null || die "jq is required."
    asset="$(asset_name)"
    [ -n "${GITHUB_TOKEN:-}" ] && auth=(-H "Authorization: Bearer $GITHUB_TOKEN")
    json="$(curl -fsSL --max-time 30 "${auth[@]}" "https://api.github.com/repos/$REPO/releases")" \
        || die "could not reach GitHub."
    jq -r --arg a "$asset" --argjson pre "$prerelease" '
        [.[] | select(.draft | not) | select($pre or (.prerelease | not))][0]
        | . as $r | (.assets[] | select(.name == $a))
        | "\($r.tag_name) \(.browser_download_url) \(.size) \(.digest // "" | sub("^sha256:"; ""))"
    ' <<<"$json" | head -1
}

write_unit() {
    mkdir -p "$UNIT_DIR"
    sed "s|\${HOMEBREW_FOLDER}|$HOMEBREW|g" >"$UNIT_DIR/$UNIT.tmp" <<'EOF'
[Unit]
Description=DeckyReloaded plugin loader
After=network.target
Conflicts=plugin_loader.service
[Service]
Type=simple
User=root
Restart=always
KillMode=process
TimeoutStopSec=15
ExecStart=/var/lib/decky-reloaded/PluginLoader
WorkingDirectory=/var/lib/decky-reloaded
Environment=UNPRIVILEGED_PATH=${HOMEBREW_FOLDER}
Environment=PRIVILEGED_PATH=${HOMEBREW_FOLDER}
Environment=LOG_LEVEL=INFO
[Install]
WantedBy=multi-user.target
EOF
    mv -f "$UNIT_DIR/$UNIT.tmp" "$UNIT_DIR/$UNIT"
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
    local prerelease=false file="" sha="" tag url size
    while [ $# -gt 0 ]; do
        case "$1" in
            --prerelease) prerelease=true ;;
            --file) file="${2:?}"; shift ;;
            --sha256) sha="${2:?}"; shift ;;
            *) die "unknown option $1" ;;
        esac
        shift
    done
    resolve_user
    mkdir -p "$DRL_DIR"
    [ -n "$SYSROOT" ] || { chown root:root "$DRL_DIR"; chmod 755 "$DRL_DIR"; }

    if [ -n "$file" ]; then
        [ -f "$file" ] || die "$file not found."
        tag="local"
        cp -f "$file" "$BIN.new"
    else
        read -r tag url size sha < <(find_release "$prerelease") || true
        [ -n "${url:-}" ] || die "no release with a $(asset_name) build found in $REPO."
        say "Downloading DeckyReloaded $tag"
        curl -fL --max-time 600 -o "$BIN.new" "$url" || die "download failed."
        [ "$(stat -c %s "$BIN.new")" = "$size" ] || { rm -f "$BIN.new"; die "download is incomplete."; }
        [ -n "$sha" ] || { rm -f "$BIN.new"; die "the release has no checksum."; }
    fi
    if [ -n "$sha" ] && [ "$(sha256sum "$BIN.new" | cut -d' ' -f1)" != "$sha" ]; then
        rm -f "$BIN.new"
        die "checksum mismatch, nothing was changed."
    fi
    chmod 755 "$BIN.new"
    check_switch_to_drl || { rm -f "$BIN.new"; exit 1; }

    # Remember once whether Decky Loader was in use, so going back restores exactly that.
    if [ ! -f "$DRL_DIR/decky-was-enabled" ]; then
        if "$SYSTEMCTL" is-enabled --quiet "$DECKY_UNIT" 2>/dev/null; then echo yes; else echo no; fi \
            >"$DRL_DIR/decky-was-enabled"
    fi

    say "Stopping Decky Loader"
    "$SYSTEMCTL" disable --now "$DECKY_UNIT" >/dev/null 2>&1 || true
    "$SYSTEMCTL" stop "$UNIT" >/dev/null 2>&1 || true

    if ! switch_to_drl; then
        rm -f "$BIN.new"
        start_decky_if_it_was_on
        die "could not copy ~/homebrew; Decky Loader is back as it was."
    fi

    mv -f "$BIN.new" "$BIN"
    echo "$tag" >"$DRL_DIR/.loader.version"
    if [ -z "$SYSROOT" ] && command -v getenforce >/dev/null && [ "$(getenforce)" = Enforcing ]; then
        chcon -t bin_t "$BIN"
    fi

    as_user mkdir -p "$HOMEBREW/plugins"
    for steam in "$USER_HOME/.steam/steam" "$USER_HOME/.var/app/com.valvesoftware.Steam/data/Steam"; do
        [ -d "$steam" ] && as_user touch "$steam/.cef-enable-remote-debugging"
    done

    write_unit
    "$SYSTEMCTL" daemon-reload
    say "Starting DeckyReloaded"
    "$SYSTEMCTL" enable --now "$UNIT" >/dev/null

    if ! healthy; then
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
    "$SYSTEMCTL" is-active --quiet "$DECKY_UNIT" && echo "Decky Loader: running" || echo "Decky Loader: not running"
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
