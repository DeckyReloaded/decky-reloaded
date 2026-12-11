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

Each step moved one responsibility from Decky's Python backend into the core, until only the host was left. "The
backend" in the steps below is that one; its code is gone since step 7.

| Step | Core | Backend | Status |
|---|---|---|---|
| 1 | supervisor: crash restart with limits | reports plugin exits | done |
| 2 | plugin state in the panel (`drl/*` routes, events) | – | done |
| 3 | plugin calls and events go core ↔ plugin process directly | tells the core where each plugin listens | done |
| 4 | plugin list and load order, enable/disable, `loader/*` | starts/stops plugins when told | done |
| 5 | installer, updater, sources, remaining `utilities/*` (incl. `http_request`/`/fetch`): [installer.md](installer.md) | the same as a fallback, until step 7 | done |
| 6 | CDP injection into Steam, WebSocket auth, HTTP files of the frontend: [steam.md](steam.md) | the same as a fallback, until step 7 | done |
| 7 | starts the host itself (embedded CPython), no PyInstaller: [python-host.md](python-host.md) | host only | done but the full test |

Supervisor work not tied to a step: cleanup of plugins' child processes, memory warnings and safe mode (all done, below); they
need the core to start plugin processes itself, so they come with or after step 4.

Each step ends with the contract test identical to Decky.

## Channel

- The core listens on a Unix socket in a folder only its user can open (`$RUNTIME_DIRECTORY` when systemd gives
  one, which the unit does not today, else a new `/tmp/drl-core-<pid>` folder, mode 0700) and gives the path to the
  host in `DRL_HOST_SOCKET`.
- The host connects once, at its start. When the connection is gone, the host ends, and the core with it: systemd starts
  both again.
- One JSON object per line (UTF-8, `\n`), like the plugin socket (CONTRACT.md §2.6).

## Protocol

Version 4, with every message: [python-host.md](python-host.md), "The host". Every message has `type`. Unknown types are
ignored, so either side can be newer.

## Plugin state for the panel (step 2)

- `drl/plugin_states` (WebSocket route answered by the core): `{name: state}` for plugins that are not running
  normally; a running plugin has no entry.
- `drl/plugin_state` (event, args `[name, state or null]`): sent by the core on every change.
- States: `{"state": "restarting", "at": <ms since the epoch>}`, `{"state": "stopped", "crashes": <n>}`.
- The plugin list in the settings shows one line under the plugin, like "disabled" or "hidden"; reloading stays in
  the plugin's menu.

## Plugin calls and events (step 3)

Code: `crates/drl-core/src/plugins.rs`, `ws.rs`, `host.rs`. Measured
before and after: [../measurements/2026-12-09-legion-calls.md](../measurements/2026-12-09-legion-calls.md).

### Path

The core connects to the plugin's own socket, so a call goes panel → core → plugin process and the host is not on the
way. The plugin socket's protocol (CONTRACT.md §2.6) stays as it is. Calls no plugin can take (unknown, passive, disabled or
crashed plugin, method names starting with `_`, arguments of an unexpected type) are refused in Decky's words
(`refusals.rs`).

### Processes

- `pid` tells two processes of one plugin apart: on a reload the exit of the old process can be reported after the
  start of the new one, and must not remove the new one.

### Plugin connection

- The core connects as soon as `plugin_started` arrives and retries every 50 ms, after 10 s every second, while the process lives. Decky
  retries every 2 s, so calls right after a start wait up to 2 s there. Calls that arrive before the connection wait.
- The plugin side sends events to the connection that sent `{"events": true}`, else to the latest one, as in Decky. The
  core opens a second connection to send `{"uninstall": true, "confirm": true}`. The plugin answers that message before it
  gets SIGTERM, otherwise it would end without `_uninstall`.
- One writing task and one reading task per plugin: a plugin that does not read delays only its own calls. Lines have
  no length limit, as in Decky.

### Calls

- `args` and `res` are passed on as the JSON text they came in (`serde_json::value::RawValue`), never parsed into
  Rust numbers: big integers and floats arrive exactly as the plugin wrote them.
- A call in progress is remembered like in Decky (`pending_responses`): the same id sent again (FULL_SYNC after
  a reconnect) does not run the method twice, and the reply goes to the connection that is open when it is ready.
- No timeout, as in Decky: a plugin method may take minutes.

| Plugin's answer | Modern call | Legacy call |
|---|---|---|
| `success: true` | REPLY `res` | REPLY `{"result": res, "success": true}` |
| `success: false` | ERROR `Exception`, message `res`, also logged | REPLY `{"result": res, "success": false}` |
| the core asked for its end, or `plugin_exited` with `expected` | DISCARD | REPLY `{"result": "Plugin has been stopped", "success": false}` |
| `plugin_exited` without `expected` | ERROR `Exception`, "stopped unexpectedly" | REPLY with that text, `success: false` |
| a line that is not JSON (Python writes `NaN`) | no reply, as in Decky, and a line in the log | the same |

- The end of the plugin's socket alone decides nothing: pending calls wait for `plugin_exited`, which says whether the
  exit was expected. After a crash the replies still in the socket are read first (up to 1 s). If the host is gone
  too, the whole service restarts.
- The error's `traceback` is `Traceback (most recent call last):` and `Exception: <message>`: the frontend's `PyError`
  takes its message from `error.error`, which Decky does not send (it sends `error.message`), so today the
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
connection).

### Who owns what

The core owns the list of installed plugins: which exist, in what order, which are disabled, which should run. The host
keeps the processes and knows nothing else. For a disabled plugin the folders are created and the files served as in Decky.

### Reading a plugin

Per folder in the plugins folder that has a `plugin.json`, in the order the system lists them (Decky does not sort):

- `plugin.json`: `name`, `author` and `flags` are required; `package.json`, if it exists, must have `version`.
  Anything else missing or broken: the plugin is left out and the log says why, the other plugins load.
- `load_type` is 1 when `package.json` has `"type": "module"`, else 0. No `main.py`: passive, no process.
- Two folders with the same `name`: the later one replaces the earlier one, as in Decky.

As in Decky, nobody sees a half-loaded list: `/auth/token` answers and the panel goes into Steam only after the last plugin
was started. The list keeps Decky's order: a plugin loaded again moves to the end.

### Operations

- One operation at a time per plugin, in order; different plugins do not wait for each other. Decky runs reloads one
  after another, but enable, disable and install next to them.
- **Start:** every plugin in list order, without events, as in Decky.
- **Reload** (`loader/reload_plugin`, file change, crash, installer): the old process ends, the new one starts, then event `loader/import_plugin`
  with `name, version, load_type, true, 15000`. `loader/reload_plugin` answers `null` at once.
- **File change:** a plugin that is already loaded reloads only with the `debug` flag; a new folder is loaded.
- **Disable:** writes `disabled_plugins`, ends the process, event `loader/disable_plugin`. Already disabled and not running: nothing.
- **Enable:** removes it from `disabled_plugins`, then like a reload. Decky's 1 s wait in between is dropped: the old
  process has ended by then.
- **Disable all:** writes the setting only, effective at the next start, as in Decky.
- A restart waiting after a crash is dropped when the plugin is reloaded, disabled or removed meanwhile.
- A call with an unknown name or odd arguments is refused as in Decky.
- A crash restart loads the plugin like a reload; only reloads, enabling and installs reset its crash count.

### One visible difference

Decky keeps reporting a plugin that was disabled while running as `disabled: false` until the loader restarts. When
Steam's interface reloads before that, the plugin is back in the panel without a backend (seen on the Legion,
2026-12-09). It also undid DeckyReloaded turning off a plugin that crashes Steam's interface. DeckyReloaded reports
`disabled: true` at once (owner's decision, 2026-12-09). It differs from CONTRACT.md
§2.10 on purpose.

### Risks

- JSON that Python reads and Rust does not (`NaN`, a lone surrogate) in `plugin.json` would lose the plugin. The check
  on all pinned plugins below shows whether that exists.

### Done when

- The metadata of every plugin in `tests/compat/full-plugins.json` is the same from Rust and from Decky's `PluginWrapper`
  (`scripts/dev/metadata.sh`; 1102 plugins, no difference on 2026-12-09).
- Tests: list order, broken and duplicate plugins; operations on one plugin in order; a restart dropped by a disable;
  installs and file changes (`crates/drl-core/tests/plugins.rs`, `host.rs`).
- The contract test is identical; the full test, which also disables and enables every plugin, shows
  no new difference.
- On the Legion: enable, disable, reload and crash of Brightness Bar, a Steam reload after a disable, install, update
  and uninstall of a contract test plugin, start time not worse (2026-12-10: median 1.31 s for 19 plugins, 5 starts).

## Programs a plugin leaves running

Decky leaves them running: music goes on after its plugin was turned off, and a plugin that starts again finds its old
program still there. Each plugin leads a process group of its own, and after it ended the host sends SIGTERM to the programs in
that group.

| What happens | Its programs |
|---|---|
| disabled, uninstalled, reloaded, updated, crashed | end |
| loaded again because its files changed | stay: one of them may be changing the files |
| the loader stops or restarts | stay, as in Decky: some plugins stop and start the loader from a script |

- A program with a session or group of its own stays always (`start_new_session=True`, 177 published plugins use it): it is
  meant to outlive the plugin.
- A program the plugin starts after it was asked to end stays too: that is its own clean-up.
- Never SIGKILL: such a program may be giving hardware back to the firmware.
- When the host dies on its own, the core ends every plugin's group: SIGTERM, SIGKILL after 5 s.

## Memory warnings

Every 5 minutes the core adds up what each plugin and the programs in its process group hold (`memory.rs`). Over 1 GiB twice in
a row: one notification per plugin process (event `drl/plugin_memory`, args `[name, bytes]`) and a line in the log. Nothing is
stopped or restarted (owner's decision, 2026-12-10).

- Counted: `RssAnon` and `VmSwap` from `/proc/<pid>/status`, so also what was swapped out, but no files or shared libraries.
  Cheap to read; memory the plugins share with the host counts for each, at most about 30 MiB.
- Not counted: programs the plugin started apart, as above.
- For comparison: 19 plugins on a Legion Go 2 take 10 to 40 MiB each.

## Safe mode

After three failures in a row the loader runs with every plugin held back, so the panel, the settings and uninstalling still work
(`safe_mode.rs`, `manager.rs`). In Decky the loader stops itself instead.

| Failure | Counted |
|---|---|
| `steam` | Steam's window closes or hangs within 60 s of the last time (`steam.rs`), and 3 s more for each plugin while the panel loads them one by one; not when the loader restarted it |
| `loader` | a start that did not last 60 s with all plugins, unless the service was asked to stop (`.starts` in the program's folder) |

- **Held back** is not disabled: `disabled_plugins` does not change. `loader/get_plugins` says `disabled: true`, so the panel needs
  nothing new to show them as off. Reloading, updating and changed files do not start one; installing a new plugin does.
- The list is in `.safe-mode`, so it holds over restarts, until every plugin was turned on, disabled or uninstalled, or the user
  takes one of the buttons in the panel: all, or all except the one at fault, which is disabled.
- **Who was at fault:** after the second failure the panel loads the plugins one by one, a second apart, and tells the core which
  (`drl/careful`, `drl/loading_plugin`). What was loading at the third is named; it can be wrong when a plugin fails late.
- Steam fails again with no plugin running: the fallback script, and the loader stops, as in Decky.
- A new version on trial (installed less than 10 minutes ago, with the one before still there) is not counted: there failing means going back to the version before
  ([installer.md](installer.md), "Going back by itself").
- Only where the loader is installed as a service; a loader run by hand has no safe mode.

Routes: `drl/safe_mode` (null or `{reason, plugin}`; also an event), `drl/leave_safe_mode` (`[name or null]`).

## Supervisor policy (step 1)

- A plugin whose process ends unexpectedly is restarted after 2 s, then 10 s, then 30 s.
- More than 3 unexpected exits within 10 minutes: the plugin stays stopped (state `stopped`) until the user reloads
  it or the loader restarts. Like any plugin whose process is gone, its calls fail at once with an error.
- An expected exit (stop, reload, uninstall, disable) never triggers a restart.
- A restart reloads the plugin like `loader/reload_plugin`: its backend starts again and its panel loads again.
