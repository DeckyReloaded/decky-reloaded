# Plugin host and supervisor

How DeckyReloaded runs plugin backends, where it is going in stage 1, and the steps there. The contract plugins see
(docs/compat/CONTRACT.md §2) does not change at any step.

## Target (end of stage 1)

```
systemd ─ drl-core (Rust)          server, routes, settings, installer, CDP, supervisor
            └─ host (Python 3.14)   thin: forkserver with the plugin-side code preloaded
                 └─ plugin processes  one per plugin, as in Decky (setuid for plugins without the root flag)
```

- The core starts the host and talks to it over a local socket with the protocol below.
- The host only starts and stops plugin processes; it has no routes, settings or network code. Calls and events go
  between the core and each plugin process directly ("Step 3").
- The core's supervisor decides: restart after a crash (limited), resource limits, cleanup, plugin state for the
  panel, safe mode.

## Today

What runs where now: [../ARCHITECTURE.md](../ARCHITECTURE.md).

## The way there

The host protocol is served first by today's Python backend. The core and the backend then speak the final
protocol from the start, and each step moves one responsibility from the backend into the core until the backend
is only the host.

| Step | Core | Backend | Status |
|---|---|---|---|
| 1 | supervisor: crash restart with limits | reports plugin exits | done |
| 2 | plugin state in the panel (`drl/*` routes, events) | – | done |
| 3 | plugin calls and events go core ↔ plugin process directly | tells the core where each plugin listens | done |
| 4 | plugin list and load order, enable/disable, `loader/*` | starts/stops plugins when told | done |
| 5 | installer, updater, sources, remaining `utilities/*` (incl. `http_request`/`/fetch`): [installer.md](installer.md) | the same as a fallback, until step 7 | done |
| 6 | CDP injection into Steam, WebSocket auth, HTTP files of the frontend: [steam.md](steam.md) | the same as a fallback, until step 7 | done |
| 7 | starts the host itself (embedded CPython), no PyInstaller: [python-host.md](python-host.md) | host only | released; the old backend's code is still to be deleted |

Supervisor work not tied to a step: resource limits, cleanup of plugins' child processes, safe mode (plan §4); they
need the core to start plugin processes itself, so they come with or after step 4.

Each step ends with the contract test identical to Decky (python and core fronts).

## Channel

- The core listens on a Unix socket in a folder only its user can open (`$RUNTIME_DIRECTORY` when systemd gives
  one, which the unit does not today, else a new `/tmp/drl-core-<pid>` folder, mode 0700) and gives the path to the
  backend in `DRL_HOST_SOCKET`.
- The backend connects at start and reconnects if the connection drops. Without `DRL_HOST_SOCKET` (plain Decky
  layout, tests) the backend works as before, without the channel.
- One JSON object per line (UTF-8, `\n`), like the plugin socket (CONTRACT.md §2.6).

## Protocol

Loading and stopping plugins (version 3): "Step 4".

Every message has `type`. Unknown types are ignored, so either side can be newer.

Backend → core:

| type | fields | when |
|---|---|---|
| `hello` | `protocol: 3`, `token`, `user_agent`, `files` (folder of the panel's files), `version`, `repo`, `branch`, `pr` | first message after connecting; the next two are for `/fetch`, the last four (which build this is) for updates |
| `plugin_started` | `name`, `pid`, `socket` (path), `label` (name with version, for logs) | a plugin process started; after a reconnect again for every running one, which does not reset its crash count |
| `plugin_stopping` | `name`, `pid` | before the plugin gets SIGTERM |
| `plugin_exited` | `name`, `pid`, `code` (number or null), `expected` (bool) | a plugin process ended; `expected` when it was being stopped or reloaded |

Core → backend:

| type | fields | effect |
|---|---|---|
| `hello` | `protocol: 3`, `updates`, `steam` (bool) | sent first; the core takes plugin calls and events, with `updates` also looks for new versions of the loader, and with `steam` puts the panel into Steam's window |

## Plugin state for the panel (step 2)

- `drl/plugin_states` (WebSocket route answered by the core): `{name: state}` for plugins that are not running
  normally; a running plugin has no entry. Without the core the route does not exist and the panel shows nothing.
- `drl/plugin_state` (event, args `[name, state or null]`): sent by the core on every change.
- States: `{"state": "restarting", "at": <ms since the epoch>}`, `{"state": "stopped", "crashes": <n>}`.
- The plugin list in the settings shows one line under the plugin, like "disabled" or "hidden"; reloading stays in
  the plugin's menu.

## Plugin calls and events (step 3)

Code: `crates/drl-core/src/plugins.rs`, `ws.rs`, `host.rs`; backend `host_channel.py`, `plugin/plugin.py`. Measured
before and after: [../measurements/2026-12-09-legion-calls.md](../measurements/2026-12-09-legion-calls.md).

### Path

The core connects to the plugin's own socket, so a call goes panel → core → plugin process and the backend is not on
the way. The plugin socket's protocol (CONTRACT.md §2.6) stays as it is, and it is also the
final shape: in step 7 the host starts processes and is not on the path of a call.

| Moves to the core | Stays in the backend |
|---|---|
| `loader/call_plugin_method`, `loader/call_legacy_plugin_method` for a plugin that runs | the same routes for a plugin that does not: unknown, passive, disabled, crashed |
| `decky.emit` events (`loader/plugin_event`) | `_call_legacy_utility`, `POST /methods/*`: loader utilities, not plugin calls (step 5) |
| | method names starting with `_`, arguments of an unexpected type |

As in the earlier pieces, whatever the backend would reject goes to the backend, so its errors stay the reference.

### Processes

- `pid` tells two processes of one plugin apart: on a reload the exit of the old process can be reported after the
  start of the new one, and must not remove the new one.
- The backend waits for the core's `hello` before any plugin is loaded. Without a core it keeps its own plugin
  connections, as in Decky. A backend of version 1 sends no `socket`, and the core then
  forwards every call. The two files are updated together, so this only matters for a half-finished update.

### Plugin connection

- The core connects as soon as `plugin_started` arrives and retries every 50 ms while the process lives. Decky
  retries every 2 s, so calls right after a start wait up to 2 s there. Calls that arrive before the connection wait.
- The plugin side sends events to the connection that sent `{"events": true}`, else to the latest one, as in Decky. The
  backend still opens a connection of its own to send `{"uninstall": true, "confirm": true}`, and does not take the
  events over. The plugin answers that message before it gets SIGTERM, otherwise it would end without `_uninstall`.
- With the core on the calls, the backend starts its own response listener only for a call the core could not take (one
  that arrived before the core knew the plugin); it learns of a dead process from the process itself (step 1).
- One writing task and one reading task per plugin: a plugin that does not read delays only its own calls. Lines have
  no length limit, as in Decky.

### Calls

- `args` and `res` are passed on as the JSON text they came in (`serde_json::value::RawValue`), never parsed into
  Rust numbers: big integers and floats arrive exactly as the plugin wrote them.
- A call in progress is remembered like in the backend (`pending_responses`): the same id sent again (FULL_SYNC after
  a reconnect) does not run the method twice, and the reply goes to the connection that is open when it is ready.
- No timeout, as in Decky: a plugin method may take minutes.

| Plugin's answer | Modern call | Legacy call |
|---|---|---|
| `success: true` | REPLY `res` | REPLY `{"result": res, "success": true}` |
| `success: false` | ERROR `Exception`, message `res`, also logged | REPLY `{"result": res, "success": false}` |
| `plugin_stopping`, or `plugin_exited` with `expected` | DISCARD | REPLY `{"result": "Plugin has been stopped", "success": false}` |
| `plugin_exited` without `expected` | ERROR `Exception`, the backend's "stopped unexpectedly" text | REPLY with that text, `success: false` |
| a line that is not JSON (Python writes `NaN`) | no reply, as in Decky, and a line in the log | the same |

- The end of the plugin's socket alone decides nothing: pending calls wait for `plugin_exited`, which says whether the
  exit was expected. After a crash the replies still in the socket are read first (up to 1 s). If the backend is gone
  too, the whole service restarts.
- The error's `traceback` is `Traceback (most recent call last):` and `Exception: <message>`: the frontend's `PyError`
  takes its message from `error.error`, which the backend does not send (it sends `error.message`), so today the
  text of an error is only in the traceback.

### Events

- A plugin's replies and events keep their order: both go through the same queue to the frontend.
- What a plugin emits right after its start arrives too. Decky loses events sent before it connected to the plugin, up
  to 2 s after the plugin listens.
- The queue belongs to the newest frontend connection and has no limit; the 64-entry broadcast of
  `drl/plugin_state` drops entries for a slow reader and must not carry plugin events. Without a frontend an event is
  dropped, as in Decky.

### Message size

No limit on the frontend's connection, as in Decky: with tungstenite's default of 16 MiB per frame a larger reply would
end the connection, and the reconnected frontend would ask for the same reply again.

## Step 4: plugin list, loading, enable and disable

Code: `crates/drl-core/src/manager.rs` (list, operations, restarts), `installed.rs` (reading a plugin), `host.rs` (the
connection); backend `host_channel.py`, `loader.py`.

### Who owns what

The core owns the list of installed plugins: which exist, in what order, which are disabled, which should run. The
backend keeps the processes: it loads and stops what the core tells it to, through the same `PluginWrapper` as today.

| Moves to the core | Stays in the backend, until |
|---|---|
| finding plugins at start (`import_plugins`), the default `pluginOrder` | creating a plugin's folders and fixing owners (`PluginWrapper`), step 7 |
| `loader/get_plugins`, `loader/reload_plugin` | `/plugins/*` files, step 6 |
| `utilities/enable_plugin`, `disable_plugin`, `set_all_plugins_disabled` | |
| installing and uninstalling ([installer.md](installer.md)) | the same as a fallback, step 7 |
| events `loader/import_plugin`, `loader/disable_plugin`, `loader/unload_plugin` | |
| deciding on restarts after a crash and on file changes | watching the files, step 7 |
| | calls to plugins that do not run (step 3's fallback), step 7 |

The backend still makes a `PluginWrapper` for a disabled plugin, without a process: its folders are created and its
files served as in Decky.

### Reading a plugin

Per folder in the plugins folder that has a `plugin.json`, in the order the system lists them (Decky does not sort):

- `plugin.json`: `name`, `author` and `flags` are required; `package.json`, if it exists, must have `version`.
  Anything else missing or broken: the plugin is left out and the log says why, the other plugins load.
- `load_type` is 1 when `package.json` has `"type": "module"`, else 0. No `main.py`: passive, no process.
- Two folders with the same `name`: the later one replaces the earlier one, as in Decky.

As in Decky, nobody sees a half-loaded list: the backend opens its port and injects the panel only after the core's
`plugins_started`. The list keeps Decky's order: a plugin loaded again moves to the end.

### Channel (protocol version 3)

| direction | type | fields | effect |
|---|---|---|---|
| core → backend | `load_plugin` | `id`, `folder`, `start` (bool) | makes the plugin from its folder and starts it; one of the same name is stopped first. `start: false`: disabled |
| core → backend | `plugins_started` | | every plugin was asked for at start and answered: the backend opens its port |
| core → backend | `stop_plugin` | `id`, `name` | stops the process, the plugin stays known as disabled |
| core → backend | `remove_plugin` | `id`, `name` | stops the process with `_unload` and `_uninstall`, then forgets the plugin |
| backend → core | `import_plugin` | `id`, `folder`, `refresh` (bool) | load it like a reload: the backend's installer put it there, or (`refresh`) the file watcher saw a change |
| backend → core | `plugin_removed` | `name` | the backend's installer removed it |
| both | `done` | `id`, `error` (text or null) | the request with this `id` is finished |

- `id` counts per direction. Requests are handled outside the reading loop, or the installer's `import_plugin` would
  wait for a `load_plugin` that waits for it.
- A restart after a crash is a `load_plugin`; version 2's `restart_plugin` is gone.
- A core that does not know the homebrew folder (neither `PRIVILEGED_PATH` nor `UNPRIVILEGED_PATH` is set) says 2. The
  backend then keeps the plugins itself, as without the core, and crashed plugins are not restarted.
- Without `DRL_HOST_SOCKET` the backend does everything itself as in Decky; the contract test's Python front needs
  that. With the socket it waits for the core's `hello` before it decides, so plugins are never loaded by both.
- A connection lost during the start: the next one goes on with the first plugin without an answer. An operation that
  waits for an answer fails and is logged.

### Operations

- One operation at a time per plugin, in order; different plugins do not wait for each other. Decky runs reloads one
  after another, but enable, disable and install next to them.
- **Start:** `load_plugin` for every plugin in list order, without events, as in Decky.
- **Reload** (`loader/reload_plugin`, file change, crash, installer): `load_plugin`, then event `loader/import_plugin`
  with `name, version, load_type, true, 15000`. `loader/reload_plugin` answers `null` at once.
- **File change:** a plugin that is already loaded reloads only with the `debug` flag; a new folder is loaded.
- **Disable:** writes `disabled_plugins`, `stop_plugin`, event `loader/disable_plugin`. Already disabled: nothing.
- **Enable:** removes it from `disabled_plugins`, then like a reload. Decky's 1 s wait in between is dropped: the old
  process has ended by then.
- **Disable all:** writes the setting only, effective at the next start, as in Decky.
- A restart waiting after a crash is dropped when the plugin is reloaded, disabled or removed meanwhile.
- A call with an unknown name or odd arguments goes to the backend, which refuses it as Decky does.
- A crash restart loads the plugin like a reload; only reloads, enabling and installs reset its crash count.

### One visible difference

Decky keeps reporting a plugin that was disabled while running as `disabled: false` until the loader restarts. When
Steam's interface reloads before that, the plugin is back in the panel without a backend (seen on the Legion,
2026-12-09). It also undid DeckyReloaded turning off a plugin that crashes Steam's interface. DeckyReloaded reports
`disabled: true` at once (owner's decision, 2026-12-09; already in the Python backend). It differs from CONTRACT.md
§2.10 on purpose.

### Risks

- `loader.json` can be written by two processes: the core, and the backend when its own installer is used. Both read the
  file right before writing, but nothing locks it, so two changes in the same moment can lose one. Ends with step 7.
- JSON that Python reads and Rust does not (`NaN`, a lone surrogate) in `plugin.json` would lose the plugin. The check
  on all pinned plugins below shows whether that exists.

### Done when

- The metadata of every plugin in `tests/compat/full-plugins.json` is the same from Rust and from `PluginWrapper`
  (`scripts/dev/metadata.sh`; 1102 plugins, no difference on 2026-12-09).
- Tests: list order, broken and duplicate plugins; operations on one plugin in order; a restart dropped by a disable;
  installs and file changes (`crates/drl-core/tests/plugins.rs`, `host.rs`).
- The contract test is identical with both fronts; the full test, which also disables and enables every plugin, shows
  no new difference.
- On the Legion: enable, disable, reload and crash of Brightness Bar, a Steam reload after a disable, install, update
  and uninstall of a contract test plugin, start time not worse (2026-12-10: median 1.31 s for 19 plugins, 5 starts).

## Supervisor policy (step 1)

- A plugin whose process ends unexpectedly is restarted after 2 s, then 10 s, then 30 s.
- More than 3 unexpected exits within 10 minutes: the plugin stays stopped (state `stopped`) until the user reloads
  it or the loader restarts. Like any plugin whose process is gone, its calls fail at once with an error.
- An expected exit (stop, reload, uninstall, disable) never triggers a restart.
- A restart reloads the plugin like `loader/reload_plugin`: its backend starts again and its panel loads again.
