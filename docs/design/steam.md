# Files, authorization and Steam's window in the core

Step 6 of [plugin-host.md](plugin-host.md).
Status: piece a (`files.rs`) is done; b and c are design, not in the code yet.

| Piece | What | Needs |
|---|---|---|
| a. files | `GET /frontend`, `/static`, `/locales`, `/plugins/<name>/dist`, `assets`, `data`, `frontend_bundle` | list of plugins, token |
| b. Steam's window (CDP) | putting the panel into Steam and again after Steam reloads, stopping after repeated crashes of Steam's window, `execute_in_tab`, `inject_css_into_tab`, `remove_css_from_tab`, `get_tab_id`, `instrumentation/resolve_scope`, React DevTools | a |
| c. the panel's connection | `/auth/token` and `/ws` end in the core; the backend gets only the calls it still has to answer | a, b |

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
- `/auth/token` stays in the backend until piece c: it answers only once all plugins are loaded, and the installer and
  the updater wait for that.

The contract test compares 45 requests with unmodified Decky. On a Legion Go 2 a file takes 0.42 ms instead of 0.60 ms.
