# Architecture

DeckyReloaded runs Decky Loader plugins unchanged (the contract: [compat/CONTRACT.md](compat/CONTRACT.md); [known
differences](compat/known-differences.md)).
The loader is in Rust; Python only runs the plugins. Nothing is left of Decky's backend but the modules plugins import.
This page says what runs where today. Keep it current: a change that moves or adds a piece updates this page in the
same commit.

## Processes

```
systemd (decky-reloaded.service, root)
└─ drl-core (Rust)                public port 127.0.0.1:1337, WebSocket router, installer, supervisor
   └─ plugin host (Python 3.14)   backend/decky_loader/forkhost.py: the code plugins share, loaded once
      └─ one process per plugin   (setuid to the user unless the plugin has the root flag)
```

- The core runs on two Tokio worker threads, not one per CPU (16 on a Legion Go 2): plugin calls are as fast, see
  [measurements/](measurements/README.md).
- The host is packed with its own CPython: [design/python-host.md](design/python-host.md), also where everything is installed.
- The core starts the host in its own process group and stops the whole group when the host hangs on stop
  or crashes (`crates/drl-core/src/main.rs`). When the core itself was killed, the next host waits, up to 8 s, for the one
  before to end its plugins ([design/python-host.md](design/python-host.md), "The host"). So a plugin does not run twice.
- Core and host talk over a Unix socket in `/tmp/drl-core-<pid>/` (mode 0700, the service runs as root;
  `DRL_HOST_SOCKET`, removed from the environment before plugins start): [design/plugin-host.md](design/plugin-host.md).
- The host starts and stops plugin processes and reports them to the core; calls and events then go between the
  core and each plugin's own socket directly.
- The frontend (`frontend/`, TypeScript) is injected into Steam's UI over CDP by the core and talks to the
  loader over `ws://127.0.0.1:1337/ws` (protocol in CONTRACT.md §3.2).
- `drl-core` starts the host it was packed with; `drl-core -- python3.14 backend/drl_host.py` starts another one (tests).

**Who may ask the loader.** Programs of root, of the loader's own user and of the Steam user may: `/auth/token` gives them the
token, as Decky gives it to all, and plugins count on it. Other users, system services and the network get only the plugins'
files (`peer.rs`: the user owning the connecting socket, found by its address and port in `/proc/net/tcp`; [security.md](security.md)). Web
pages may not: other origins cannot read the answers, and a request whose `Host` is neither an address nor `localhost` is refused
(`is_local` in `lib.rs`), so a page cannot get around that with a name of its own (DNS rebinding).

## What is in Rust

| Piece | Where | Notes |
|---|---|---|
| Public port | `crates/drl-core/src/lib.rs` | |
| The panel's connection `/ws` and `/auth/token` | `ws.rs`, `lib.rs` | no permessage-deflate: [design/steam.md](design/steam.md) |
| `utilities/ping` | `routes.rs` | |
| `utilities/settings/get`, `utilities/settings/set` | `routes.rs`, crate `drl-settings` | `loader.json` is read again before every use: people and plugins change it too. A broken one is kept as `loader.json.broken` |
| `utilities/filepicker_ls` | `filepicker.rs` | odd argument types count as in Python; a name that is not UTF-8 is listed but cannot be picked |
| `utilities/get_user_info` | `host_user.rs` | the user is guessed from `/etc/passwd` like in Decky |
| `drl/plugin_states`, event `drl/plugin_state` | `supervisor.rs` | new API, DRL only |
| `loader/call_plugin_method`, `loader/call_legacy_plugin_method`, event `loader/plugin_event` | `plugins.rs`, `ws.rs` | |
| Restart of crashed plugin backends (2 s, 10 s, 30 s, then stop) | `supervisor.rs`, `manager.rs` | the host reports exits and starts the plugin again when told |
| The list of plugins, what starts at launch, default `pluginOrder`; `loader/get_plugins`, `loader/reload_plugin`, `utilities/enable_plugin`, `disable_plugin`, `set_all_plugins_disabled`; events `loader/import_plugin`, `loader/disable_plugin` | `installed.rs`, `manager.rs` | the core says what starts and stops, the host creates and ends the process |
| A plugin's files and folders: owners and modes | `owners.rs` | never follows a link in a plugin's folder |
| Safe mode: no plugins after three failures in a row | `safe_mode.rs`, `manager.rs` | [design/plugin-host.md](design/plugin-host.md), "Safe mode" |
| Warning about a plugin that takes over 1 GiB of memory | `memory.rs` | only says so |
| Loading plugins again when their files change | `watcher.rs` | from 10 s after the start, as in Decky |
| What nothing else takes: unknown routes and plugins, odd arguments | `refusals.rs` | in Decky's words |
| `utilities/install_plugin`, `install_plugins`, `confirm_plugin_install`, `cancel_plugin_install`, `uninstall_plugin`; `drl/check_install`, `drl/confirm_install`, `drl/plugin_info`, `drl/plugin_data`, `drl/plugin_log`, `drl/previous_versions`, `drl/go_back`, `drl/update_sources` (new API) | `installer.rs`, `inspect.rs`, `previous.rs` | a new version replaces the old one only when it is complete: [design/installer.md](design/installer.md); looking into a file before the user agrees: [design/install-window.md](design/install-window.md); updates that want more, and the source a plugin names: [design/plugin-updates.md](design/plugin-updates.md); deleting a plugin's data: [design/uninstall-and-broken.md](design/uninstall-and-broken.md); a plugin's log: [design/report.md](design/report.md); going back one version: [design/go-back.md](design/go-back.md) |
| Plugins with a backend in Rust: `decky_reloaded` of `plugin.json` read only for them, the program for the device's CPU checked, run by the host in the plugin's process, a restart it asks for (exit code 75) | `installed.rs`, `inspect.rs`, `manager.rs`, `forkhost.py` | [design/rust-plugins.md](design/rust-plugins.md) |
| `drl/about` for scripts, `DRL_VERSION` for backends in Rust: the version of DeckyReloaded that runs (new API) | `manager.rs`, `forkhost.py` | [design/detection.md](design/detection.md) |
| `drl/memory`, `drl/disk`: what the loader takes with all plugins, and each plugin's memory (new API) | `memory.rs`, `routes.rs` | [design/panel.md](design/panel.md) |
| `drl/github*`: the optional connection to GitHub and the releases of plugins for the store and their notes (new API) | `github.rs` | [design/github.md](design/github.md), [design/whats-new.md](design/whats-new.md) |
| `drl/save_report`, `drl/save_full_report`: the crash screen's report and the one with logs from the settings, as files (new API) | `report.rs` | [design/crash-screen.md](design/crash-screen.md), [design/report.md](design/report.md) |
| `drl/backup`, `drl/backups`, `drl/read_backup`, `drl/restore`: a backup in one file, restored at the next start before the plugins (new API) | `backup.rs` | [design/backup.md](design/backup.md) |
| `updater/*` (`get_version_info` gives plugins Decky's version as `current`, `drl/version_info` gives the panel DeckyReloaded's), the check every 6 hours, going back when a new version does not start, `drl/failed_update` (new API), only signed releases; the version before kept as `previous`, one change of the program's folders at a time (`.slots.lock`) | `updater.rs`, `signature.rs` | the whole program is replaced at once: [design/installer.md](design/installer.md); the version kept: [design/rescue.md](design/rescue.md) |
| The rescue page `/rescue` (DRL only) for when the panel does not show, with its desktop shortcut, written once at start; it can also look for an update and install it | `rescue.rs`, `rescue.css` | plain forms, no script; only its own forms are taken: [design/rescue.md](design/rescue.md) |
| Steam's window (CDP): loading the panel, `execute_in_tab`, CSS, tab ids, module scopes, React DevTools; `drl/panel_ready` (new API); when the panel does not work with this Steam, a message in Game Mode and the update that repairs it; what the core looks for in Steam (port, origin, the panel's tab) in `steam.json` | `steam.rs`, `steam.json`, `steam_state.js`, `message.js` | timeouts instead of waiting for ever, another tab of Steam's page when the usual one is missing: [design/steam.md](design/steam.md) |
| Files of the panel and of plugins: `/frontend`, `/static`, `/locales`, `/plugins/*` | `files.rs` | a request cannot leave the folder it names, unlike in Decky; links can, but only to files that everyone may read or that are the Steam user's own: [design/steam.md](design/steam.md). A plugin's `assets` (also as `dist/assets/…`) and `data` are sent sandboxed ([design/rescue.md](design/rescue.md)) |
| `/fetch`, `utilities/http_request` | `requests.rs`, `net.rs` | HTTPS with `rustls` and `graviola`: [design/installer.md](design/installer.md). Needs a CPU with AVX2 and ADX |
| Remote debugging, SSH, `utilities/restart_webhelper`, `close_cef_socket` | `system.rs` | only with systemd |
| `utilities/_call_legacy_utility`, `POST /methods/*` | `legacy.rs`, `routes.rs` | old utilities with named arguments |
| Process group handling of the host | `main.rs` | |

How the panel finds things in Steam's interface, with the ways of `lookups.json` from `DeckyReloaded/steam-watch` as a
reserve, is in the panel too (`frontend/src/steam-ui.ts`, `steam-lookups.ts`); the core does not read that file:
[design/steam.md](design/steam.md).

The plugin lists, and which of them a plugin is updated from, are in the panel (`frontend/src/sources/`):
[design/sources.md](design/sources.md).

`window.DFL` is `@decky/ui` 5.x, as in Decky: a hardened build of our fork, vendored in `frontend/vendor/`
([upstream.md](upstream.md)). It needs Steam's interface made of ES modules, which every current Steam client has; on an
older client with the webpack interface the panel does not start and a message says to update Steam ([design/steam.md](design/steam.md)).

## What is in Python

| Module in `backend/decky_loader/` | What |
|---|---|
| `forkhost.py` | the host: forks and ends plugin processes |
| `plugin/sandboxed_plugin.py`, `plugin/messages.py`, `localplatform/localsocket.py` | a plugin's own process: its user, environment, start, end and calls |
| `plugin/imports/decky.py` | the `decky` module |
| `settings.py`, `helpers.py`, `injector.py`, `localplatform/`, `enums.py` | Decky's modules that plugins import: do not change what they offer |

## Tests

| What | Where | Run |
|---|---|---|
| Contract with plugins (8 minimal plugins, one with a backend in Rust (`compat-rust`), against the newest stable Decky Loader; in CI also as root, against Decky run as root on the same disposable machine, less two faults Decky shows there by chance (`without_decky_faults` in `run.py`); `compat-native` is a `main.py` that relays to a program) | `tests/compat/` | `scripts/dev/compat.sh`, CI |
| Real plugins on Decky and on DeckyReloaded, sandboxed ([design/full-compat-test.md](design/full-compat-test.md)); the differences it accepts are in [known-differences.json](../tests/compat/known-differences.json) | `tests/compat/full.py` | `.github/workflows/full-compat.yml` or `scripts/dev/full-compat.sh`, before a stable release |
| Python host and installer unit tests | `tests/backend/`, `tests/installer/` | `scripts/dev/test-backend.sh`, CI |
| Core unit and integration tests | `crates/*/src`, `crates/drl-core/tests/` | `scripts/dev/check-rust.sh`, CI |
| The `drl-plugin` library and the example plugin | `crates/drl-plugin`, `examples/rust-plugin` | `scripts/dev/check-rust.sh`, CI |
| Frontend | `frontend/tests/` | `pnpm test`, CI |
| Startup, memory and call latency measurements | `scripts/measure-loader.py`, results in `docs/measurements/` | on a device |
