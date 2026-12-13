#!/usr/bin/env bash
# On a test device with DeckyReloaded installed by dist/decky-reloaded.sh: switch to Decky Loader and back, to run a
# plugin on both (2f, reports/2026-12-13-2f-projekt.md §2.4). Run as root from the folder with decky-reloaded.sh:
#
#   SUDO_USER=deck bash switch-loader.sh decky                 Decky Loader with its own ~/homebrew
#   SUDO_USER=deck bash switch-loader.sh drl <release folder>  DeckyReloaded again, from the packs in that folder
#
# Refuses while a game runs. Waits until the loader serves its port. The OLED's Magic Black overlay goes back to off
# with every loader start: restore it right after (DeckyKit magic_black restore).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
[ "$(id -u)" = 0 ] || { echo "run as root"; exit 1; }
if pgrep -f 'reaper SteamLaunch' >/dev/null; then echo "a game is running: not now"; exit 1; fi

case "${1:-}" in
    decky)
        bash "$here/decky-reloaded.sh" uninstall --keep-files
        unit=plugin_loader ;;
    drl)
        dir="${2:?the folder with decky-reloaded-<cpu>.tar.gz and python-*.tar.gz}"
        pack=$(ls "$dir"/decky-reloaded-"$(uname -m)".tar.gz)
        python=$(ls "$dir"/python-*-"$(uname -m)".tar.gz | tail -1)
        bash "$here/decky-reloaded.sh" install --file "$pack" --python-file "$python"
        unit=decky-reloaded ;;
    *) echo "usage: switch-loader.sh decky | drl <release folder>"; exit 1 ;;
esac

for _ in $(seq 60); do
    if systemctl is-active -q "$unit" && ss -ltn 'sport = :1337' | grep -q 1337; then
        echo "$unit is up: restore Magic Black now"
        exit 0
    fi
    sleep 1
done
echo "$unit did not come up within 60 s: journalctl -u $unit"
exit 1
