# Files, authorization and Steam's window in the core

Step 6 of [plugin-host.md](plugin-host.md).
Status: done (`files.rs`, `steam.rs`, `ws.rs`).

| Piece | What | Needs |
|---|---|---|
| a. files | `GET /frontend`, `/static`, `/locales`, `/plugins/<name>/dist`, `assets`, `data`, `frontend_bundle` | list of plugins, token |
| b. Steam's window (CDP) | putting the panel into Steam and again after Steam reloads, stopping after repeated crashes of Steam's window, `execute_in_tab`, `inject_css_into_tab`, `remove_css_from_tab`, `get_tab_id`, `instrumentation/resolve_scope`, React DevTools | a |
| c. the panel's connection | `/auth/token` and `/ws` end in the core | a, b |

## The panel's connection

- A newer panel takes the place of the one before, whose connection is closed, as in Decky.
- `/auth/token` answers only once all plugins are started; until then 502. The installer and
  the updater take it as the sign that the loader is ready.

## Steam's window

- The panel goes in after the plugins are loaded, as in Decky. A panel left by the
  loader before makes Steam's window restart first.
- Steam's window closing within 60 s of the last time counts as a crash in a row, longer while the panel loads many plugins one by one.
  After the third the plugins are held back
  ([plugin-host.md](plugin-host.md), "Safe mode"); the fourth load in a row is the fallback script, and then the loader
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
While Steam's browser does not answer at all, nothing is logged: Steam has not started yet.

### The panel says it started

The core checks the answer to the script that puts the panel in, and logs when it throws or Steam does not answer. The
import in it runs later, so the panel tells the core it started:

- The panel calls `drl/panel_ready` (no arguments, the answer is `null`) over its usual `/ws` connection, once per load
  of Steam's page, once its own interface is set up (the menu entry is there), without waiting for the plugins. It
  ignores an error: a core before this one does not know the route. The fallback script does not call it.
- 60 s after putting the panel in without that call, the core logs `the panel did not start in Steam` with the reason
  it can tell: Steam did not ask for `/frontend/index.js` (the import was blocked or failed), or it did and the panel
  did not finish (the error is in Steam's console). It is not a crash of Steam's window and changes nothing else.
  A window that closes or reloads first is not checked.
- The full report from the settings ends with a line on Steam's window: whether the panel started, how often it was put
  in and did not start, how often Steam answered without the panel's tab, and the other tab it went into.

### lookups.json

Finding things in Steam's interface is the panel's work: the ways built into the loader, and before them the ways of
`lookups.json` from `DeckyReloaded/steam-watch` (`frontend/src/steam-lookups.ts`). The panel downloads it in the
background with Steam's `fetch`, keeps it in Steam's `localStorage` (`drl.steamLookups`) and uses it from its next start;
a way that is not valid is dropped and the built-in ways always stay. `steam-watch` checks those ways, with
`needles.json`, against every stable and beta Steam and proposes new ones. The core neither reads nor checks it.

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
  work, also those that lead out of it, but not to a file that belongs to root and only root may read: 403.

The contract test compares 45 requests with unmodified Decky. On a Legion Go 2 a file takes 0.42 ms instead of 0.60 ms.
