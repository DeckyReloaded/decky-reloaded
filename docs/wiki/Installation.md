# Installation

## SteamOS

1. Switch to Desktop Mode and open a terminal (Konsole).
2. Run:

   ```sh
   curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-rc.1/decky-reloaded.sh && bash decky-reloaded.sh install
   ```

3. Go back to Game Mode. DeckyReloaded is in the Quick Access menu (the plug icon).

Until 1.0.0 every release is a beta, a test version: the installer takes the newest one and says so.

If you have no admin (sudo) password yet, the installer offers to set a temporary one and removes it when it is done.

On KDE Plasma you can instead download `decky-reloaded-installer.desktop` from the
[newest release](https://github.com/DeckyReloaded/decky-reloaded/releases) and open it. GNOME's Files does not run
downloaded launchers: use the command above there.

## Coming from Decky Loader

Your plugins and settings come along: DeckyReloaded gets a copy, and Decky Loader's own `~/homebrew` folder is kept
untouched as `~/homebrew-decky`. Only one of the two loaders runs at a time. See
[Going back to Decky Loader](Going-back-to-Decky-Loader).

## Other systems

| System | State |
|---|---|
| SteamOS (x86_64) | tested on a Lenovo Legion Go 2 |
| Armada (ARM64) | tested on an AYN Odin 3 |
| Bazzite, CachyOS Handheld | the installer is tested; tell us how Steam's interface does |

Windows and desktop Linux without Steam's Game Mode are not supported.

## Updates

DeckyReloaded checks for its own updates every 6 hours and shows a banner in the Quick Access menu; install it from
Settings → General. Plugins are updated from Settings → Plugins or the store. Choose Stable or Beta in Settings → General →
Update channel ([Release channels](Release-channels)).

## Installer commands

```
bash decky-reloaded.sh install                  newest release of your channel
bash decky-reloaded.sh install --beta           newest beta
bash decky-reloaded.sh install --version TAG    a chosen release, also an older one
bash decky-reloaded.sh uninstall                back to Decky Loader
bash decky-reloaded.sh status                   which loader runs
bash decky-reloaded.sh report                   a problem report when the panel does not start
```

Every release is signed; the installer refuses one whose signature does not match. If a new version does not start,
the installer puts the previous one back by itself.
