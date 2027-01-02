# Known differences from Decky Loader

DeckyReloaded runs Decky Loader plugins without changes. Two tests compare it with the
newest stable Decky Loader, unchanged:

- the **contract test** (`tests/compat`, small plugins made for it), on every change;
- the **full compatibility test**: every plugin of the plugin lists, sandboxed, run the same way on both loaders
  ([how it works and every run](../design/full-compat-test.md)), before 1.0.0-pre.1 and before every stable release.

Any difference that is not listed here is a bug in DeckyReloaded. If a plugin works on Decky Loader and not here, please
open an [issue](https://github.com/DeckyReloaded/decky-reloaded/issues).

## Found by the full compatibility test

In the last run part A (1218 plugins, as the user) ends with 13 plugins that differ, part B (421 plugins, with root) with three;
the table also has those of earlier runs. All but
Cornerman and Launch Curtain work on DeckyReloaded at least as well as on Decky Loader. The list the
test accepts is [known-differences.json](../../tests/compat/known-differences.json).

| Plugin | Part | What is different | Why |
|---|---|---|---|
| SteamU | A | On Decky Loader its files stay behind after an uninstall; on DeckyReloaded they are removed | SteamU ends its own process 1.5 s after the request to stop. On Decky Loader that is before its `_unload` and `_uninstall` run; DeckyReloaded runs both |
| Legion Go 2 Controller | A, B, earlier runs | Its clean-up when it stops runs to the end on DeckyReloaded only | Its `_unload` starts a clean-up program that runs for some seconds; Decky Loader kills the plugin before `_unload` gets that far |
| AI Deck, Deck Localize, DeckFAQs, Decky Easytier, Decky Trailers, DeckyDiscordIntegration, Jelly Tunes, Roku Remote, SpeedHack, SpoofDPI Armada, Wake on Controller | A (AI Deck, Decky Easytier and SpoofDPI Armada also B) | DeckyReloaded loads them right after the install; Decky Loader reports "Could not download remote binaries" and loads them only later | These plugins have no `package.json`, and Decky Loader treats a missing `package.json` as a failed download of extra files |
| Any plugin, by chance; seen with Ally Companion, Ally DSP and Xbox 360 Blades | A, B, some runs | Decky Loader logs an error, DeckyReloaded does not | Decky Loader reports the empty line at the end of what a plugin's process sends as an error |
| Screen Recorder | A | Decky Loader logs a `BrokenPipeError`, DeckyReloaded does not | Decky Loader closes its end of the socket while the plugin still sends |
| DeckShare | A, since 2026-12-27 | After a reload its server runs again only on DeckyReloaded | Decky Loader leaves the old server running, so the new one finds its port taken and ends; DeckyReloaded ends the old one first |
| Launch Curtain (made for Windows only) | A | It fails on DeckyReloaded | It looks for the `data` folder by going up from `__file__` and refuses the link there |
| Cornerman 0.1.2 | A | Its daemon does not start on DeckyReloaded | It takes its own folder out of `sys.path` by a path that is not resolved, so its `http` package hides Python's |

## Differences on purpose

These are left out of the comparison because DeckyReloaded does them differently by design:

- **A backend that crashes is started again.** Decky Loader leaves it stopped, and calls from the plugin's panel never
  get an answer. DeckyReloaded starts it again (after 2 s, 10 s, 30 s; a fourth crash within 10 minutes stops it), and
  calls in the meantime get an error.
- **Plugins stop cleanly.** When the loader stops, Decky Loader kills many plugins before their `_unload` ends (590 of
  1218 in part A). DeckyReloaded waits for them.
- **Programs a plugin leaves running are ended** (SIGTERM) when it is turned off, uninstalled, reloaded, updated or
  crashes; Decky Loader leaves them running. A program with a session of its own (`start_new_session=True`) stays, and
  so does every program when only the loader restarts ([design](../design/plugin-host.md#programs-a-plugin-leaves-running)).
- **Plugins, and the programs they start, run without the kernel's huge pages**, which saves memory. A program that works
  on a lot of memory can be slower. This includes Steam, and the games started from it, when a plugin itself starts Steam
  again as its own program, until Steam is next started another way.
- **A plugin that cannot be installed leaves nothing behind.** Decky Loader keeps its files and says nothing;
  DeckyReloaded removes them and says why. This also covers plugins whose extra downloads fail while they install.
- **Messages a backend sends in its first 2 seconds reach the panel.** Decky Loader loses them.
- **A plugin turned off stays off**, after an update or a reinstall as well, and is reported as off at once. Decky
  Loader turns it on again after an update, and reports a plugin turned off while it runs as on until it restarts.
- **Plugin files are in `/home/.decky-reloaded/plugins`**, a folder only root can change, so another program running
  as the user cannot swap a plugin's code. `~/homebrew/plugins` leads there and every `DECKY_*` path stays the same, but
  a backend without root cannot write into its own plugin folder, and `__file__`, with every path made from it, is in
  `/home/.decky-reloaded/plugins`, except in `main.py` of such a backend, which sees `~/homebrew/plugins` as on Decky
  Loader. Elsewhere, going up from it does not lead to `~/homebrew`, `DECKY_HOME` does
  ([for plugin authors](../for-plugin-authors.md)). Of 1218 plugins tested, one for SteamOS is hurt by this: the daemon of
  Cornerman 0.1.2 does not start.
- **A plugin without root has none of root's groups.** Decky Loader leaves it the groups of its own process.
- **`DECKY_VERSION` is the version of Decky Loader** that DeckyReloaded is compared with, not DeckyReloaded's own: plugins
  compare it with the Decky they need. `current` in the answer of `updater/get_version_info` is the same version; the
  releases in that answer are DeckyReloaded's.
- **A failed call to a backend tells the panel why.** The JavaScript error has the text of the Python exception in
  `message`; on Decky Loader `message` is empty and the text is only in `stack`. The Python traceback is in the plugin's log
  and in the journal; Decky Loader logs nothing. A result that JSON cannot hold (`NaN`, a `set`, a broken file name) is such an
  error too; on Decky Loader that call never ends.
- **Requests name DeckyReloaded.** `fetchNoCors`, `http_request` and `helpers.user_agent` send
  `DeckyReloaded/<version> (…)` as `User-Agent` instead of `Decky/<version> (…)`, unless the plugin sets its own.
- **A long answer through `fetchNoCors` is not cut off.** Decky Loader ends every request after 5 minutes; DeckyReloaded ends
  it only when the server sends nothing for 5 minutes.
- **The file picker** opens the home folder when a plugin gives no start folder, and the file's folder when it gives a file;
  Decky Loader does neither.
- **Plugin files have limits**: a download of at most 4 GiB, and a ZIP that unpacks to at most 4 GiB and 100,000 files.
- **A plugin from a plain `http://` address** on another device is installed only when its SHA-256 is given.
- **Parts of the loader itself are gone from the modules `helpers` and `localplatform`**, which plugins can import: in
  `helpers` the web server's middleware, the inject script and the names of the SSH and debugger services; in
  `localplatform` `chmod`, `service_restart`, `restart_webhelper`, `close_cef_socket`, the server's settings
  (`get_server_port` and the like) and the code for Windows and macOS. The rest answers as in Decky Loader.
- **Calls that need Steam's tabs end.** Decky Loader waits for ever. DeckyReloaded waits for Steam's browser at most
  30 s, for a connection to a tab at most 10 s and for a tab's answer at most 30 s (not for a script whose promise the
  caller waits for); then `execute_in_tab` answers `success: false` with the reason and the other calls fail with
  `SteamError`. `execute_in_tab` in a tab that does not exist answers the same way at once
  ([design](../design/steam.md)).
- **A frozen Steam window is restarted.** When the panel's window does not answer for 60 s, DeckyReloaded restarts it
  and counts a crash. On Decky Loader Steam stays frozen.
- **A plugin's `assets` and `data` are sent sandboxed**: `/plugins/<name>/assets/…` (also as `dist/assets/…`) and
  `/plugins/<name>/data/…` come with `Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`. An HTML
  page from there runs without scripts and in an origin of its own, and a file whose type is not known from its name is
  not run as a script. Steam's own imports of scripts and styles are not affected
  ([design](../design/rescue.md)).
- **Files never leave the folder a URL names.** Decky Loader answers paths such as `/plugins/<name>/data//etc/shadow`.
- **The rescue page**, `/rescue` and `/rescue/style.css`, exists only on DeckyReloaded
  ([design](../design/rescue.md)).
- **Private Network Access preflights get an answer.** Where a preflight from Steam's window is allowed, DeckyReloaded
  also answers `Access-Control-Allow-Private-Network: true`; Decky Loader never does.

## What the tests do not cover

Plugin functions that need the network, a game, SteamOS services or hardware are only started, not used. Panels are
opened only for a sample of plugins on a device. The full test runs on x86_64; ARM64 is checked on a device, not with
every plugin. The full list is in [the design of the test](../design/full-compat-test.md#what-it-does-not-prove).
