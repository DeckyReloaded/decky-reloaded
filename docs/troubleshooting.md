# When something does not work

Most commands here run in Desktop Mode, in a terminal (Konsole on SteamOS). First copy the script of the version you have:

```sh
cp /var/lib/decky-reloaded/app/decky-reloaded.sh .
```

If that file is gone, download it:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-pre.1/decky-reloaded.sh
```

Commands with `sudo` ask for your admin password. SteamOS has none at first: set one with `passwd`.

## First: a problem report

A report collects the versions, the plugins and their recent logs into one file. Nothing is sent anywhere. Look through
it before you pass it on: plugins can write anything in their logs (GitHub tokens are hidden).

- From the panel: Settings → General → Problem report → **Save report**.
- When the panel does not start: `bash decky-reloaded.sh report`.

Both save the file in `~/homebrew/logs`. Attach it to an issue.

## The panel is missing from the Quick Access menu

After a Steam update that DeckyReloaded does not know yet, a message in Game Mode says so. Your games are not affected.
DeckyReloaded looks for a newer version by itself and installs it as soon as no game runs, unless you turned automatic update
checks off. Without a network it tries again later. It does not install a version you went back from: do that on the rescue
page (below).

Otherwise switch to Desktop Mode and open **DeckyReloaded – rescue**, on the desktop or in the application menu. It opens a page
in your web browser, without Steam and, except for updates, without the network, that:

- says whether the panel started in Steam;
- turns plugins off and on, one by one or all at once, and turns safe mode on and off;
- switches to the version of DeckyReloaded you had before (kept after each update, also offline);
- looks for an update of DeckyReloaded and installs it;
- goes back to Decky Loader;
- saves a problem report.

Plugin changes act at once; Steam's interface takes them over when you go back to Game Mode. SteamOS has no web browser
of its own: install Firefox or Chrome from Discover. Without a browser, or when DeckyReloaded does not answer, the
shortcut shows the installer's menu in a terminal instead, with the same version switch and the way back to Decky
Loader. If the shortcut is gone, `bash /var/lib/decky-reloaded/app/decky-reloaded.sh rescue` does the same, or open
<http://127.0.0.1:1337/rescue> in the browser.

Also:

1. `bash decky-reloaded.sh status` says whether DeckyReloaded runs, and whether Decky Loader runs instead.
2. If it is not running, restart the device, or only DeckyReloaded: `sudo systemctl restart decky-reloaded`, then switch to
   Game Mode again.
3. Still nothing: save a report (`bash decky-reloaded.sh report`) and open an issue.

## Steam's interface crashed

A plugin that crashes Steam's interface twice within a minute is turned off by itself, and a notification says which: turn it
on again in Settings → Plugins. When that does not help, DeckyReloaded shows a crash screen that names the plugin it suspects
and offers to turn it off, uninstall it or go back to its previous version. When it names no plugin, try again; if the error
comes back, turn off all plugins there and turn them on one by one in Settings → Plugins. After 3 crashes in a row it starts in **safe mode** with all plugins off; turn them on again one by
one in Settings → Plugins to find the one at fault.

## Steam is too old

The panel needs the interface of current Steam clients; on an older one a message says so. Let Steam update: Steam's own
**Settings → System → Check for updates**. If Steam stays old, something blocks its updates: look for a line
`BootStrapperInhibitAll=enable` in `~/.steam/steam/steam.cfg`, delete it and restart Steam.

## Port 8080 is taken

DeckyReloaded reaches Steam's interface on port 8080, as Decky Loader does. When another program (a web server, a
container, Syncthing, a torrent client) has it, the panel cannot start: the rescue page and `journalctl -u decky-reloaded` say
that another program answers there. `sudo ss -ltnp 'sport = :8080'` names it. Give that program another port and restart Steam.

## Another loader starts with your session

Installing stops with `another plugin loader starts with …'s session`, or `journalctl -u decky-reloaded` names one: a
`plugin_loader.service` of your own systemd (some loader builds set one up without root). Both loaders use port 1337 and
start the same plugins, which can make Steam's interface crash until DeckyReloaded stops. Turn the other one off, as your
own user and without `sudo`:

```
systemctl --user disable --now plugin_loader.service
```

Then install or restart DeckyReloaded.

## Port 1337 is taken

`journalctl -u decky-reloaded` says `cannot listen on 127.0.0.1:1337`: another program already uses the loader's port,
most often Decky Loader, started again by its own installer. `status` says so;
`bash decky-reloaded.sh install` takes DeckyReloaded back, or `uninstall` goes back to Decky Loader.

## A plugin does not work

- Settings → Plugins says under the plugin's name when it crashed or was stopped. Its **…** menu → **Information** shows an
  error of its panel; **Log** there shows the end of its log.
- **Reload** restarts it. After an update that broke it, **Back to x.y** puts the previous version back with its
  settings.
- A plugin that refuses to write through links (`cannot follow a link`) can fail to save under DeckyReloaded: one that
  works out Decky's folder from where its own files are, instead of `decky.DECKY_HOME`, reaches `data`, `settings` and
  `logs` through links. Known with Launch Curtain.
- If it also does not work on Decky Loader, it is a problem of the plugin: report it to its author.

## Going back to Decky Loader

In Desktop Mode open **DeckyReloaded** in the application menu and choose **Go back to Decky Loader**. It works without
internet, also when DeckyReloaded does not start. In a terminal:

```sh
bash decky-reloaded.sh uninstall
```

Decky Loader comes back exactly as it was. DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded` for the next
install. A plugin that DeckyReloaded has and Decky Loader does not (or has in an older version) is listed
(in the window under **Details**), so you can install it there.

- **It says that Decky Loader cannot start again.** Nothing was changed yet. If your plugins are on an SD card, insert it and
  try again. If you go on all the same (`uninstall --anyway`), no loader runs until you install Decky Loader from
  <https://decky.xyz>.
- **Decky Loader does not start afterwards.** Nothing was deleted. Try again (`uninstall`), or turn DeckyReloaded on again
  (`rollback`); neither needs internet. `uninstall --anyway` removes DeckyReloaded all the same.
- **You deleted `~/homebrew`.** Decky Loader's own folder, if you had it, waits in `~/homebrew-decky`: go back as usual, or run
  `install` to repair DeckyReloaded.
- **The installer refuses a mount point.** A drive mounted at `~/homebrew` or at a folder in it cannot be moved aside. Mount it
  elsewhere, make that folder a link to it, and run the installer again.
- **The device was turned off, or the installer was closed, half way.** Run the same again: it finishes what was left.

## The temporary password is still set

Without an admin password on your account the installer sets `Decky!` and removes it when it is done. If the device was
turned off in between, open the installer again and let it finish, or run `sudo passwd -d "$USER"` and type `Decky!`. If
your account may not use `sudo`, set a password of your own with `passwd`.

## A previous version of DeckyReloaded

After an update the version before stays on the device. The rescue page's **Switch to version X**, or
`bash decky-reloaded.sh rollback`, puts it back without the network; switching again goes forward. A version that does
not start is dropped and the one in use comes back by itself.

`bash decky-reloaded.sh install --version TAG` installs any release (its signature is checked as usual). If a new
version does not start, the installer puts the previous one back by itself.

If the device was turned off right after an update and DeckyReloaded does not start since, nobody was there to put the
previous version back: switch to it with **DeckyReloaded – rescue** or `rollback`.

## After starting an earlier version of SteamOS

An earlier SteamOS (chosen in the boot menu) can have an older DeckyReloaded whose files are partly gone. If
DeckyReloaded does not start there, run `bash decky-reloaded.sh install` again; plugins and settings stay.

## Still stuck

Ask in GitHub Discussions, or open an issue with the report attached. Security problems: see [SECURITY.md](../SECURITY.md).
