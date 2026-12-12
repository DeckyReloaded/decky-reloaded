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
