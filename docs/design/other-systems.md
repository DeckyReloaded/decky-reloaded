# The installer on other systems

`dist/decky-reloaded.sh` on systems other than SteamOS, in virtual machines (`scripts/dev/vm.py`: QEMU with KVM in WSL, no window;
screen and keys through QMP, SSH on a local port). Steam's interface is not tested this way: that is left to testers.

## Tested (2026-12-11)

Both with a user named `tester`, not `deck`, a local build of 0.1.0 and a plugin with a Python backend (Battery Tracker).

| System | Decky before | Install | Update | Back to Decky | After a reboot |
|---|---|---|---|---|---|
| Bazzite 45.20261207 (bazzite-deck, SELinux enforcing) | `ujust setup-decky install` (v4.0.0-pre2) | yes | yes | yes | yes |
| CachyOS Handheld (`linux-cachyos-deckify` 7.3.8, `cachyos-handheld` 1.4.3) | Decky's `install_release.sh` | yes | yes | yes | yes |

In each: Decky's folder stays as it was in `~/homebrew-decky`; going back restores it and starts Decky; installing again brings
DeckyReloaded's plugins back from `~/homebrew-reloaded`.

On Bazzite with SELinux: `drl-core` gets `bin_t`, the core and the plugin host run as `unconfined_service_t`, Python in
`/opt/decky-reloaded` is `usr_t` and runs; no AVC denials after the start, a plugin's backend and a reboot. Bazzite also links
`/home/deck` to the user's home for plugins that assume `deck`.

## Armada: `/opt` is read-only

On Armada (AYN Odin 3, 20261211) `/` and with it `/opt` is composefs, read-only and empty, unlike Bazzite where `/opt` leads to
`/var/opt`. Where `/opt/decky-reloaded` is not there and cannot be made, the installer puts the Pythons in `/var/opt/decky-reloaded`
(`find_pythons`), and the core looks there when `/opt/decky-reloaded` is missing (`updater::pythons`). SteamOS keeps `/opt`,
because its `/var` is too small for two Pythons. The service file stays the same, so a core of an older version can still
update to this one. The `.pyc` files keep `/opt/decky-reloaded` as their source path; only tracebacks show it.

## Armada: its script for Decky Loader

Seen on an AYN Odin 3 (Armada 20261224). Armada has a drop-in for `plugin_loader.service`, and systemd applies it to
DeckyReloaded too, because that is our second name. It does two things:

- It runs `armada-decky-loader apply` before each start. When `~/homebrew/services` has no Decky Loader, or an older one than the
  system brings, the script writes its own there and sets `branch` in `loader.json`, which is our update channel. Our service
  file points the script's `ARMADA_DECKY_BUNDLED` at a folder that does not exist, so it finds nothing to install.
- It sets `KEEP_SYSTEMD_SERVICE=1`. The core reads that from our service file instead of the environment.

`armada-decky-loader check`, after an update of Steam, runs on its own. It can restart DeckyReloaded once and changes nothing.

## Decky's installer while DeckyReloaded is in use

`ujust setup-decky install` on Bazzite (and Decky's `install_release.sh` anywhere) replaces the link `plugin_loader.service` with
Decky's own unit and puts `services/PluginLoader` into the active `~/homebrew`. Stopping `plugin_loader` stops DeckyReloaded through
the shared name, so afterwards Decky runs with DeckyReloaded's folder, DeckyReloaded is disabled and `status` says Decky is running.
Nothing is lost: Decky's own folder is still in `~/homebrew-decky`. Installing DeckyReloaded again takes the name back (Decky's
new unit is kept in `/var/lib/decky-reloaded`), and going back to Decky afterwards restores Decky's folder as usual.

`decky-reloaded.sh status` says so, with or without root: our service file is there, `plugin_loader.service` is a file and not our
link, and `~/homebrew` is DeckyReloaded's folder. It tells to run `install`, and `uninstall` after it to go back to Decky
(`tests/installer`; on Bazzite with `ujust setup-decky install`).

## Setting the machines up

- Bazzite: the ISO from download.bazzite.gg (still Fedora 41 in December 2026) installs its embedded OCI image with a kickstart
  (`ostreecontainer --url=/run/install/repo/bazzite-deck-stable --transport=oci`, `part / --fstype=xfs`; btrfs from a plain
  `part` line did not mount), given in GRUB's command line as `inst.ks=http://10.0.2.2:8800/...`. Then `rpm-ostree upgrade`
  and a reboot bring the current image.
- CachyOS: the handheld ISO's live desktop and its headless `cachyos-installer` ran out of memory and space in 8 GB; booted
  instead with `systemd.unit=multi-user.target copytoram=n` and installed with `pacstrap` (`base linux-cachyos-deckify
  cachyos-handheld` and the keyrings), `systemd-boot`, `systemd-networkd`.
- In OVMF only devices with a `bootindex` are tried, so the disk has one after the CD.
