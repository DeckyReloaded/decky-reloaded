# When something does not work

Most commands here run in Desktop Mode, in a terminal (Konsole on SteamOS), in the folder where you downloaded
`decky-reloaded.sh`. If you no longer have it:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-rc.1/decky-reloaded.sh
```

## First: a problem report

A report collects the versions, the plugins and their recent logs into one file. Nothing is sent anywhere. Look through
it before you pass it on: plugins can write anything in their logs (GitHub tokens are hidden).

- From the panel: Settings → General → Problem report → **Save report**.
- When the panel does not start: `bash decky-reloaded.sh report`.

Both save the file in `~/homebrew/logs`. Attach it to an issue.

## The panel is missing from the Quick Access menu

1. `bash decky-reloaded.sh status` says whether DeckyReloaded runs, and whether Decky Loader runs instead.
2. If it is not running, restart it: `sudo systemctl restart decky-reloaded`, then switch to Game Mode again.
3. Still nothing: save a report (`bash decky-reloaded.sh report`) and open an issue.

## Steam's interface crashed

DeckyReloaded shows a crash screen that names the plugin it suspects and offers to turn it off, uninstall it or go back to
its previous version. After 3 crashes in a row it starts in **safe mode** with all plugins off; turn them on again one by
one in Settings → Plugins to find the one at fault.

## Port 1337 is taken

`journalctl -u decky-reloaded` says `cannot listen on 127.0.0.1:1337`: another program already uses the loader's port,
most often Decky Loader, started again by its own installer. `status` says so;
`bash decky-reloaded.sh install` takes DeckyReloaded back, or `uninstall` goes back to Decky Loader.

## A plugin does not work

- Settings → Plugins → the plugin's **…** menu → **Information** shows its state and errors; **Log** shows the end of
  its log.
- **Reload** restarts it. After an update that broke it, **Back to x.y** puts the previous version back with its
  settings.
- If it also does not work on Decky Loader, it is a problem of the plugin: report it to its author.

## Going back to Decky Loader

```sh
bash decky-reloaded.sh uninstall
```

Decky Loader comes back exactly as it was. DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded` for the next
install. A plugin that DeckyReloaded has and Decky Loader does not (or has in an older version) is listed, so you can
install it there.

## A previous version of DeckyReloaded

`bash decky-reloaded.sh install --version TAG` installs that release (its signature is checked as usual). If a new
version does not start, the installer puts the previous one back by itself.

## Still stuck

Ask in GitHub Discussions, or open an issue with the report attached. Security problems: see [SECURITY.md](../SECURITY.md).
