# Installation

## SteamOS

1. Switch to Desktop Mode and open a terminal (Konsole).
2. Run:

   ```sh
   curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-pre.1/decky-reloaded.sh && bash decky-reloaded.sh install
   ```

3. Go back to Game Mode. DeckyReloaded is in the Quick Access menu (the plug icon).

Until 1.0.0 every release is a beta, a test version: the installer takes the newest one and says so.

If you have no admin (sudo) password yet, the installer offers to set a temporary one and removes it when it is done.

### With a window instead of a terminal

On KDE Plasma, which SteamOS has, you can instead download `decky-reloaded-installer.desktop` from the
[newest release](https://github.com/DeckyReloaded/decky-reloaded/releases) and open it: a window installs DeckyReloaded with a
few clicks. GNOME's Files does not run downloaded launchers: download `decky-reloaded.sh` from the same page instead and run
`bash decky-reloaded.sh window` in the folder it is in. Without GTK 4 a text menu opens instead.

After installing, the same window is **DeckyReloaded** in the application menu: update, switch to the version you had before, go
back to Decky Loader, save a report. Going back and switching the version need no internet.

You can close the terminal or the window during an install; it goes on. If the device loses power, run the same again: it
finishes.

## Without GitHub on the device

For a device that cannot reach GitHub: on another computer, download these from the
[release](https://github.com/DeckyReloaded/decky-reloaded/releases) and copy them into one folder on the device:

- `decky-reloaded.sh`
- `decky-reloaded-x86_64.tar.gz` (or `arm64`)
- `python-…-x86_64.tar.gz` (or `arm64`)
- `SHA256SUMS`

Then, in that folder:

```bash
sha256sum -c --ignore-missing SHA256SUMS
bash decky-reloaded.sh install --file decky-reloaded-x86_64.tar.gz --python-file python-*-x86_64.tar.gz
```

Every file must be `OK` before you install: installed this way, the files are not checked against the release's signature.
The store and updates need the network later.

## Coming from Decky Loader

Your plugins and settings come along: DeckyReloaded gets a copy, and Decky Loader's own `~/homebrew` folder is kept
untouched as `~/homebrew-decky`. Only one of the two loaders runs at a time. See
[Going back to Decky Loader](Going-back-to-Decky-Loader.md).

## Other systems

| System | State |
|---|---|
| SteamOS (x86_64) | tested on a Lenovo Legion Go 2, not yet on a Steam Deck |
| Armada (ARM64) | tested on an AYN Odin 3 |
| Bazzite, CachyOS Handheld | the installer is tested; tell us how Steam's interface does |

On x86_64 the processor needs AVX2 and ADX (Intel since Broadwell, AMD since Zen); the installer checks it before it changes
anything.

Windows and desktop Linux without Steam's Game Mode are not supported.

## Updates

DeckyReloaded checks for its own updates every 6 hours and shows a banner in the Quick Access menu; install it from
Settings → General. Plugins are updated from Settings → Plugins or the store. Choose Stable or Beta in Settings → General →
Update channel ([Release channels](../releases.md)).

When the panel does not work after a Steam update, a message in Game Mode says so, and DeckyReloaded installs a newer version by
itself as soon as no game runs, unless you turned automatic update checks off.

## Installer commands

Once DeckyReloaded is installed, first copy the script of the version you have:
`cp /var/lib/decky-reloaded/app/decky-reloaded.sh .`

```
bash decky-reloaded.sh install                  newest release of your channel
bash decky-reloaded.sh install --beta           newest beta
bash decky-reloaded.sh install --version TAG    a chosen release, also an older one
bash decky-reloaded.sh uninstall                back to Decky Loader (no internet needed)
bash decky-reloaded.sh uninstall --anyway       the same, also when Decky Loader does not start
bash decky-reloaded.sh rollback                 the version you had before (no internet needed)
bash decky-reloaded.sh window                   the installer's window
bash decky-reloaded.sh status                   which loader runs
bash decky-reloaded.sh report                   a problem report when the panel does not start
```

Every release is signed; the installer refuses one whose signature does not match. If a new version does not start,
the installer puts the previous one back by itself. It never goes back to an older version unless you name it with `--version`.
