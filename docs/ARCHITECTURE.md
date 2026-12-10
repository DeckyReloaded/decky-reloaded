# Architecture

DeckyReloaded runs every Decky Loader plugin unchanged (the contract: [compat/CONTRACT.md](compat/CONTRACT.md)).
The loader's backend is moving from Python to Rust piece by piece; until a piece has moved, the Python backend
inherited from Decky still does it. This page says what runs where today. Keep it current: a change that moves
or adds a piece updates this page in the same commit.

## Processes

```
systemd (decky-reloaded.service, root)
└─ drl-core (Rust)                public port 127.0.0.1:1337, WebSocket router, installer, supervisor
   └─ plugin host (Python 3.14)   backend/decky_loader/forkhost.py: the code plugins share, loaded once
      └─ one process per plugin   (setuid to the user unless the plugin has the root flag)
```

- The host is packed with its own CPython: [design/python-host.md](design/python-host.md), also where everything is installed.
- The core starts the host in its own process group and stops the whole group when the host hangs on stop
  or crashes, so plugins never run twice (`crates/drl-core/src/main.rs`).
- Core and host talk over a Unix socket in `/tmp/drl-core-<pid>/` (mode 0700, the service runs as root;
  `DRL_HOST_SOCKET`, removed from the environment before plugins start): [design/plugin-host.md](design/plugin-host.md).
- The host starts and stops plugin processes and reports them to the core; calls and events then go between the
  core and each plugin's own socket directly.
- The frontend (`frontend/`, TypeScript) is injected into Steam's UI over CDP by the core and talks to the
  loader over `ws://127.0.0.1:1337/ws` (protocol in CONTRACT.md §3.2).
- The backend inherited from Decky is no longer released. Its code is still here, and the core can still run in front of it
  (`drl-core -- python3.14 backend/main.py`), for the contract test only, until it is deleted.

## What is in Rust

| Piece | Where | Notes |
|---|---|---|
| Public port, HTTP forwarding to the backend | `crates/drl-core/src/lib.rs` | everything not listed here is forwarded unchanged |
| The panel's connection `/ws` and `/auth/token` | `ws.rs`, `lib.rs` | connects to the backend only when something has to go there; no permessage-deflate: [design/steam.md](design/steam.md) |
| `utilities/ping` | `routes.rs` | |
| `utilities/settings/get`, `utilities/settings/set` | `routes.rs`, crate `drl-settings` | `loader.json` is also written by the backend, so both re-read it before every use |
| `utilities/filepicker_ls` | `filepicker.rs` | odd argument types count as in Python; a name that is not UTF-8 is listed but cannot be picked |
| `utilities/get_user_info` | `host_user.rs` | the user is guessed from `/etc/passwd` like the backend |
| `drl/plugin_states`, event `drl/plugin_state` | `supervisor.rs` | new API, DRL only |
| `loader/call_plugin_method`, `loader/call_legacy_plugin_method`, event `loader/plugin_event` | `plugins.rs`, `ws.rs` | for plugins that run; calls the backend refuses (unknown, passive or stopped plugin, private method) still go to it |
| Restart of crashed plugin backends (2 s, 10 s, 30 s, then stop) | `supervisor.rs`, `manager.rs` | the backend reports exits and loads the plugin again when told |
| The list of plugins, what starts at launch, default `pluginOrder`; `loader/get_plugins`, `loader/reload_plugin`, `utilities/enable_plugin`, `disable_plugin`, `set_all_plugins_disabled`; events `loader/import_plugin`, `loader/disable_plugin` | `installed.rs`, `manager.rs` | the core says what starts and stops, the backend creates and ends the process; the file watcher asks the core to load a plugin. Unknown plugins go to the backend |
| `utilities/install_plugin`, `install_plugins`, `confirm_plugin_install`, `cancel_plugin_install`, `uninstall_plugin` | `installer.rs` | a new version replaces the old one only when it is complete; the backend's `browser.py` stays for CPUs and addresses the HTTPS client does not support: [design/installer.md](design/installer.md) |
| `updater/*`, the check every 6 hours, going back when a new version does not start, `drl/failed_update` (new API) | `updater.rs` | core, loader and unit are replaced together; `updater.py` stays for CPUs without the HTTPS client: [design/installer.md](design/installer.md) |
| Steam's window (CDP): loading the panel, `execute_in_tab`, CSS, tab ids, module scopes, React DevTools | `steam.rs` | [design/steam.md](design/steam.md) |
| Files of the panel and of plugins: `/frontend`, `/static`, `/locales`, `/plugins/*` | `files.rs` | cannot leave the folder they name, unlike in Decky: [design/steam.md](design/steam.md) |
| `/fetch`, `utilities/http_request` | `requests.rs`, `net.rs` | HTTPS with `rustls` and `graviola`; what stays in the backend: [design/installer.md](design/installer.md). On a CPU without AVX2 or ADX everything does |
| Remote debugging, SSH, `utilities/restart_webhelper`, `close_cef_socket` | `system.rs` | only with systemd; else the backend |
| `utilities/_call_legacy_utility`, `POST /methods/*` | `legacy.rs`, `routes.rs` | old utilities with named arguments |
| Process group handling of the backend | `main.rs` | |

A call the core does not answer goes to the backend unchanged; calls whose arguments the backend would reject also
go there, so its error messages stay the reference. Next steps: the table in [design/plugin-host.md](design/plugin-host.md).

**With the Python host** ([design/python-host.md](design/python-host.md)), as released, there is no backend to hand anything to. The core then also prepares plugin files and folders (`owners.rs`), has the host start and
end the processes (`manager.rs`), refuses calls itself, in Decky's words (`refusals.rs`),
and loads plugins again when their files change (`watcher.rs`).

## Still in Python (backend)

Plugin processes and watching their files (`loader.py`, `plugin/`), and the calls the core leaves to it: routes that do not
exist and arguments only Python can judge. `loader.py`, `injector.py` and the file routes still work without the core, for the
contract test; `browser.py` and `updater.py` are only the way out for CPUs without the HTTPS client. At the end only the plugin host stays in Python, on an embedded CPython 3.14.

## Tests

| What | Where | Run |
|---|---|---|
| Contract with plugins (6 minimal plugins against a Decky `main@374ac9b` baseline; user mode only, root mode has no baseline yet) | `tests/compat/` | `scripts/dev/compat.sh`, CI |
| Real plugins on Decky and on DeckyReloaded, sandboxed ([design/full-compat-test.md](design/full-compat-test.md)) | `tests/compat/full.py` | `scripts/dev/full-compat.sh`, before a stage checkpoint |
| Backend and installer unit tests | `tests/backend/`, `tests/installer/` | `scripts/dev/test-backend.sh`, CI |
| Core unit and integration tests | `crates/*/src`, `crates/drl-core/tests/` | `scripts/dev/check-rust.sh`, CI |
| Frontend | `frontend/tests/` | `pnpm test` (not in CI yet) |
| Startup, memory and call latency measurements | `scripts/measure-loader.py`, results in `docs/measurements/` | on a device |
