# Known differences from Decky Loader

DeckyReloaded runs Decky Loader plugins without changes. Two tests compare it with unchanged Decky Loader:

- the **contract test** (`tests/compat`, six small plugins), on every change;
- the **full compatibility test**: every plugin of the plugin lists, sandboxed, run the same way on both loaders
  ([how it works and every run](../design/full-compat-test.md)), before 1.0.0-rc.1 and before every stable release.

Any difference that is not listed here is a bug in DeckyReloaded. If a plugin works on Decky Loader and not here, please
open an [issue](https://github.com/DeckyReloaded/decky-reloaded/issues).

## Found by the full compatibility test

Part A (1138 plugins, as the user) ends with 13 plugins that differ, part B (401 plugins, with root) with four, and in
some runs a fifth. Each of them works on DeckyReloaded at least as well as on Decky Loader.

| Plugin | Part | What is different | Why |
|---|---|---|---|
| SteamU | A | On Decky Loader its files stay behind after an uninstall; on DeckyReloaded they are removed | SteamU ends its own process 1.5 s after the request to stop. On Decky Loader that is before its `_unload` and `_uninstall` run; DeckyReloaded runs both |
| Legion Go 2 Controller | A, B | Its clean-up when it stops runs to the end on DeckyReloaded only | Its `_unload` starts a clean-up program that runs for some seconds; Decky Loader kills the plugin before `_unload` gets that far |
| AI Deck, Deck Localize, DeckFAQs, Decky Easytier, Decky Trailers, DeckyDiscordIntegration, Jelly Tunes, Roku Remote, SpeedHack, SpoofDPI Armada, Wake on Controller | A (AI Deck, Decky Easytier and SpoofDPI Armada also B) | DeckyReloaded loads them right after the install; Decky Loader reports "Could not download remote binaries" and loads them only later | These plugins have no `package.json`, and Decky Loader treats a missing `package.json` as a failed download of extra files |
| Ally Companion | B, some runs | Decky Loader logs an error, DeckyReloaded does not | Decky Loader reports the empty line at the end of what a plugin's process sends as an error |

## Differences on purpose

These are left out of the comparison because DeckyReloaded does them differently by design:

- **A backend that crashes is started again.** Decky Loader leaves it stopped, and calls from the plugin's panel never
  get an answer. DeckyReloaded starts it again (after 2 s, 10 s, 30 s; a fourth crash within 10 minutes stops it), and
  calls in the meantime get an error.
- **Plugins stop cleanly.** When the loader stops, Decky Loader kills many plugins before their `_unload` ends (171 of
  1138 in part A). DeckyReloaded waits for them.
- **A plugin that cannot be installed leaves nothing behind.** Decky Loader keeps its files and says nothing;
  DeckyReloaded removes them and says why. This also covers plugins whose extra downloads fail while they install.
- **Messages a backend sends in its first 2 seconds reach the panel.** Decky Loader loses them.
- **A plugin turned off stays off**, after an update or a reinstall as well, and is reported as off at once. Decky
  Loader turns it on again after an update, and reports a plugin turned off while it runs as on until it restarts.
- **Plugin files are in `/home/.decky-reloaded/plugins`**, a folder only root can change, so another program running
  as the user cannot swap a plugin's code. `~/homebrew/plugins` leads there and the paths plugins see stay the same, but
  a backend without root cannot write into its own plugin folder
  ([for plugin authors](../for-plugin-authors.md)).
- **`@decky/ui` follows the Steam client:** 4.16 on stable Steam, 5.x on beta Steam. A 5.x-only finder such as `findVar`
  gives an empty result on stable Steam instead of an error.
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
