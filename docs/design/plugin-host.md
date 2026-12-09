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
- The host only starts and stops plugin processes and passes calls and events; it has no routes, settings or
  network code.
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
| 1 | supervisor: crash restart with limits | reports plugin exits, restarts a plugin when told | done |
| 2 | plugin state in the panel (`drl/*` routes, events) | – | done |
| 3 | plugin calls (`loader/call_plugin_method`, legacy) go core → host | serves `call` | next |
| 4 | plugin list and load order, enable/disable, `loader/*` | starts/stops plugins when told | |
| 5 | installer, updater, sources, remaining `utilities/*` (incl. `http_request`/`/fetch`) | – | |
| 6 | CDP injection into Steam, WebSocket auth, HTTP files of the frontend | – | |
| 7 | starts the host itself (embedded CPython), no PyInstaller | host only | |

Supervisor work not tied to a step: resource limits, cleanup of plugins' child processes, safe mode (plan §4); they
need the core to start plugin processes itself, so they come with or after step 4.

Step 3 starts with its own section here: the call messages (ids, replies, errors), how `PluginStopped` maps to
DISCARD, the private-method and passive-plugin errors, which routes move (`loader/call_plugin_method`,
`loader/call_legacy_plugin_method`, `POST /methods/*`), plugin events (`decky.emit`), and the protocol version.

Each step ends with the contract test identical to Decky (python and core fronts).

## Channel

- The core listens on a Unix socket in a folder only its user can open (`$RUNTIME_DIRECTORY` when systemd gives
  one, which the unit does not today, else a new `/tmp/drl-core-<pid>` folder, mode 0700) and gives the path to the
  backend in `DRL_HOST_SOCKET`.
- The backend connects at start and reconnects if the connection drops. Without `DRL_HOST_SOCKET` (plain Decky
  layout, tests) the backend works as before, without the channel.
- One JSON object per line (UTF-8, `\n`), like the plugin socket (CONTRACT.md §2.6).

## Protocol, version 1

Every message has `type`. Unknown types are ignored, so either side can be newer.

Backend → core:

| type | fields | when |
|---|---|---|
| `hello` | `protocol: 1` | first message after connecting |
| `plugin_started` | `name`, `pid` | a plugin process started |
| `plugin_exited` | `name`, `code` (number or null), `expected` (bool) | a plugin process ended; `expected` when it was being stopped or reloaded |

Core → backend:

| type | fields | effect |
|---|---|---|
| `restart_plugin` | `name` | reload the plugin's backend (the same path as `loader/reload_plugin`) |

## Plugin state for the panel (step 2)

- `drl/plugin_states` (WebSocket route answered by the core): `{name: state}` for plugins that are not running
  normally; a running plugin has no entry. Without the core the route does not exist and the panel shows nothing.
- `drl/plugin_state` (event, args `[name, state or null]`): sent by the core on every change.
- States: `{"state": "restarting", "at": <ms since the epoch>}`, `{"state": "stopped", "crashes": <n>}`.
- The plugin list in the settings shows one line under the plugin, like "disabled" or "hidden"; reloading stays in
  the plugin's menu.

## Supervisor policy (step 1)

- A plugin whose process ends unexpectedly is restarted after 2 s, then 10 s, then 30 s.
- More than 3 unexpected exits within 10 minutes: the plugin stays stopped (state `stopped`) until the user reloads
  it or the loader restarts. Like any plugin whose process is gone, its calls fail at once with an error.
- An expected exit (stop, reload, uninstall, disable) never triggers a restart.
- A restart reloads the plugin like `loader/reload_plugin`: its backend starts again and its panel loads again.
