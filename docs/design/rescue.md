# Rescue page

When Steam's interface or DeckyReloaded's panel is broken, the user has no way into the loader. The usual case is a
Steam update after which the panel never shows. The core keeps running and `/auth/token` keeps answering, so
neither the installer, the updater's watcher nor safe mode notices anything. (In Game Mode the core then shows a message and
looks for a newer version: [steam.md](steam.md), "When the panel does not work".)
The rescue page is a plain web page served by the core. The user opens it in Desktop Mode from a desktop shortcut,
"DeckyReloaded – rescue", which works offline.
The code is `crates/drl-core/src/rescue.rs` and `dist/decky-reloaded.sh`.

## What it does

| Action | How | Loader restart |
|---|---|---|
| Turn one plugin off or on | the same code as `utilities/disable_plugin` / `enable_plugin` (`manager.rs`), which also lets safe mode go for that plugin | no |
| Turn all off, turn all on | the same, for each plugin; "all on" turns on every plugin that is off | no |
| Uninstall one plugin, after asking | `utilities/uninstall_plugin`; its settings, data and logs stay | no |
| Put a plugin back one version, after asking | `drl/go_back`, for the plugins that have a kept version | no |
| Safe mode on, off | on: `enter_safe_mode("user")`; off: `leave_safe_mode(None)` | no |
| Check for updates | `updater/check_for_updates`, as in the settings | no |
| Update to the newer version the last check found | `updater/do_update`: the usual update with its signature, trial and going back | yes |
| Switch to the version kept before | `decky-reloaded.sh rollback`, run by the core outside its own service (below) | yes |
| Go back to Decky Loader | `decky-reloaded.sh uninstall`, run the same way | DRL stops, Decky Loader starts |
| Save a problem report | `report::save` (the full report) with a text the core writes itself | no |

It does not:

- Install or update plugins. That needs the install window and the panel, which knows what has an update.
- Show logs. The report is the log.
- Reload or repair Steam. In Desktop Mode, going back to Game Mode starts Steam again, and that loads the panel anew.
- Answer from another device: like every route, it answers only to trusted local users.
- Use JavaScript.
- Work while the core is not running. The shortcut then falls back to the installer's menu in the terminal (below).

## URL and routes

`http://127.0.0.1:1337/rescue`. The address is used rather than `localhost`, so a system that resolves `localhost`
to `::1` first still reaches the port.

| Route | What |
|---|---|
| `GET /rescue` | the page. `?done=<code>` or `?failed=<code>` shows a result line. The codes come from a fixed list; the URL carries no plugin names and no secret |
| `GET /rescue/style.css` | the style sheet, built into the program |
| `POST /rescue` | an action: form fields `do` (`off`, `on`, `all_off`, `all_on`, `safe_on`, `safe_off`, `check`, `update`, `rollback`, `decky`, `report`), `plugin` for `off`/`on`, `sure=1` for `rollback`/`decky`, `remove=1` with it when Decky Loader is not installed: the next page then speaks of removing |
| any other method | `404` without `Access-Control-*`, the same answer as a preflight for a path Decky does not have |

- A `POST` answers `303 See Other` to `/rescue?done=…` or `/rescue?failed=…`. Reloading the page then does not repeat
  the action.
- `rollback`, `decky` and `update` first check whether a version is being changed (`?failed=busy`), `rollback` also whether one
  is kept (`none`). So a refusal is shown at once and never depends on reading the journal. An old `~/homebrew-reloaded` is no
  reason to refuse: the script renames it.
- `check` and `update` show the reason when they fail (`?failed=update`); it is kept in the core, not in the URL.
  The core's reasons are English, so the page puts them in brackets after its own text; GitHub's limit on requests has a text
  of its own. `update` answers with the "switching" page below and does not ask first.
- Without `sure=1` `rollback` and `decky` answer with a confirmation page. That page holds the same form with `sure=1` and says what will
  happen.
- With `sure=1` they answer with a "switching" page and start the action 1 s later, so the reply is sent before the
  service stops. For a rollback the page reloads `/rescue` after 20 s (`<meta http-equiv="refresh">`) and says to
  reload it by hand after about two minutes if it does not come back: a version that does not start takes up to 90 s
  before the one before is back, and the browser's error page does not reload itself.
- `/rescue` is a path of DRL only. The contract test does not ask for it, and every other path is answered as before.

Where in the code: `rescue.rs`. In `lib.rs::answer` it comes after the `Host` and trusted-peer checks and before
`files::answer`. The page is built in Rust with `format!`. Every text, from the locale files or from `plugin.json`,
goes through one `escape()` for `& < > " '`.

## Security

Who may already ask the loader for anything does not change ([../security.md](../security.md)). The peer check in
`peer.rs` lets in only root, the loader's own user and the Steam user. The Steam user's processes are already
root-equivalent, because they can read `/auth/token`. So the page has to keep out only web pages that the user opens
in the same browser.

| Threat | Protection |
|---|---|
| Another user or a service on the device | the peer check, as for every route |
| The network | the server listens on `127.0.0.1`; with `SERVER_HOST` changed, the peer check still refuses other devices |
| DNS rebinding (a site whose name points at `127.0.0.1`) | `/rescue` needs `Host` to be exactly `127.0.0.1:<port>` or `localhost:<port>`, stricter than `is_local` |
| CSRF: a site sends a form or a `fetch` to `/rescue` | a `POST` needs `Origin` to be exactly `http://127.0.0.1:<port>` or `http://localhost:<port>`. A missing `Origin`, `null`, or any other value is refused with 403. `Sec-Fetch-Site`, when the browser sends it, must be `same-origin`. The body must be `application/x-www-form-urlencoded`, at most 4 KiB |
| A site reads the page | `/rescue` never sends CORS headers, and every method but `GET` and `POST` answers 404, so other origins cannot read it |
| Clickjacking (the page in a frame) | `Content-Security-Policy: default-src 'none'; style-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'`, plus `X-Frame-Options: DENY` |
| Leaks | `Referrer-Policy: same-origin`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`; nothing secret in any URL |
| A plugin name that holds HTML | escaped; the CSP also forbids every script |
| A document from a plugin's `assets` or `data` (same origin), also reached as `dist/assets/…` | `files.rs` sends those with `Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`: a document opened from there gets an origin of its own, so its posts carry `Origin: null` and are refused |
| Another program on port 1337 while the core is down | the shortcut opens the page only when root listens on the port and the service runs (below) |
| `Accept-Language` | only matched against the 25 language codes built into the program; the header never becomes a path |

**Referrer policy.** Not `no-referrer`: under it a browser sends a form post that is not a CORS request with
`Origin: null` (the Fetch standard's "append a request `Origin` header"), so the page's own buttons would be refused.
`same-origin` keeps the real origin for the page's own posts, and the page has no links to other sites anyway.

**Why there is no secret.** A per-session secret would defend only against web pages, and the checks above already
do that. The browsers users install on SteamOS (Firefox and Chrome, as Flatpaks from Discover; SteamOS ships none)
send `Origin` on a `POST`. A secret would also bring problems of its own:

- in the URL it would leak into the browser's history and the session restore;
- in a file it would have to be readable by `deck`, whose programs can already get the token;
- reading it from `/auth/token` would make the page depend on the plugins having started, which is often exactly
  what fails.

**Known limit.** A page served from the same origin that runs scripts passes the `Origin` check. Since `assets` and
`data` are sandboxed (`assets` also when asked for as `dist/assets/…`), that leaves the rest of the plugins' `dist`
folders and the panel's own files, which come from installed plugins and from the loader. Plugins are trusted by being installed (security.md), so this adds no new trust.

**Root-only actions.** The core runs as root, so the browser (as `deck`) never needs root. Rollback and going back to
Decky Loader stop the service itself, so they cannot run inside it: systemd would end them with it. The core starts them
as their own transient unit:

```
systemd-run --unit=decky-reloaded-rescue --setenv=DRL_INSTALLER_UPDATED=1 --setenv=SUDO_USER=<user> \
    /bin/bash /var/lib/decky-reloaded/app/decky-reloaded.sh rollback|uninstall
```

- `<user>` is the user the core already runs plugins as (`host_user.rs`).
- The script comes from the version in use: every release package has `decky-reloaded.sh` (`scripts/pack.sh`). The
  packed copy keeps `INSTALLER_RELEASE`, so when the user runs its menu, an online update still uses the newest signed
  installer. `DRL_INSTALLER_UPDATED=1` keeps the root actions started by the page offline, and `rollback` never
  replaces itself at all.
- Output goes to the journal under `decky-reloaded-rescue`. The unit is not collected when it fails, so the page can
  say "the last switch did not finish"; the core resets it before starting the next one.
- Without systemd (`Place::from_env` is `None`), the version switch is not offered and "Go back to Decky Loader" is
  shown greyed, both with the reason.

## Keeping the version before

- **Before the link changes**, by an update, `install` or `rollback`, `/var/lib/decky-reloaded/previous` is written with the name
  of the slot in use, which did run, and `trial` marks the new version as not proven. So a device that is turned off in the
  middle can still switch back offline.
- **After a version is confirmed working**, `trial` goes, the other slot (`app-a` or `app-b`) and the Python it names are kept, and
  `previous` names that slot, **only when that slot has
  `decky-reloaded.sh`**. "Confirmed working" means the updater's watcher saw ten answers in a row, or the installer's
  `healthy` passed.
- **When a version fails** (`put_back`, `back_to_previous`), the failed slot is removed and `previous` too, also after a first
  install. Only a version that ran is offered. A `rollback` that fails before it switches, for example on a full disk, leaves the kept
  version.
- **A new update or install removes `previous` only right before it unpacks.** A download that fails, a wrong
  signature or too little room leave the kept version as it was. The new version is then unpacked into the kept slot
  (`unpack` empties it), and every Python but the one in use and the new one's is removed before the new Python is
  unpacked, so `/opt` never holds three. Kept for good: one `app` slot (11 MB on `/var`, which has about 126 MiB free
  on SteamOS) and, when its Python differs, one Python on `/opt` (72 to 87 MB). `enough_room` is unchanged.
- **`Place::on_trial`** means that the file `trial` is there and younger than 10 minutes. Starts during a trial do not count for
  safe mode; when the trial was cut off, they count again after that time.
- **The version in use is never offered**, also when `previous` names it because the device was turned off right before the link
  changed.
- **The version kept** is read from `<slot>/backend/decky_loader-*.dist-info/METADATA` (`packed_version`); the page
  shows it.

**Only a version with the script is kept.** One without `decky-reloaded.sh` is from before the rescue page: its core has no
`/rescue` and does not know `previous`.

**One change of the slots at a time.** Everything that changes the slots holds `flock` on
`/var/lib/decky-reloaded/.slots.lock`:

- the core's update, from before it unpacks until it has started its watcher (`Place::lock_slots`);
- the watcher, from the moment the old core has stopped until it has confirmed the new version or put the old one
  back;
- the installer's `install`, `rollback` and `uninstall` (`slot_lock`), which also refuse while the
  `decky-reloaded-update` unit is active: that covers the moment between the old core stopping and the watcher
  taking the lock.

The rescue page also refuses `rollback`, `decky` and `update` while `State.updating` is true, the lock is held or the watcher
runs, and says so at once.

**`decky-reloaded.sh rollback`** is a command that runs as root and works offline:

1. It refuses when there is no `previous`, its slot, its script or its Python is missing, the lock is held or
   `decky-reloaded-update` is active. Nothing is changed.
2. It stops the service, saves the unit as `.prev` (whole or not at all), writes `previous` and `trial`, switches the `app` link
   (`use_slot`), writes the unit from the kept slot (`write_unit`), runs `daemon-reload` and starts the service. When the unit has
   `Environment=KEEP_SYSTEMD_SERVICE=1`, the user's own unit is left as it is, as the core's updates do.
3. If `healthy` passes, the slot it left becomes `previous` (it has the script, since it ran it). A second rollback
   then goes forward again; the page says "Switch to version X", not "back".
4. If `healthy` fails, it puts the version before back (`back_to_previous`), drops the slot that failed, and writes
   `.update-failed` with that version. The panel tells about it at its next start (`drl/failed_update`), and the page
   shows it in its status. When the version before does not start either, it goes back to Decky Loader, as `install` does.

While DeckyReloaded is not the loader in use, because going back to Decky Loader did not finish or Decky Loader was installed over it, `rollback` turns the version
that was in use on again.

The installer's window and menu offer "Switch to version X" when there is a kept version.
After a rollback, the updater still finds the newer version, as a notice only. It is never installed by itself, also not when the
panel does not work with this Steam ([steam.md](steam.md), "When the panel does not work"): `rollback` notes the version it
leaves in `.tried-for-steam`.

## Going back to Decky Loader

This is `uninstall` exactly as from the terminal: Decky's folder and service come back, and DRL's folder is parked as
`~/homebrew-reloaded`. The confirmation page says:

- DRL's plugins and settings wait in `~/homebrew-reloaded`;
- why Decky Loader could not start again, when `decky-reloaded.sh state` says so (`can_go_back`, `why_not`): the script's
  own English sentence, for example for a lost service file. When Decky Loader is not installed at all, the page
  speaks of removing DeckyReloaded, not of going back: going on leaves no loader, and Decky Loader can be installed again
  from decky.xyz.

When `state` fails or takes longer than 10 s, the page only looks whether `~/homebrew-decky/services/PluginLoader` exists.
Going on is possible in every case.

The page cannot show the result: the core is gone by then. The switching page says so, and also that the shortcut is
removed.

## While Steam is running

- Plugins off or on, and safe mode, act at once on the backends. Plugin frontends already inside Steam's page stay
  until Steam's page loads again. In Desktop Mode, returning to Game Mode starts Steam afresh. When the panel works, it
  also gets the usual `loader/disable_plugin` and `drl/safe_mode` events. The page says so in its first lines.
- Rollback and going back to Decky Loader restart the loader. The new loader puts its panel into Steam as after any
  restart.
- Safe mode with the reason `user` has its own text in the panel (`SafeMode.user`).
- Until the core has started all its plugins (`ready`), the page says the plugins are still starting and offers
  neither the plugin switches nor safe mode: safe mode would hold back only the plugins started so far. It still
  offers the version switch, going back to Decky Loader and the report.

## How it looks

- One HTML page and one style sheet, both built into `drl-core` with `include_str!`. No framework and no script.
- The look of the installer's window ([installer-window.md](installer-window.md)): the same colours, the logo and a bar at the
  side. The plugin tiles, the switches and the white ring around the button in use are those of Game Mode. Always dark, as both are.
- Buttons are at least 48px high. Every action is a native `<form method="post">` with a `<button>`, so Tab and Enter,
  touch and the on-screen keyboard all work as usual. A plugin's switch is such a button with `role="switch"`, drawn by the style
  sheet; its text ("Turn off") is there for screen readers, for a browser without the style sheet and for high-contrast colours.
- The pictures are `<svg>` in the page itself: the security policy lets the page load no picture.
- `lang` is the page language, with `dir="rtl"` for Arabic.
- The bar at the side has what concerns DeckyReloaded itself, and stays in place while the plugins scroll. In a window
  narrower than 52rem it stands below the rest, so that the result of an action is on top:
  1. the version, and whether the panel started in Steam, did not start, or is not there now (`steam.rs`, the same as the full
     report);
  2. "Update to X" when the last check found one, "Check for updates", "Switch to version X", "Go back to Decky Loader",
     "Save a problem report", and why something of this is not possible.
- The page, from top to bottom:
  1. the result of the last action, with the file of a saved report;
  2. safe mode, why, and the plugin that was loading then, another program that uses Steam's port, a version that did not start,
     and a last switch that did not finish;
  3. "Turn all off", "Turn all on", "Turn on/off safe mode", then a tile for each plugin with its name, version and switch.

## Translations

The texts are in the `Rescue` section of `backend/decky_loader/locales/<lang>.json`, the panel's files, and the
safe-mode texts in `SafeMode`.

- The core takes the language from the browser's `Accept-Language`: the first tag that matches one of the 25 built-in
  codes, by the whole tag or by its language (`pl` → `pl-PL`, `pt` → `pt-BR`). It reads that file from the folder of
  the version in use, at request time. A missing file or key falls back to English, which is built into the program
  from `en-US.json`, so the page still has text when the files are broken.
- The `{{name}}` fields are filled by plain replacement. The page avoids counts, so it needs no plural forms.
- `frontend/tests/locales.test.ts` requires every key in all languages.

## The desktop shortcuts

`dist/decky-reloaded-rescue.desktop`, in every release package. Two places, both outside `~/homebrew`, so the folder
swap between the two loaders leaves it alone:

- `~/.local/share/applications/decky-reloaded-rescue.desktop`, for the application menu and search;
- the desktop folder (`xdg-user-dir DESKTOP` in the installer, `XDG_DESKTOP_DIR` from `~/.config/user-dirs.dirs` in
  the core, else `~/Desktop`), only when that folder exists.

```
#!/usr/bin/env xdg-open
[Desktop Entry]
Name=DeckyReloaded – rescue
Exec=bash -c '… decky-reloaded.sh rescue'
Terminal=true
…
```

`dist/io.github.deckyreloaded.installer.desktop`, "DeckyReloaded", opens the installer's window
([installer-window.md](installer-window.md)) and is in the application menu only.

- Both look for the script in `/var/lib/decky-reloaded/app`, `app-a` and `app-b`, then in `/home/.decky-reloaded`, and take
  the first that is whole; "DeckyReloaded" passes over 0.1.0, which has no window. So updates and rollbacks keep them working without touching them, and so does a version
  that is damaged. The copy in `/home` is the one of the last install by hand; it is only used when no other is left. With
  none, the shortcut says how to download the installer.
- **The installer** writes them on every `install`, before it starts the loader, as the user, mode 0755, when the version has the
  script and the shortcut. A deleted shortcut comes back with the next install by hand.
- **The core** writes each of them once at start, for loaders updated by the panel, which never ran the installer: as root
  with each folder opened without following links and the files given to the user (`backup::write_new`), then it
  writes `.shortcut-written` (rescue) or `.window-shortcut-written` in `/var/lib/decky-reloaded`. A shortcut the user
  deletes later stays deleted.
- `uninstall` removes them, also with `--keep-files` (a failed install), because DRL is no longer the loader then.

**`decky-reloaded.sh rescue`** needs no root:

1. It looks for a browser. The default one for `http` (`xdg-settings get default-web-browser`, else `xdg-mime query
   default x-scheme-handler/http`) counts only when its `.desktop` file is found where `xdg-open` looks, and the
   `Exec` of its `[Desktop Entry]` neither calls `xdg-open` nor names `appstream:`. SteamOS sets
   `org.mozilla.firefox.desktop` from `steamdeck-kde-presets` as the default: it is "Install Firefox" and only opens
   Discover. Its name is translated and the package is one of many that could ship such an entry; handing the link on
   to `xdg-open` or to the software center is what no browser does. Else the first installed Flatpak
   (`flatpak list --app`) whose exported `.desktop` file is in the category `WebBrowser`, run as
   `flatpak run <id> <url>`; else `firefox`, `chromium`, `google-chrome-stable`, `brave`, `vivaldi-stable` or
   `microsoft-edge-stable` on `PATH`. With none it says to install Firefox or Chrome from Discover, and goes on with
   the menu: `xdg-open` with no browser may open a dialog or do nothing instead of failing.
2. It opens the page only when the loader itself answers: `systemctl is-active decky-reloaded`, a listening socket on
   `127.0.0.1:<port>` owned by uid 0 in `/proc/net/tcp`, and `curl` gets `/rescue`. While the core is down, another
   user's program could take port 1337 and show a page of its own.
3. Then `setsid -f` with the browser found and `http://127.0.0.1:1337/rescue`: the browser runs in a session of its
   own and stays when the terminal closes. A Flatpak browser shares the network and runs as the user, so the peer
   check lets it in.
4. Otherwise it says why and runs the menu, which asks for sudo as it does today and offers update, back to Decky
   Loader, report and "Switch to version X". Rollback and going back to Decky Loader work offline from there too. The
   terminal then waits for Enter before it closes.

## Tests

- **Rust, `tests/server.rs`** (`the_rescue_page_only_for_its_own_forms`): the security headers, `Referrer-Policy:
  same-origin`, no CORS; `Host` other than the two exact ones refused; `OPTIONS`, `PUT`, `HEAD` answer 404 without
  `Access-Control-*`; a `POST` without `Origin`, with `null`, another origin or port, `Sec-Fetch-Site: cross-site` or
  another content type is refused; a body over 4 KiB is refused; no systemd refuses switching.
- **Rust, `tests/plugins.rs`** (`the_rescue_page_turns_plugins_off_and_on`): off, on, all off, all on, safe mode on
  (`{"reason": "user"}`) and off, the report (`Safe mode: off`), a plugin named `<b>` escaped, Polish from `Accept-Language` with English
  for a missing key, and a path in `Accept-Language` ignored.
- **Rust, `tests/updates.rs`**: a version that can switch back is kept as `previous` and `on_trial` is false; a failed
  download leaves it; the next update replaces it; a version without the script is not kept; a failed version is never
  kept; the page's rollback is refused without a kept version or while the lock is held, asks first, and starts the
  unit with the arguments above, as does going back to Decky Loader; the reason the script's `state` gives is on the
  confirmation page; the page's check and update, and the reason when they fail.
- **Rust, `rescue.rs`**: language choice, `Host` and `Origin`, form parsing and escaping, the desktop folder staying
  in the home folder, each shortcut written once, the time without `date`.
- **Installer, `tests/installer/test_installer.py`**: two installs keep the first as `previous`; a broken download
  keeps it; a version without the script is not kept after the next; `rollback` switches and keeps the other, and back
  again; a `rollback` whose version does not start goes back, drops it and writes `.update-failed`; `rollback` without
  a kept version, while the lock is held or while `decky-reloaded-update` is active changes nothing (also `install` and
  `uninstall`); `install` and `rollback` leave a unit with `KEEP_SYSTEMD_SERVICE=1`; `install` writes the shortcuts (the desktop
  one only with a Desktop folder), mode 0755, and `uninstall` removes them; `rescue` opens the page only when root
  owns the port and the service runs, and with a browser, else the menu; with SteamOS' "Install Firefox" as the
  default it takes an installed Flatpak browser (not another Flatpak app), else one on `PATH`, else the menu; the menu offers the kept version.
- **Installer, `tests/installer/test_switching.py`**: the shortcuts find a whole copy with `app` broken, else say what to do.
- **Frontend**: the locales test covers the new keys.
- **Contract**: `compat.sh` stays `IDENTICAL`. `/rescue` is a path of DRL only; the sandbox headers on `assets` and
  `data` are not among the headers the contract compares.
- **On the Legion, in Desktop Mode**: press a real button in Firefox and in a Chromium-based browser; turn a harmless
  plugin (Brightness Bar) off and on; safe mode on and off; save a report; switch version with the network off; go back
  to Decky Loader and install again; open the shortcut from the desktop. Magic Black is restored after every loader
  restart.
