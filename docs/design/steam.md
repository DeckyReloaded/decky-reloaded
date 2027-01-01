# Files, authorization and Steam's window in the core

The core serves the panel's and the plugins' files, ends the panel's connection and puts the panel into Steam's window over
CDP: `files.rs`, `steam.rs`, `ws.rs`.

## The panel's connection

- A newer panel takes the place of the one before, whose connection is closed, as in Decky.
- `/auth/token` answers only once all plugins are started; until then 502. The installer and
  the updater take it as the sign that the loader is ready.

## Steam's window

- The panel goes in after the plugins are loaded, as in Decky. A panel left by the
  loader before makes Steam's window restart first.
- Steam's window closing within 60 s of the last time counts as a crash in a row, longer while the panel loads many plugins one by one.
  After the third the plugins are held back
  ([plugin-host.md](plugin-host.md), "Safe mode"); after the fourth Steam gets the fallback script, and then the loader
  stops itself.
- Every 5 s the core asks the window for an answer. Without one for 60 s the window hangs, for example because of a plugin in an
  endless loop: the core restarts it, and it counts as a crash that began when the window stopped answering. Time asleep does not
  count. In Decky Steam stays frozen, again after every start.
- One connection to the panel's tab stays open, for its events and for `resolve_scope`. Everything else opens its own.
- `resolve_scope` fails while that connection is missing, as in Decky. Different from Decky: it asks only for own properties
  and lets go of the objects it was given (`Runtime.releaseObjectGroup`), which in Decky stay in Steam until the tab reloads,
  a few for every module the panel looks into (62 on the beta of 2026-12; no difference in time or memory could be
  measured). The contract test leaves these two out of the comparison.
- Different from Decky: `execute_in_tab` in a tab that does not exist answers `success: false` with the reason. Decky
  tries to send the exception itself, so there the call never ends. The name of other errors is `SteamError`.

- Different from Decky: a call that needs Steam's tabs waits for Steam's browser at most 30 s (Decky waits for ever),
  connecting to a tab at most 10 s, and a question to a tab at most 30 s, except a script whose promise the caller waits
  for (`execute_in_tab` with `run_async`). Then `execute_in_tab` answers `success: false` with the reason and the others
  fail with `SteamError`, as for a missing tab. The contract test has no case where Steam does not answer, so nothing
  recorded changes.
- Steam's window may send `Access-Control-Request-Private-Network: true` in a preflight (Chromium's Private Network
  Access, for a page that reaches this device). The core answers `Access-Control-Allow-Private-Network: true` only where
  it already allows the preflight: Steam's origin and the paths of Decky's. Decky never sends it; the contract test does
  not ask for it. The `Host` check against DNS rebinding is unchanged.

### What the core looks for

`crates/drl-core/src/steam.json`, built into the program:

| Key | What |
|---|---|
| `format` | 1 |
| `cdp_port` | where Steam's browser answers on `localhost` (8080, opened by `.cef-enable-remote-debugging`) |
| `origin` | the origin of Steam's page, the only one that may read the loader's answers (`https://<host>`) |
| `panel_titles`, `panel_urls` | the panel's tab: one of the titles, and a URL containing one of these |

A file `steam.json` in the service's working folder (`/var/lib/decky-reloaded`) changes the keys it has, for a test or
a quick fix after a Steam update. It is read once at start, only when it belongs to the service's user and nobody else may
write it, and only when the result is valid; otherwise it is ignored with a line in the log. The core does not download
it: `lookups.json` of `DeckyReloaded/steam-watch` is only data for finding things in Steam's interface and is not signed,
while this file decides which page may read the token, so a change needs a release or a file put there by root.

### When the panel's tab is missing

Steam answering at `/json` without the panel's tab for 30 s is logged with the tabs it has, again at most every 10
minutes, and counted for the report. Then the core tries any tab on Steam's origin, those on the panel's usual pages
first, and takes the first where `typeof SteamClient === 'object'`. When the usual tab is back it is used again.
While Steam's browser does not answer at all, nothing is logged: Steam has not started yet. An answer that is not Steam's
for 30 s means that another program has the port: logged as often, and shown on the rescue page and in the report.

### The panel says it started

The core checks the answer to the script that puts the panel in, and logs when it throws or Steam does not answer. The
import in it runs later, up to 3 times when the file did not load (a network change breaks requests to the device itself
too), so the panel tells the core it started:

- The panel calls `drl/panel_ready` (one argument: whether it found Steam's Quick Access menu and router; the answer is `null`) over its usual `/ws` connection, once per load
  of Steam's page, once its own interface is set up (the menu entry is there), without waiting for the plugins. It
  ignores an error: a core before this one does not know the route. The fallback script does not call it.
- 60 s after putting the panel in without that call, the core logs `the panel did not start in Steam` with the reason
  it can tell: Steam did not ask for `/frontend/index.js` (the import was blocked or failed), or it did and the panel
  did not finish (the error is in Steam's console). A window that closes or reloads first is not checked.
- The full report from the settings has a line on Steam's window: whether the panel started, how often it was put
  in and did not start, how often Steam answered without the panel's tab, and the other tab it went into.

### When the panel does not work

A panel that did not start, or did not find the Quick Access menu or the router, is most often a Steam update that DeckyReloaded does not
know yet. The core keeps running, so it deals with it (`without_panel` in `steam.rs`):

1. It waits until the panel should have been there: 60 s since it was put in, Steam's own `App` says that its start is done,
   Game Mode, no lock screen, none of the panel's files read in the last 30 s, and no update or trial under way. All
   of that twice in a row, 5 s apart (`steam_state.js`). So a slow disk or a slow start is no alarm.
2. It looks for a newer version of the user's channel at once.
3. It shows one message in Steam's window: DeckyReloaded does not work with this Steam yet, the games are not affected, what
   happens next, and the rescue page. The message is plain DOM (`message.js`), because Steam's components and the panel are what may be
   broken; A, B or a touch closes it. Once per start of Steam and of the core.
4. When there is a newer version and no game runs, it installs it: the usual update with its signature, trial and going back
   ([installer.md](installer.md), "Going back by itself"). Only one attempt per version, noted in `.tried-for-steam` once it is
   unpacked and right before the switch to it. Without that note nothing is installed. A device turned off before that has not
   tried it.

What is not installed by itself, or only later:

- **A game started meanwhile.** After the download and again after unpacking the core asks Steam once more. When a game
  runs, or Steam is not as in point 1 any more, nothing is switched, the lock is given back and it is no attempt. The files are
  downloaded again after the game.
- **GitHub or a file of the release did not answer.** That is no attempt either. The core looks again after 5 minutes, then
  after twice as long each time, up to an hour; also after a game, when that much time has passed.
- **A version the user went back from**: with **Switch to version X** on the rescue page, `rollback`, `install --version`
  with an older one, or the older stable version in the settings. Each writes the version it leaves into `.tried-for-steam`.
- A version in `.update-failed`, and one whose files are wrong (signature, checksum, version).

- With automatic update checks turned off nothing goes online; only the message is shown.
- A Steam from before the module system (`webpackChunksteamui`) is too old for every version: the message says to update Steam,
  and nothing is looked for.
- Until a newer version is out, the check every 6 hours goes on, and what it finds is installed in the same way.
- A panel that starts late takes the message away. The watch ends with the window.
- Known limits: a Steam that no longer says whether a game runs counts as no game. A game that starts in the second between
  the last question and the restart is not noticed.

### lookups.json

Finding things in Steam's interface is the panel's work: the ways built into the loader, and after them the ways of
`lookups.json` from `DeckyReloaded/steam-watch` (`frontend/src/steam-lookups.ts`): data repairs a lookup that finds nothing
and cannot change one that works; a built-in way that finds the wrong thing needs a release. The panel downloads it in the
background with Steam's `fetch`, keeps it in Steam's `localStorage` (`drl.steamLookups`) and uses it from its next start;
a way that is not valid is dropped and the built-in ways always stay. `steam-watch` checks those ways, with
`needles.json`, against every stable and beta Steam and proposes new ones. The core neither reads nor checks it.

**A repair for a panel that does not work.** When the panel starts without Steam's Quick Access menu or router, it does
not wait for its next start: it downloads `lookups.json` at once, also when the copy it has is new, and looks for the
missing ones again, before it tells the core how it started. Steam is not restarted: a closed window would count as a
crash. A download gives up after 15 s. This repairs only what the loader finds with `findInSteam`; a panel that stops
earlier, in `@decky/ui`, still needs a release.

The contract test has a stand-in for Steam's browser (`tests/compat/steam.py`) and compares what it is asked, also after
a reload, a closed window and repeated crashes. React DevTools are checked only there, not on a device.

## Files

- The host says in its `hello` where the panel's files are (`files`): they are packed with it.
- Ranges, `ETag`, `Last-Modified`, `.gz` and `.br` next to a file, and the types by extension are those of aiohttp, with
  Python's own table, so a player of music or video sees no difference. An `If-Range` with another `ETag` gets the
  whole file; aiohttp ignores it.
- An unknown plugin gets status 500, as in Decky.
- **A request cannot leave the folder it names**: 404. In Decky
  `/plugins/<name>/data//etc/shadow`, and `..%2f` in `dist`, `assets` and `data`, give any file of the system, read by
  root, without the token. None of the published plugins uses this (checked in 1278). Links in a plugin's folder still
  work, also those that lead out of it, but there only to a file that everyone may read or that is the Steam user's own; any other
  gets 403.

The contract test compares 45 requests with unmodified Decky. On a Legion Go 2 a file takes 0.42 ms instead of 0.60 ms.
