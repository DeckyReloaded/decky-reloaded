# Files, authorization and Steam's window in the core

Step 6 of [plugin-host.md](plugin-host.md).
Status: done (`files.rs`, `steam.rs`, `ws.rs`).

| Piece | What | Needs |
|---|---|---|
| a. files | `GET /frontend`, `/static`, `/locales`, `/plugins/<name>/dist`, `assets`, `data`, `frontend_bundle` | list of plugins, token |
| b. Steam's window (CDP) | putting the panel into Steam and again after Steam reloads, stopping after repeated crashes of Steam's window, `execute_in_tab`, `inject_css_into_tab`, `remove_css_from_tab`, `get_tab_id`, `instrumentation/resolve_scope`, React DevTools | a |
| c. the panel's connection | `/auth/token` and `/ws` end in the core; the backend gets only the calls it still has to answer | a, b |

## The panel's connection

- The core checks the token and accepts `/ws` itself. It connects to the backend's `/ws` only when something has to go
  there: a call to a route that does not exist, or with arguments only Python can judge. The log names each such call
  (`call left to the backend`), which shows what step 7 still has to cover.
- When the backend installs plugins itself (a CPU without the HTTPS client) or keeps their list, the core connects to
  it at once, because then the backend has events for the panel.
- A newer panel takes the place of the one before, whose connection is closed, as in Decky.
- `/auth/token` answers only once all plugins are started and the backend listens; until then 502. The installer and
  the updater take it as the sign that the loader is ready.

## Steam's window

- The core's `hello` says `steam: true`, and the backend then leaves the window alone. Without it (no core, in the
  contract test) the backend does it as before.
- The panel goes in once the backend's port is open, so after the plugins are loaded, as in Decky. A panel left by the
  loader before makes Steam's window restart first.
- Steam's window closing within 60 s of the last time counts as a crash in a row: the fourth load in a row is the
  fallback script, and then the loader stops itself.
- One connection to the panel's tab stays open, for its events and for `resolve_scope`. Everything else opens its own.
- `resolve_scope` goes to the backend while that connection is missing; the backend has none either, so the call fails,
  as in Decky.
- Different from Decky: `execute_in_tab` in a tab that does not exist answers `success: false` with the reason. Decky
  tries to send the exception itself, so there the call never ends. The name of other errors is `SteamError`.

The contract test has a stand-in for Steam's browser (`tests/compat/steam.py`) and compares what it is asked, also after
a reload, a closed window and repeated crashes. React DevTools are checked only there, not on a device.

## Files

- The backend says in its `hello` where the panel's files are (`files`): PyInstaller unpacks them for each start. With
  step 7 they need another place.
- Ranges, `ETag`, `Last-Modified`, `.gz` and `.br` next to a file, and the types by extension are those of aiohttp, with
  Python's own table, so a player of music or video sees no difference. An `If-Range` with another `ETag` gets the
  whole file; aiohttp ignores it.
- The backend still answers an unknown plugin (status 500, as in Decky), `If-Match`, `If-Unmodified-Since`, and what
  needs the token and comes without it.
- **A request cannot leave the folder it names**, in the core and in the backend: 404. In Decky
  `/plugins/<name>/data//etc/shadow`, and `..%2f` in `dist`, `assets` and `data`, give any file of the system, read by
  root, without the token. None of the published plugins uses this (checked in 1278). Links in a plugin's folder still
  work, also those that lead out of it.

The contract test compares 45 requests with unmodified Decky. On a Legion Go 2 a file takes 0.42 ms instead of 0.60 ms.
