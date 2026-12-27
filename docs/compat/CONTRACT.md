# Decky Loader plugin contract

Inventory of everything Decky Loader (upstream `SteamDeckHomebrew/decky-loader`, `v4.0.0`, commit `374ac9b`) exposes to plugins or does to them. The line numbers are those of that commit; the tests compare with the newest stable release ([development.md](../development.md)). It is the compatibility target for a re-implementation of the loader core: an existing plugin must work unchanged if every item below behaves the same. Where DeckyReloaded differs on purpose is in [known differences](known-differences.md).

Conventions:

- Paths without a prefix are those of [Decky Loader at `374ac9b`](https://github.com/SteamDeckHomebrew/decky-loader/tree/374ac9bbe242945d5a2bbe83deb23e16437dbf4e): `backend/decky_loader/…` (Python) and `frontend/src/…` (TypeScript). Many of these files are not in this repository. `DFL:` = `../decky-frontend-lib/src/` (`@decky/ui` 5.0.4). `API:` = `@decky/api` 1.2.0 `dist/index.js` / `src/types.ts` (npm package, the library plugins bundle).
- `path:line` points at the code that establishes the claim. Comments and docstrings were treated as hints only.
- **[undocumented]** marks behaviour that is not described in upstream docs or docstrings but that plugins can observe or depend on.
- "Loader" = the Python process (`PluginLoader`, runs as root under systemd). "Host user" = the unprivileged user (normally `deck`). "Homebrew" = `UNPRIVILEGED_PATH` (normally `/home/deck/homebrew`).

---

## 1. Plugin package

### 1.1 Folder layout

| Item | Contract | Source |
|---|---|---|
| Plugins root | `$PRIVILEGED_PATH/plugins` (= `~/homebrew/plugins` with the shipped service) | `backend/decky_loader/main.py:48`, `dist/plugin_loader-release.service:12-13` |
| Discovery | every direct subdirectory that contains a regular file `plugin.json`; scan order = `os.listdir` order | `backend/decky_loader/loader.py:198-204` |
| Backend entry | `<dir>/main.py`; if absent the plugin is **passive** (no process) | `backend/decky_loader/loader.py:204`, `backend/decky_loader/plugin/plugin.py:46` |
| Frontend entry | `<dir>/dist/index.js` (both load types) | `backend/decky_loader/loader.py:141-145,160-164` |
| Static assets | `<dir>/dist/<path>` and `<dir>/dist/assets/<path>` served over HTTP | `backend/decky_loader/loader.py:141-151` |
| Python deps | `<dir>/py_modules` appended to `sys.path` | `backend/decky_loader/plugin/sandboxed_plugin.py:91` |
| Remote binaries | downloaded into `<dir>/bin/<name>` at install | `backend/decky_loader/browser.py:66-106` |
| Per-plugin dirs | `~/homebrew/settings/<dir>`, `~/homebrew/data/<dir>`, `~/homebrew/logs/<dir>`, created on every load. **Keyed by the folder name, not the plugin name.** [undocumented] | `backend/decky_loader/plugin/plugin.py:72-79` |

Folder name is whatever top-level folder the installed ZIP contains (1.4). The plugin *name* (plugin.json) is the key everywhere else (routes, settings lists, frontend).

### 1.2 plugin.json

Read with `json.load`; missing required keys raise `KeyError` and the plugin is skipped with a log line `Could not load <file>. <err>` (`backend/decky_loader/loader.py:191-193`).

| Field | Required | Use | Source |
|---|---|---|---|
| `name` | yes | identity: dict key in loader, WS routing, URL path segment, settings lists, `DECKY_PLUGIN_NAME` | `backend/decky_loader/plugin/plugin.py:40` |
| `author` | yes | only `DECKY_PLUGIN_AUTHOR` | `backend/decky_loader/plugin/plugin.py:41`, `sandboxed_plugin.py:88` |
| `flags` | **yes** (list; `KeyError` if missing) [undocumented] | `"root"`: run backend as loader's effective user (root) and chown files to root; `"debug"`: allow hot reload from the file watcher | `backend/decky_loader/plugin/plugin.py:42`, `sandboxed_plugin.py:72-76`, `loader.py:177-180` |
| `api_version` | no, default `0` | `0`: legacy calling convention; `>=1`: modern (2.4) | `backend/decky_loader/plugin/plugin.py:43` |
| anything else | ignored by the loader | `version`, `main`, `bin`, `publish`, `_root` etc. are never read by loader code | grep of `backend/decky_loader` |

`plugin.json` is only parsed again by the installer (`browser.py:109-118`, name lookup; `browser.py:120-134`, root flag; `browser.py:232-257`, dev ZIP name).

### 1.3 package.json (optional)

| Field | Use | Source |
|---|---|---|
| `version` | **required if package.json exists** (`KeyError` → plugin not loaded) [undocumented]; becomes plugin version in `loader/get_plugins`, `DECKY_PLUGIN_VERSION`, update checks | `backend/decky_loader/plugin/plugin.py:34-36` |
| `type` | `"module"` → load type `ESMODULE_V1` (1); anything else / no package.json → `LEGACY_EVAL_IIFE` (0) | `backend/decky_loader/plugin/plugin.py:28,37-38`, `backend/decky_loader/enums.py:7-9` |
| `remote_binary` | list of `{name, url, sha256hash}`; installer downloads each to `bin/<name>`, verifies SHA-256 of the body | `backend/decky_loader/browser.py:77-96`, `backend/decky_loader/helpers.py:111-133` |

Plugin version comes **only** from package.json; plugin.json `version` is ignored.

### 1.4 ZIP format and validation

| Rule | Source |
|---|---|
| ZIP is extracted with `ZipFile.extractall(plugins_root)`: archive must contain one top-level folder, which becomes the plugin folder; existing files are overwritten in place | `backend/decky_loader/browser.py:58-64` |
| Hash: `sha256(zip bytes).hexdigest()` compared to `hash` only when `hash` is truthy (empty string / `false` skips the check) | `backend/decky_loader/browser.py:59-61` |
| After extraction the folder is found by scanning all `*/plugin.json` for `name == <install name>`; if none matches → `AssertionError`, install aborts mid-way | `backend/decky_loader/browser.py:278-281` |
| `version == "dev"` (default for URL/file installs): exactly one `X/plugin.json` at depth 1 required (0 or >1 → abort with log only); install name is replaced by plugin.json `name` (fallback: folder name) | `backend/decky_loader/browser.py:232-257` |
| No other validation (no schema check of plugin.json, no size limit, no signature) | `backend/decky_loader/browser.py:173-307` |

### 1.5 Install flow (`PluginBrowser._install`)

Request side: `utilities/install_plugin(artifact="", name="No name", version="dev", hash="", install_type=0)` and `utilities/install_plugins(requests)` do **not** install; they store a request under `request_id = str(time())` and emit a prompt event (`backend/decky_loader/browser.py:309-319`). The frontend shows a confirm modal; OK calls `utilities/confirm_plugin_install(request_id)`, Cancel calls `utilities/cancel_plugin_install(request_id)` (`frontend/src/plugin-loader.tsx:355-387`). An unknown `request_id` raises `KeyError`.

`install_type` (0 INSTALL, 1 REINSTALL, 2 UPDATE, 3 DOWNGRADE, 4 OVERWRITE; `backend/decky_loader/browser.py:29-34`) is only passed to the modal for its wording; the backend decides by itself whether the plugin is already installed [undocumented].

Steps of `_install(artifact, name, version, hash)` (`backend/decky_loader/browser.py:173-307`):

1. Emit `loader/plugin_download_start(name)`, `loader/plugin_download_info(5, "Store.download_progress_info.start")`.
2. `isInstalled` = a folder with plugin.json `name == name` exists.
3. Disable the file watcher.
4. `artifact` starting with `file://` → read local file `artifact[7:]` (progress 10, `open_zip`). Otherwise HTTP GET with certifi SSL (progress 10, `download_zip`); non-200 → log only, `res_zip=None`.
5. URL installs only: progress 70, then `POST <store>/<name>/versions/<version>/increment?isUpdate=<True|False>` with header `X-Decky-Version` to the *currently selected* store, whatever host served the ZIP (6.4) [undocumented].
6. Progress 75 (`parse_zip`); dev-version name resolution (1.4).
7. `res_zip is None` → return. **Watcher stays disabled and no finish event is emitted** [undocumented].
8. If installed: progress 80 (`uninstalling_previous`) and full `uninstall_plugin(name)` (1.6), which runs the old backend's `_unload` **and `_uninstall`** and clears the plugin's loader-side lists [undocumented].
9. Progress 90 (`installing_plugin`), hash check + extract. Hash mismatch → log `SHA-256 Mismatch!!!! <name> (Version: <v>)`, nothing installed; **on update the old version is already deleted** [undocumented].
10. Progress 95 (`download_remote`), remote binaries, then ownership (1.7).
11. Success: stop a still-loaded instance, `sleep(1)`, append name to `pluginOrder` **only for new installs**, then `Loader.import_plugin(<dir>/main.py, <folder>)` which starts the backend and emits `loader/import_plugin`.
12. Remote-binary failure → log and return (watcher stays disabled, no finish event). A plugin without `package.json` counts as one: it is unpacked, but loaded only at the next start [undocumented]. A chown failure alone does not stop the install.
13. Re-enable watcher, emit `loader/plugin_download_finish(name)`.

Installs from `confirm_plugin_install` with a list run sequentially (`browser.py:321-326`).

Install sources used by the stock frontend:

| Source | Call | Source |
|---|---|---|
| Store | `install_plugin(artifact ?? "https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/<hash>.zip", name, version, hash, type)` | `frontend/src/store.tsx:130-133,173-175` |
| Store, many | `install_plugins([{name, artifact, version, hash, install_type}])` | `frontend/src/store.tsx:135-145` |
| URL (developer page) | `install_plugin(url, <last URL segment without .zip>)` → version `dev`, no hash | `frontend/src/store.tsx:125-128`, `frontend/src/components/settings/pages/developer/index.tsx:95-97` |
| Local ZIP (developer page) | `install_plugin("file://" + path, …)` | `frontend/src/components/settings/pages/developer/index.tsx:36-38` |

### 1.6 Uninstall (`utilities/uninstall_plugin(name)`)

`backend/decky_loader/browser.py:139-171`:

1. Disable watcher; find folder by plugin.json name (`assert` → `AssertionError` if absent).
2. Emit `loader/unload_plugin(name)` (frontend calls `onDismount` and drops the plugin, `frontend/src/plugin-loader.tsx:463-468`).
3. If loaded: `stop(uninstall=True)` (2.8), remove from the loader dict, `cleanup_plugin_settings(name)`: remove name from `frozenPlugins`, `hiddenPlugins`, `pluginOrder`, `disabled_plugins` (`browser.py:331-358`).
4. `rmtree(<plugins>/<folder>)`. `~/homebrew/settings|data|logs/<folder>` are **kept** [undocumented].
5. Errors are logged, never raised to the caller; watcher re-enabled.

### 1.7 Ownership and permissions

With `CHOWN_PLUGIN_PATH` unset or `"1"` (`backend/decky_loader/localplatform/localplatform.py:32-33`):

| When | What | Source |
|---|---|---|
| Loader start | `plugins/` created if missing; chown root (non-recursive), chmod 755 | `backend/decky_loader/main.py:50-58` |
| Each plugin load, if plugin dir not owned by root | `chown -R` to root (`root` flag) or host user, then dir itself to root, `chmod -R 755` (chmod only when loader euid is 0) | `backend/decky_loader/plugin/plugin.py:50-59`, `localplatform/localplatformlinux.py:74-105` |
| Each plugin load | `plugin.json` → root, 755, if not root-owned | `backend/decky_loader/plugin/plugin.py:57-59` |
| Each plugin load | `mkdir -p` + **recursive** chown to host user of `settings/<dir>`, `data`, `data/<dir>`, `logs`, `logs/<dir>`; files a root plugin wrote there become host-owned again [undocumented] | `backend/decky_loader/plugin/plugin.py:72-79`, `helpers.py:64-67` |
| Install | same chown/chmod as load, unconditionally | `backend/decky_loader/browser.py:120-137` |
| Install with `remote_binary` | `chmod 777` on plugin dir, and on `bin/` when not writable [undocumented] | `backend/decky_loader/browser.py:79-85` |
| `settings/` dir | chown to host user (non-recursive) when owner differs | `backend/decky_loader/settings.py:31-33` |

---

## 2. Backend plugin process

### 2.1 Spawn

| Item | Contract | Source |
|---|---|---|
| Mechanism | `multiprocessing.Process(target=SandboxedPlugin.initialize, args=[LocalSocket])`, one process per non-passive, non-disabled plugin; start method not set explicitly | `backend/decky_loader/plugin/plugin.py:139-145` |
| Process title | `<name> (<path to main.py>)`, thread title `<name>` | `backend/decky_loader/plugin/sandboxed_plugin.py:59-60` |
| Interpreter | the loader's own (PyInstaller bundle, CI builds with Python 3.14.8); stdlib limited to the bundle plus hidden imports `logging.handlers, sqlite3, http.server, socketserver, configparser` | `backend/pyinstaller.spec:30-38`, `.github/workflows/build.yml:56` |
| Signals | SIGINT and SIGTERM → `shutdown()` (Linux only) | `backend/decky_loader/plugin/sandboxed_plugin.py:65-67` |
| Privilege drop | `setgid` then `setuid` to root (`root` flag) or host user; no-op when ids already equal; done after signal setup, before env and import | `backend/decky_loader/plugin/sandboxed_plugin.py:72-73`, `localplatform/localplatformlinux.py:137-157` |
| Supplementary groups | not changed (no `initgroups`/`setgroups`) [undocumented] | `localplatform/localplatformlinux.py:137-157` |
| Module load | `spec_from_file_location("_", main.py)` → the module's `__name__` is `"_"`; plugin folder is **not** added to `sys.path` (only `py_modules`) [undocumented] | `backend/decky_loader/plugin/sandboxed_plugin.py:91,112-116` |
| Start failure | exception during setup/import/`_migration` → log `Failed to start <name>!\n<traceback>`, `sys.exit(0)` | `backend/decky_loader/plugin/sandboxed_plugin.py:134-136` |

### 2.2 Environment

Set in the child after the privilege drop (`backend/decky_loader/plugin/sandboxed_plugin.py:75-88`). All other variables are inherited from the loader (systemd unit: `UNPRIVILEGED_PATH`, `PRIVILEGED_PATH`, `LOG_LEVEL=INFO`; `dist/plugin_loader-release.service:12-14`).

| Variable | Value |
|---|---|
| `HOME` | home of root (`root` flag) or of host user, from `pwd` |
| `USER` | `"root"` (`root` flag) or host user name |
| `DECKY_VERSION` | loader version string (6.5) |
| `DECKY_USER` | host user name |
| `DECKY_USER_HOME` | host user's home |
| `DECKY_HOME` | Homebrew path (`UNPRIVILEGED_PATH`) |
| `DECKY_PLUGIN_SETTINGS_DIR` | `$DECKY_HOME/settings/<folder>` |
| `DECKY_PLUGIN_RUNTIME_DIR` | `$DECKY_HOME/data/<folder>` |
| `DECKY_PLUGIN_LOG_DIR` | `$DECKY_HOME/logs/<folder>` |
| `DECKY_PLUGIN_DIR` | `$PRIVILEGED_PATH/plugins/<folder>` |
| `DECKY_PLUGIN_NAME` | plugin.json `name` |
| `DECKY_PLUGIN_VERSION` | package.json `version`; **unset** when there is none |
| `DECKY_PLUGIN_AUTHOR` | plugin.json `author` |

`DECKY_PLUGIN_LOG` is described as an environment variable in the docstring but is **never set**; it exists only as `decky.DECKY_PLUGIN_LOG` [undocumented] (`backend/decky_loader/plugin/imports/decky.py:123-129`).

User resolution: `UNPRIVILEGED_USER` env, else the passwd entry with the longest home that prefixes the Homebrew path, else `deck` (`localplatform/localplatformlinux.py:285-302`). Homebrew: `UNPRIVILEGED_PATH`, else parent of `PLUGIN_PATH`, else two levels above the binary, else `/home/deck/homebrew` (`localplatformlinux.py:257-282`).

### 2.3 sys.path and importable modules

- Loader `sys.path` + system paths printed by `python3 -c "import sys; …"` run as the host user with an empty env, appended at loader start (`backend/decky_loader/main.py:279`, `helpers.py:94-108`). These can belong to a different Python minor version than the bundle [undocumented].
- `<plugin>/py_modules` appended last (`sandboxed_plugin.py:91`).
- Every already-imported `decky_loader.X` module is aliased as `X` in `sys.modules` (`sandboxed_plugin.py:94-96`), so `import helpers`, `from settings import SettingsManager`, `import localplatform`, `import injector` etc. work. `settings` is imported on purpose for this (`sandboxed_plugin.py:17`) [undocumented].
- `sys.modules["decky"]` and `sys.modules["decky_plugin"]` both point to the same module object (`sandboxed_plugin.py:98-110`).

Legacy helpers reachable through `import helpers` (`backend/decky_loader/helpers.py`): `get_csrf_token` (:34), `get_ssl_context` (:31), `get_homebrew_path` (:60), `mkdir_as_user` (:64), `get_loader_version` (:70), `user_agent` (:91), `get_system_pythonpaths` (:94), `download_remote_binary_to_path` (:111), `set_user` no-op (:136), `set_user_group` (:140), `get_user_id`/`get_user`/`get_effective_user_id`/`get_effective_user`/ `get_effective_user_group_id`/`get_effective_user_group`/`get_user_owner`/`get_user_group`/`get_user_group_id` (:148-181), `get_home_path(username)` (:184), `is_systemd_unit_active`/`stop_systemd_unit`/`start_systemd_unit` (:188-195). `SettingsManager(name, settings_directory=None)` from `settings` (6.1).

### 2.4 `decky` module

`backend/decky_loader/plugin/imports/decky.py` (stub: `decky.pyi`). Constants are read from the environment at import time.

| Attribute | Value | Line |
|---|---|---|
| `__version__` | `'1.0.0'` | 15 |
| `HOME`, `USER`, `DECKY_VERSION`, `DECKY_USER`, `DECKY_USER_HOME`, `DECKY_HOME`, `DECKY_PLUGIN_SETTINGS_DIR`, `DECKY_PLUGIN_RUNTIME_DIR`, `DECKY_PLUGIN_LOG_DIR`, `DECKY_PLUGIN_DIR`, `DECKY_PLUGIN_NAME`, `DECKY_PLUGIN_VERSION`, `DECKY_PLUGIN_AUTHOR` | `os.getenv(name, "")` | 28-121 |
| `DECKY_PLUGIN_LOG` | `$DECKY_PLUGIN_LOG_DIR/<YYYY-mm-dd HH.MM.SS>.log` (time at import) | 123-124 |
| `migrate_any(target_dir, *paths) -> dict[str,str]` | per path: `sh -c 'mkdir -p "$3"; tar -cf - -C "$1" "$2" \| tar -xf - -C "$3" && rm -rf "$4"'`; missing path maps to `""`; directories map to `target_dir` | 136-159 |
| `migrate_settings` / `migrate_runtime` / `migrate_logs` | `migrate_any` into the respective dir | 162-192 |
| `logger` | root logger, level INFO | 208-213 |
| `emit(event, *args)` | async; replaced at runtime by the socket implementation (2.7) | 220-225, `sandboxed_plugin.py:99-107` |

Logging set-up runs at import (the loader imports the module itself, so it always runs, `sandboxed_plugin.py:98`): delete all but the 4 newest `*.log` in the log dir (by mtime, before the new file is created, so up to 5 remain), `logging.basicConfig(filename=DECKY_PLUGIN_LOG, format='[%(asctime)s][%(levelname)s]: %(message)s', force=True)`, then a `StreamHandler()` is added; it writes to **stderr**, not stdout as the comment says [undocumented] (`decky.py:199-213`). `force=True` replaces the root handlers inherited from the loader. Plugin `print()` and the stream handler go to the loader's inherited stdout/stderr, i.e. the journal of `plugin_loader.service`.

### 2.5 Lifecycle hooks and call conventions

`backend/decky_loader/plugin/sandboxed_plugin.py:118-133,146-190`:

| api_version | Plugin object | Hook/method call |
|---|---|---|
| `0` (or absent) | the **class** `module.Plugin` (never instantiated) | `fn(Plugin, …)`: class passed as `self`; RPC args as kwargs |
| `>= 1` | `module.Plugin()` instance | `fn(…)`; RPC args positional |

Order and timing in the child:

1. `_migration` (if present): **awaited** (`run_until_complete`) before anything else.
2. `_main` (if present): scheduled as a task, **not awaited**; it runs concurrently with RPC handling.
3. RPC socket server started (task scheduled after `_main`). Calls can arrive while `_main` is still running.
4. `loop.run_forever()`.
5. On SIGTERM/SIGINT: `_unload` awaited; then `_uninstall` awaited if an uninstall message arrived earlier (2.8). Exceptions in either are logged and swallowed. `shutdown` runs once (`shutdown_running` guard); then `loop.stop` and `sys.exit(0)`. The `_main` task is not cancelled explicitly [undocumented].

All hooks and RPC methods must be coroutine functions (they are awaited; `sandboxed_plugin.py:125-132,205,210`).

### 2.6 Loader ↔ plugin socket protocol

Transport: Unix stream socket at `/tmp/plugin_socket_<time.time()>` (TCP `127.0.0.1:<random 40000-59999>` on Windows); the child is the server, the loader is the client; one connection per plugin; newline-delimited UTF-8 JSON; stream limit 1 MiB with oversize lines read in chunks (`backend/decky_loader/localplatform/localsocket.py:7-166`). The client connects lazily with 10 tries 2 s apart, retried by the listener loop (`localsocket.py:33-45`, `plugin/plugin.py:91-112`).

| Direction | Message | Source |
|---|---|---|
| loader → plugin | `{"type":0,"method":m,"args":[…],"id":"<uuid4>"}` | `backend/decky_loader/plugin/plugin.py:128-137` |
| loader → plugin (legacy) | `{"type":0,"method":m,"args":{kwargs},"id":"<uuid4>","legacy":true}` | `plugin/plugin.py:114-126` |
| loader → plugin | `{"uninstall": true}` (no id, no reply) | `plugin/plugin.py:156-159`, `sandboxed_plugin.py:195-197` |
| plugin → loader | `{"type":1,"res":<value or str(exception)>,"success":bool,"id":…}` | `sandboxed_plugin.py:199-214` |
| plugin → loader | `{"type":2,"event":name,"args":[…]}` | `sandboxed_plugin.py:99-104` |

Each incoming line is handled in its own task: calls run concurrently and replies may come out of order (`localsocket.py:116-126`). Loader matches replies by id; there is **no timeout** on a call (`plugin/messages.py:39-45`).

Errors and edge cases:

- Plugin method raises → `{"success":false,"res":str(e)}` → loader raises `Exception(str(e))` (`messages.py:43-44`).
- Return value not JSON-serialisable → `dumps` raises outside the `try`, no reply is written, the frontend promise **never settles** [undocumented] (`sandboxed_plugin.py:211-214`, `localsocket.py:120-123`).
- Method missing → `AttributeError` message string, e.g. `'Plugin' object has no attribute 'x'` (`sandboxed_plugin.py:210`).
- Modern call on api_version 0: `"api_version 1 or newer is required to call methods with index-based arguments"`; legacy call on api_version ≥1: `"Legacy methods may not be used on api_version > 0"` (`sandboxed_plugin.py:202-208`).
- `emit` before the loader has connected (e.g. early in `_main`) is **silently dropped** (`write_single_line_server` returns when no client yet) [undocumented] (`localsocket.py:111-114`).
- Plugin stopped while calls are pending → each pending call fails with `PluginStopped`, which the WS router turns into `DISCARD` (3.3) (`plugin/plugin.py:101-110`, `wsrouter.py:72-73`).

### 2.7 Events to the frontend

`decky.emit(event, *args)` → socket EVENT → `ws.emit("loader/plugin_event", {"plugin": <name>, "event": event, "args": [...]})` (`backend/decky_loader/loader.py:168-170`) → frontend dispatches to listeners registered with `addEventListener` for that plugin, calling `listener(...args)`; plugins with no `connect()` registration get a warning only (`frontend/src/plugin-loader.tsx:819-838`).

### 2.8 Stop sequence (`PluginWrapper.stop(uninstall=False)`)

`backend/decky_loader/plugin/plugin.py:147-191`:

1. Passive → return.
2. `uninstall=True`: write `{"uninstall":true}` with a 1 s timeout.
3. `Process.terminate()` (SIGTERM) immediately; the uninstall line may still be in flight, so `_uninstall` running is not strictly guaranteed [undocumented].
4. Cancel the response listener (closes the socket, fails pending calls).
5. Poll `is_alive()` every 0.1 s; after 5 s send SIGKILL (logged `still alive 5 seconds after stop request!`), keep polling until dead.

Callers: uninstall/update (`uninstall=True`), disable, enable, re-import, reload and loader shutdown (all plugins in parallel, `loader.py:105-106`).

### 2.9 Reload and hot reload

| Trigger | Effect | Source |
|---|---|---|
| `loader/reload_plugin(name)` | queue `(main.py, folder)` → `import_plugin` with `refresh=False`: stop + restart backend, emit `loader/import_plugin` | `backend/decky_loader/loader.py:206-209,235-238` |
| File watcher (watchdog, recursive on plugins root), enabled 10 s after start; `LIVE_RELOAD` defaults to `"1"` and the service does not set it, so it is **on in production** [undocumented] | any created/modified file whose path matches `^.*?dist\/index\.js$` or `^.*?main\.py$` (also nested ones, e.g. inside `py_modules`), outside `__pycache__`, in a folder with plugin.json → `import_plugin(refresh=True)` | `backend/decky_loader/loader.py:27-69,84-90,108-117`, `localplatform/localplatform.py:41-42` |
| `refresh=True` without `"debug"` flag | log `already loaded and has requested to not be re-loaded`, nothing happens | `backend/decky_loader/loader.py:177-180` |
| Watcher disabled | during install/uninstall and at shutdown | `browser.py:140-141,191-192,305-306`, `loader.py:119-122` |

`import_plugin` for a name already loaded stops the old instance first; for a name in `disabled_plugins` it only registers the plugin as disabled (no process, no event) (`loader.py:166-193`). Frontend-side, `loader/import_plugin` reloads the bundle (4.3).

### 2.10 Enable / disable

- `utilities/disable_plugin(name)`: add to `disabled_plugins`, stop backend, emit `loader/disable_plugin(name)` (frontend calls `onDismount`). No-op if already listed. The in-memory `disabled` flag is not updated, so `loader/get_plugins` reports `disabled:false` until restart [undocumented] (`backend/decky_loader/utilities.py:484-491`).
- `utilities/enable_plugin(name)`: stop if alive, drop, `sleep(1)`, remove from `disabled_plugins`, `import_plugin` (`utilities.py:493-511`).
- `utilities/set_all_plugins_disabled()`: only writes the setting; takes effect at next start (`utilities.py:513-520`).

---

## 3. Server

### 3.1 Process and HTTP

| Item | Contract | Source |
|---|---|---|
| Bind | `SERVER_HOST` (default `127.0.0.1`), `SERVER_PORT` (default `1337`); frontend hard-codes `127.0.0.1:1337`, injected script uses `localhost:1337` | `backend/decky_loader/localplatform/localplatform.py:35-39`, `frontend/src/index.ts:24`, `helpers.py:56-57` |
| Shutdown | aiohttp `shutdown_timeout=40`, signals handled | `backend/decky_loader/main.py:264-265` |
| Auth token | random UUID4 per loader start; `GET /auth/token` returns it as text, no auth required | `backend/decky_loader/helpers.py:22,34-35`, `main.py:99,176-177` |
| Auth middleware | request passes if method is OPTIONS, header `X-Decky-Auth == token`, or path is whitelisted (below); else `403 Forbidden` (text) | `backend/decky_loader/helpers.py:37-54` |
| CORS | origin `https://steamloopback.host`, credentials, all headers allowed and exposed; applied to every route except `/static` | `backend/decky_loader/main.py:67-73,101-103` |

Auth whitelist (`helpers.py:41-51`): `/auth/token`, prefixes `/plugins/load_main/`, `/static/`, `/steam_resource/`, `/frontend/`, paths `/fetch`, `/ws`, regexes `^/plugins/.*/assets/.*`, `^/plugins/.*/data/.*`, `^/plugins/.*/dist/.*`. `/plugins/load_main/` and `/steam_resource/` have no routes any more.

| Route | Auth | Behaviour | Source |
|---|---|---|---|
| `GET /auth/token` | none | token text | `main.py:99` |
| `GET /ws?auth=<token>` | query param; mismatch → 403 text; missing param → 500 | WebSocket router (3.2) | `wsrouter.py:45-47,80-83` |
| `GET /frontend/{path}` | none | file from bundled `static/`, `Cache-Control: no-cache` | `loader.py:124-126` |
| `GET /static/{path}` | none | aiohttp static of the same dir, no CORS | `main.py:103` |
| `GET /locales/{lang}` | header (not whitelisted) | bundled locale JSON or `{}` | `loader.py:128-135` |
| `GET /plugins/{name}/frontend_bundle` | **header required** | `dist/index.js` as `application/javascript` | `loader.py:160-164` |
| `GET /plugins/{name}/dist/{path}` | none | file from `<plugin>/dist/`, no-cache | `loader.py:141-145` |
| `GET /plugins/{name}/assets/{path}` | none | file from `<plugin>/dist/assets/` | `loader.py:147-151` |
| `GET /plugins/{name}/data/{path}` | none | file from `~/homebrew/data/<folder>/` | `loader.py:153-158` |
| `POST /methods/{method}` | header | legacy utility call, JSON body = kwargs (invalid JSON → `{}`); reply `{"result":…, "success":bool}` | `utilities.py:87-109` |
| `GET/POST/PUT/DELETE/PATCH/HEAD /fetch?auth=<token>&fetch_url=<url>` | query param | streaming HTTP proxy (3.5) | `utilities.py:91-92,147-216` |

`{name}` is the plugin name; unknown name → `KeyError` → HTTP 500 (`loader.py:142,148,154,161`).

### 3.2 WebSocket protocol

Message types (`backend/decky_loader/wsrouter.py:14-25`, `frontend/src/wsrouter.ts:9-82`):

| type | Name | Direction | Shape |
|---|---|---|---|
| -1 | ERROR | B→F | `{type, id, error}` |
| 0 | CALL | F→B | `{type, id:int, route:str, args:[…]}` |
| 1 | REPLY | B→F | `{type, id, result}` |
| 2 | DISCARD | B→F | `{type, id}` |
| 3 | RECEIVED_RESPONSE | F→B | `{type, id}` |
| 4 | FULL_SYNC | F→B | `{type, messages:[CALL…]}` |
| 5 | EVENT | B→F | `{type, event:str, args:[…]}` |

Rules:

- Only **one** frontend socket: a new connection closes the previous one (`wsrouter.py:89-96`).
- A text frame equal to `close` ends the connection (`wsrouter.py:103-105`).
- Routes are called as `route(*args)`; keyword arguments are not supported (`wsrouter.py:70`).
- Every call id is recorded; the reply is cached until the frontend acks with RECEIVED_RESPONSE. A repeated CALL with a known id re-sends the cached reply or waits (`wsrouter.py:49-60,127-152`).
- On (re)connect the frontend sends FULL_SYNC with all unresolved calls; the backend replays/handles them and drops every other cached id (`wsrouter.py:154-163`, `frontend/src/wsrouter.ts:107-115`).
- Frontend reconnects 5 s after `close` (`frontend/src/wsrouter.ts:230-234`); ids are a per-page counter from 1.
- Events and replies without a socket are dropped with a warning, except cached replies (`wsrouter.py:57-60`).
- Unknown route: ERROR `{"error":"Route <r> does not exist.","name":"RouteNotFoundError","traceback":null}` (`wsrouter.py:145-148`).
- Route exception: ERROR `{"name":<class name>,"message":str(e),"traceback":format_exc()}` (`wsrouter.py:74-76`). The frontend builds `PyError(error.name, error.error, error.traceback)`, so for exceptions the JS `message` is **empty**; name is `"Python <ClassName>"` and the text is only in `stack`/`pythonTraceback` [undocumented] (`frontend/src/wsrouter.ts:60-73,164-170`).
- `PluginStopped` → DISCARD; frontend deletes the call **without settling the promise** (`wsrouter.py:72-73`, `frontend/src/wsrouter.ts:175-186`) [undocumented].

### 3.3 WebSocket routes

`loader/*` (`backend/decky_loader/loader.py:100-103`):

| Route | Args | Returns / effect | Source |
|---|---|---|---|
| `loader/get_plugins` | – | `[{name, version, load_type, disabled}]`, dict insertion order | `loader.py:137-139` |
| `loader/reload_plugin` | `name` | queues backend reload (2.9) | `loader.py:235-238` |
| `loader/call_plugin_method` | `name, method, *args` | plugin result; method starting `_` → `RuntimeError("Plugin <display> tried to call private method <m>")`; failures logged and re-raised as ERROR; passive → `RuntimeError("This plugin is passive (aka does not implement main.py)")` | `loader.py:224-233`, `plugin/plugin.py:128-131` |
| `loader/call_legacy_plugin_method` | `name, method, kwargs` | **always REPLY** `{"result": value or str(e), "success": bool}` | `loader.py:211-222` |

`<display>` = `name (v<version>)` or `name` (`plugin/plugin.py:84-89`).

`utilities/*` (`backend/decky_loader/utilities.py:59-85`):

| Route | Args | Returns / effect |
|---|---|---|
| `utilities/ping` | `**kwargs` | `"pong"` (:228) |
| `utilities/settings/get` | `key, default` | loader setting (6.1) (:286) |
| `utilities/settings/set` | `key, value` | writes loader.json, returns `null` (:289) |
| `utilities/install_plugin` | `artifact, name, version, hash, install_type` | prompt (1.5) (:123) |
| `utilities/install_plugins` | `[{artifact,name,version,hash,install_type}]` | multi prompt (:132) |
| `utilities/confirm_plugin_install` | `request_id` | runs install(s); resolves after install finishes (:137) |
| `utilities/cancel_plugin_install` | `request_id` | drops request (:140) |
| `utilities/uninstall_plugin` | `name` | 1.6 (:143) |
| `utilities/execute_in_tab` | `tab_title, run_async, code` | `{"success":true,"result":value}` / `{"success":false,"result":<CDP result>}`; on exception returns the exception object, which is not JSON-serialisable [undocumented] (:231-249) |
| `utilities/inject_css_into_tab` | `tab_title, css` | new `<style id=uuid>` in `document.head`, CSS inserted inside a JS template literal without escaping; returns id (:251-267) |
| `utilities/remove_css_from_tab` | `tab_title, css_id` | removes that `<style>` (:269-284) |
| `utilities/allow_remote_debugging` / `disallow_remote_debugging` | – | start/stop `steam-web-debug-portforward.service`, `true` (:292-298) |
| `utilities/start_ssh`, `utilities/stop_ssh` | – | **both mapped to `allow_remote_debugging`**; `sshd` is never touched [undocumented] (:72-73) |
| `utilities/filepicker_ls` | `path=None(home), include_files=True, include_folders=True, include_ext=None, include_hidden=False, order_by="name_desc", filter_for=None, page=1, max=1000` | `{realpath, files:[{isdir,name,realpath,size,modified,created}], total}`; folders first; `filter_for` is a regex, falls back to substring (:315-398) |
| `utilities/enable_rdt` / `disable_rdt` | – | React DevTools via `developer.rdt.ip:8097` (:427-473) |
| `utilities/get_tab_id` | `title` | CDP tab id (:481) |
| `utilities/get_user_info` | – | `{"username", "path"}` of host user (:475) |
| `utilities/http_request` | `method, url, extra_opts={}, timeout=None` | `{"status", "headers", "body"(text)}` (:218-226) |
| `utilities/restart_webhelper` | – | `killall -s SIGTERM steamwebhelper` (:312) |
| `utilities/close_cef_socket` | – | lsof + gdb `close(fd)` on port 8080 listener, if `USE_CEF_CLOSE_WORKAROUND` (default on) and root (:308, `localplatformlinux.py:309-338`) |
| `utilities/_call_legacy_utility` | `method, kwargs` | `{"result","success"}` over the legacy table (:111-121) |
| `utilities/enable_plugin`, `disable_plugin`, `set_all_plugins_disabled` | `name` / – | 2.10 |

Legacy utility table (`/methods/*` and `_call_legacy_utility`, `utilities.py:39-50`): `ping`, `http_request`, `execute_in_tab`, `inject_css_into_tab`, `remove_css_from_tab`, `set_setting`, `get_setting`, `filepicker_ls`, `get_tab_id`, `get_user_info`.

`updater/*` (`backend/decky_loader/updater.py:56-62`): `get_version_info` → `{current, repo, gitBranch, gitPR, remote, all, updatable, supported}` (:97-107); `check_for_updates` (6.4); `do_restart` (`systemctl daemon-reload` + `restart plugin_loader --no-block`); `do_shutdown` (`stop plugin_loader`); `do_update`; `get_testing_versions`; `download_testing_version(pr_id, sha)` (6.3).

`instrumentation/resolve_scope(object_key)` (`backend/decky_loader/instrumentation.py:15,20-21`): see 5.3.

### 3.4 Events emitted to the frontend

| Event | Args | Source |
|---|---|---|
| `loader/import_plugin` | `name, version, load_type, true, 15000` | `loader.py:195-196` |
| `loader/unload_plugin` | `name` | `browser.py:149` |
| `loader/disable_plugin` | `name` | `utilities.py:491` |
| `loader/plugin_event` | `{plugin, event, args}` | `loader.py:168-170` |
| `loader/add_plugin_install_prompt` | `name, version, request_id, hash, install_type` | `browser.py:313` |
| `loader/add_multiple_plugins_install_prompt` | `request_id, requests` | `browser.py:319` |
| `loader/plugin_download_start` / `_finish` | `name` | `browser.py:174,307` |
| `loader/plugin_download_info` | `percent, i18n_key` | `browser.py:175-282` |
| `loader/notify_updates` | – | `updater.py:136` |
| `updater/update_download_percentage` | `int` | `updater.py:205` |
| `updater/finish_download` | – | `updater.py:229` |

### 3.5 `/fetch` proxy (`fetchNoCors`, `getExternalResourceURL`)

`backend/decky_loader/utilities.py:147-216`: URL from `fetch_url` (URL-decoded); copies request headers, sets `User-Agent: Decky/<version> (https://decky.xyz)`; drops `Host, Origin, Sec-Fetch-Site, Sec-Fetch-Mode, Sec-Fetch-Dest`; drops names listed in `X-Decky-Fetch-Excluded-Headers` (split on `", "`); `X-Decky-Header-<N>: v` becomes `<N>: v`; then removes every header matching `X-Decky-(.*)`. Body forwarded; no auto-decompress; response streamed with upstream status/headers minus upstream `Access-Control-Allow-Origin/-Credentials/-Expose-Headers` (CORS re-added by the loader). Chunked upstream → chunked response.

Frontend side (`frontend/src/plugin-loader.tsx:706-731`): `getExternalResourceURL(url)` = `http://127.0.0.1:1337/fetch?auth=<token>&fetch_url=<encodeURIComponent(url)>`; `fetchNoCors(url, init)` prefixes every `init.headers` key with `X-Decky-Header-`, adds `X-Decky-Fetch-Excluded-Headers` from `init.excludedHeaders`, forces `credentials:'include'`. Only object-style headers are supported.

---

## 4. Frontend contract

### 4.1 Boot sequence and globals

`frontend/src/index.ts:20-84`, `frontend/src/start.tsx:15-47`:

1. `window.deckyAuthToken` = `fetch('http://127.0.0.1:1337/auth/token')`.
2. `window.DeckyBackend = new WSRouter()`; connect.
3. Busy-wait until `App.BFinishedInitBeforeLogin()` or `App.BFinishedInitStageOne()` is true.
4. `window._deckyModuleResolverInternals = {scopes: Map, scopedObjects: Map}`; `DFLModules.initModules(resolveModuleScope)`.
5. `window.DFLModules` = `@decky/ui/dist/module-system`; `window.SP_REACT` = module with `Component && PureComponent && useLayoutEffect`; `window.SP_REACTDOM` = module with `createPortal && createRoot` (fallback: `createPortal && __DOM_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE`); `window.SP_JSX` = module with `jsx && jsxs` or a synthetic `{jsx, jsxs: jsx, Fragment: SP_REACT.Fragment}`.
6. `window.DFL` = the loader's bundled `@decky/ui` module namespace.
7. `start.tsx`: i18n (`/locales/<lng>.json`), old `DeckyPluginLoader.dismountAll()` + `deinit()` if present, then `window.DeckyPluginLoader = new PluginLoader()` and `.init()`.

Plugin bundles reference `SP_REACT`, `SP_JSX`, `SP_REACTDOM` and `DFL` as bare globals (rollup externals of `react`, `react/jsx-runtime`, `react-dom`, `@decky/ui`; same mapping as `frontend/rollup.config.js:24-32`). `@decky/ui` itself needs `window.SP_REACT`, `window.SP_REACTDOM.version` and `window.SP_JSX` (`DFL:utils/react/fc.ts:47-93`, `DFL:utils/react/react.ts:41-42`).

| Global | Set by | Notes |
|---|---|---|
| `deckyHasLoaded` | injected script | re-injection guard (5.2) |
| `deckyAuthToken` | `index.ts:24` | token string |
| `DeckyBackend` | `index.ts:26` | `WSRouter`: `call(route, ...args)`, `callable(route)`, `addEventListener(event, fn)` (returns fn), `removeEventListener`, `connect`, `runningCalls`, `eventListeners`, `ws`, `reqId` (`frontend/src/wsrouter.ts:92-245`) |
| `DeckyPluginLoader` | `start.tsx:45` | 4.4 |
| `DFL`, `DFLModules`, `SP_REACT`, `SP_REACTDOM`, `SP_JSX` | `index.ts:60-81` | as above |
| `_deckyModuleResolverInternals` | `index.ts:38-41` | used by instrumentation (5.3) |
| `__DECKY_SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED_deckyLoaderAPIInit` | `plugin-loader.tsx:756` | `@decky/api` entry point (4.5) |
| `deckyHasConnectedRDT` | RDT script | developer mode only (`utilities.py:438-439`) |

### 4.2 Plugin list load

`frontend/src/plugin-loader.tsx:194-266`: after `utilities/get_user_info` (stored as settings `user_info.user_name` / `user_info.user_home`) and `updater/get_version_info`, the loader waits for the first `SteamClient.UI. RegisterForUIModeChanged` callback; in GamePad mode it polls `findSP()` every 100 ms; then `loader/get_plugins`. Disabled plugins are only recorded; others are imported in parallel **without timeout and without the reload queue**. A plugin update check follows (and again 30 s after init, `plugin-loader.tsx:202-203`).

### 4.3 Bundle formats

| load_type | How loaded | Source |
|---|---|---|
| `1` ESMODULE_V1 | `import("http://127.0.0.1:1337/plugins/<name>/dist/index.js?t=<Date.now()>")`; `<name>` is interpolated **without URL encoding** [undocumented]; then `exports.default()` is called **with no arguments** | `frontend/src/plugin-loader.tsx:523-543` |
| `0` LEGACY_EVAL_IIFE | `fetch(".../plugins/<name>/frontend_bundle", {credentials:'include', headers:{'X-Decky-Auth': token}})`, then `eval(text + "\n//# sourceURL=decky://decky/legacy_plugin/<encodeURIComponent(name)>/index.js")`; the eval result must be a function, called with the legacy `serverAPI` (4.6) | `frontend/src/plugin-loader.tsx:545-578` |

The returned object is spread, then `name`, `version` and `loadType` are overwritten by the loader values (`plugin-loader.tsx:537-542,571-576`). Loading via `loader/import_plugin` goes through a single-flight queue (`reloadLock`), unloads the previous instance first (calling its `onDismount`), and applies the 15 s timeout; a timeout error is re-thrown, while any other load error produces a placeholder plugin (error panel + `FaExclamationCircle` icon) and a toast (`plugin-loader.tsx:470-507,583-628`). If the SP window disappears right after a load, the loader calls `utilities/restart_webhelper` (`plugin-loader.tsx:633-637`).

`definePlugin` return shape (`frontend/src/plugin.ts:7-16`, `API:src/types.ts:87-97`):

| Field | Use | Source |
|---|---|---|
| `name` | overwritten by plugin.json name | `plugin-loader.tsx:539` |
| `icon` | QAM list icon | `frontend/src/components/PluginView.tsx:86-90` |
| `content` | panel; plugins **without `content` are not listed** in the QAM | `PluginView.tsx:43,64` |
| `titleView` | replaces the title bar text when the plugin is open | `frontend/src/components/TitleView.tsx:60` |
| `alwaysRender` | keep `content` mounted when the QAM is hidden | `PluginView.tsx:64` |
| `onDismount()` | called on unload, disable, uninstall, reload and loader re-init (`dismountAll`) | `plugin-loader.tsx:409-414,450-468` |
| `title` | not read by the loader | – |

Error attribution for the crash screen parses stack traces for `http://(localhost|127.0.0.1):1337/plugins/<name>/`, `decky://decky/plugin/<name>/` (source maps) and `decky://decky/legacy_plugin/<name>/index.js`, then offers disable / uninstall of that name (`frontend/src/utils/errors.ts:3-51`, `frontend/src/components/DeckyErrorBoundary.tsx:57,255-301`).

### 4.4 `window.DeckyPluginLoader`

Class `PluginLoader` (`frontend/src/plugin-loader.tsx:72-868`). Public members: `errorBoundaryHook`, `routerHook`, `toaster`, `frozenPluginsService`, `hiddenPluginsService`, `notificationService`, `getUserInfo()`, `updateVersion()`, `notifyUpdates()`, `checkPluginUpdates()`, `notifyPluginUpdates()`, `addPluginInstallPrompt()`, `addMultiplePluginsInstallPrompt()`, `uninstallPlugin(name,title,buttonText,description)` (modal), `disablePlugin(…)` (modal), `hasPlugin(name)`, `dismountAll()`, `init()`, `deinit()`, `doDisablePlugin(name)`, `unloadPlugin(name, skipStateUpdate)`, `importPlugin(name, version?, loadType=1, useQueue=true, timeoutMS?)`, `callServerMethod(name, args)`, `openFilePickerLegacy()`, `openFilePicker()`, `getExternalResourceURL()`, `fetchNoCors()`, `legacyFetchNoCors()`, `initPluginBackendAPI()`, `pluginEventListener`, `createLegacyPluginAPI()`.

TypeScript-private but reachable at runtime, and **used by existing plugins** [undocumented]: `deckyState` (`DeckyState`: `publicState()` → `{plugins, disabledPlugins, installedPlugins, pluginOrder, sortPlugins, frozenPlugins, hiddenPlugins, activePlugin, updates: Map<name,{name,hash,artifact}>|null, hasLoaderUpdate, isLoaderUpdating, versionInfo, notificationSettings, userInfo}`, setters `setUpdates`, `setPlugins`, …; `frontend/src/components/ DeckyState.tsx:8-137`), plus `plugins`, `tabsHook`, `vrDashboardBarHook`, `pluginEventListeners`.

Observed in my 10 plugins (built bundles): `window.DeckyBackend.call` with `utilities/settings/get` (`store`, `store-url`), `utilities/settings/set`, `utilities/install_plugin("file://…", name, version, sha256, 2)`; `window.DeckyPluginLoader.deckyState.publicState()` and monkey-patching `deckyState.setUpdates`.

### 4.5 `@decky/api` → loader mapping

`API:dist/index.js:1-41` reads `@decky/manifest` (plugin.json bundled at build time), then calls `connect(3, manifest.name)` (falls back to `connect(1, …)` if that throws). The loader returns (`frontend/src/plugin-loader.tsx:756-816`; versions outside 1–3 only warn):

| `@decky/api` export | Loader implementation |
|---|---|
| `call(method, ...args)` / `callable(method)` | WS `loader/call_plugin_method(manifest.name, method, ...args)` |
| `addEventListener(event, fn)` / `removeEventListener` | per-plugin map fed by `loader/plugin_event`; registered under `manifest.name` |
| `openFilePicker(select, startPath, includeFiles?, includeFolders?, filter?, extensions?, showHidden?, allowAllFiles?, max?)` | modal; resolves `{path, realpath}`, rejects `'User canceled'` |
| `executeInTab`, `injectCssIntoTab`, `removeCssFromTab` | `utilities/execute_in_tab`, `utilities/inject_css_into_tab`, `utilities/remove_css_from_tab` |
| `fetchNoCors`, `getExternalResourceURL` | 3.5 |
| `routerHook` | `addRoute(path, component, props)`, `addPatch(path, patch)` (returns patch), `removePatch`, `removeRoute`, `addGlobalComponent(name, FC)`, `removeGlobalComponent` (`frontend/src/hooks/router.tsx:317-339`) |
| `toaster` | `toast(data)` → `{data, dismiss()}`; defaults `sound=6, playSound=true, showToast=true, timestamp=now, showNewIndicator=true, duration=5000, eType=31`; `expiration` auto-removes; posted through `window.NotificationStore.ProcessNotification` (`frontend/src/hooks/toaster.tsx:50-121`) |
| `useQuickAccessVisible` | API ≥2 |
| `tabsHook` | API ≥3: `add(tab)`, `removeById(id)`, `addPatch(id, patch)`, `removePatch` (`frontend/src/hooks/tabs.tsx:102-116`) |
| `definePlugin(fn)` | pure wrapper, no loader involvement |

`api._version` is set to 1, 2 or 3 (`plugin-loader.tsx:799-810`). Because routing uses `manifest.name`, the plugin.json bundled into `dist/index.js` must carry the same `name` as the installed plugin.json [undocumented].

### 4.6 Legacy `serverAPI` (LEGACY_EVAL_IIFE)

`frontend/src/plugin-loader.tsx:840-867`: `routerHook`, `toaster`, `callServerMethod(name, kwargs)` → `utilities/_call_legacy_utility`; `callPluginMethod(method, kwargs)` → `loader/call_legacy_plugin_method` (returns `{success, result}`); `openFilePicker(startPath, selectFiles?, regex?)`; `openFilePickerV2` (= modern); `fetchNoCors(url, request)` → `utilities/http_request(method default "POST", url, {headers, …request, data: body})` returning `{success, result:{status, headers, body}}` or `{success:false, result: String(e)}`; `executeInTab`, `injectCssIntoTab`, `removeCssFromTab`.

---

## 5. Injection into Steam

### 5.1 CDP connection

| Item | Contract | Source |
|---|---|---|
| Endpoint | `http://localhost:8080/json`, 3 s timeout; connection refused → retry every 5 s; reset/timeout → retry after 1 s | `backend/decky_loader/injector.py:13,442-468` |
| Target tab | URL contains `https://steamloopback.host/routes/` or `https://steamloopback.host/index.html`, **and** title in `SharedJSContext`, `Steam Shared Context presented by Valve™`, `Steam`, `SP` | `injector.py:485-497` |
| No tab | `ValueError`; retried every 5 s | `main.py:192-208` |
| Session | one CDP WebSocket kept open; `Page.enable`; listens for events | `main.py:209-213`, `injector.py:127-133` |
| Named tabs for utilities | `get_tab(title)`: first tab whose CDP `title` equals the argument | `injector.py:471-476` |

### 5.2 Injected script and re-injection

Expression (`backend/decky_loader/helpers.py:56-57`), evaluated with `Runtime.evaluate`, `userGesture:true`: if `window.deckyHasLoaded` → `setTimeout(() => SteamClient.Browser.RestartJSContext(), 100)`; else set `deckyHasLoaded = true` and `import('http://localhost:1337/frontend/<index.js|fallback.js>?v=<loader version>')`. DeckyReloaded repeats an import that did not load up to twice, with `&try=<n>` added.

| Event | Behaviour | Source |
|---|---|---|
| First connect, Linux, `deckyHasLoaded` already set (loader restarted while Steam runs) | **`killall -s SIGTERM steamwebhelper`**, close socket, wait for the new tab [undocumented] | `main.py:249-254`, `localplatformlinux.py:232-236` |
| `Page.domContentEventFired` and no `deckyHasLoaded` | inject again (JS context reload) | `main.py:216-218` |
| `Inspector.detached` | close socket, reconnect loop | `main.py:219-225` |
| Socket closed (Steam exit/crash) | `handle_crash`, reconnect loop | `main.py:226-237` |
| Crash counting | crashes less than 60 s apart increment a counter, otherwise reset; >4 → stop service and `exit(0)` | `main.py:105-120` |
| Counter ≥3 at injection | inject `fallback.js` instead, then set `reinject=False`, sleep 1 s and stop the loader service | `main.py:255-259` |

Frontend self-protection: if the SP window vanishes within 5 s of plugin loading, `utilities/restart_webhelper` (`frontend/src/plugin-loader.tsx:215-223`). On `SteamClient.User.RegisterForShutdownStart` the frontend calls `utilities/close_cef_socket` (`frontend/src/steamfixes/socket.ts:1-16`).

### 5.3 Module scope instrumentation

`@decky/ui` resolves Steam's Vite module scopes through the loader: JS stores an object in `_deckyModuleResolverInternals.scopedObjects[id]` and calls `instrumentation/resolve_scope(id)`; the backend evaluates it over the kept CDP session, reads `[[Scopes]]` with `Runtime.getProperties`, picks the `Module` scope and writes it back into `_deckyModuleResolverInternals.scopes[id]` via `Runtime.callFunctionOn` (`backend/decky_loader/injector.py:387-436`, `frontend/src/index.ts:37-61`, `DFL:module-system.ts:132-144`). Without this route `@decky/ui` lookups (and so the globals in 4.1) fail.

---

## 6. Files, settings, services, network

### 6.1 Loader settings (`$PRIVILEGED_PATH/settings/loader.json`)

`SettingsManager` (`backend/decky_loader/settings.py:10-60`): JSON, `indent=4`, `ensure_ascii=False`, rewritten on every `setSetting`. On construction: create dir, **move every `*.json` from the Homebrew root into the settings dir** [undocumented] (:23-27), chown dir, create file if missing (empty file). A read error is only printed; settings stay `{}` and the next write **replaces the unreadable file** [undocumented] (:43-49). Plugins using `SettingsManager` from `settings` get the same behaviour for their own file.

| Key | Type / values | Written by |
|---|---|---|
| `pluginOrder` | `[name]`; default = load order at first start | `main.py:179-185`, `browser.py:291-294`, plugin list UI |
| `disabled_plugins` | `[name]` | `utilities.py:484-520` |
| `frozenPlugins` | `[name]` (no update prompts) | `frontend/src/frozen-plugins-service.tsx:14-47` |
| `hiddenPlugins` | `[name]` | `frontend/src/hidden-plugins-service.tsx:13-32` |
| `store` | `0` default, `1` testing, `2` custom | `frontend/src/store.tsx:57-86` |
| `store-url` | string, custom store base URL | `frontend/src/components/settings/pages/general/StoreSelect.tsx:16` |
| `branch` | `0` stable, `1` prerelease (`2` testing in code paths); auto-set from version when absent | `updater.py:65-78` |
| `cef_forward` | bool; starts/stops `steam-web-debug-portforward.service` at loader start | `main.py:87-93` |
| `sortPlugins` | bool | `plugin-loader.tsx:428` |
| `notificationSettings` | object (`deckyUpdates`, `pluginUpdates`) | `frontend/src/notification-service.tsx:38` |
| `developer.enabled`, `developer.valve_internal`, `developer.rdt.enabled`, `developer.rdt.ip`, `developer.warn.third_party`, `store_select.warn.third_party` | bool / string | settings pages |
| `user_info.user_name`, `user_info.user_home` | written at every frontend start | `plugin-loader.tsx:281-285` |

`utilities/settings/get|set` give any plugin read/write access to all of these keys.

### 6.2 Directories

`~/homebrew/{plugins, settings, settings/<folder>, data, data/<folder>, logs, logs/<folder>, services}`; `services/` holds `PluginLoader`, `.loader.version`, `.systemd/plugin_loader.service` (`backend/decky_loader/updater.py:184-230, 265-282`, `dist/plugin_loader-release.service:10-11`). Loader logs go to stdout/stderr (journal), format `[%(module)s][%(levelname)s]: %(message)s`, level from `LOG_LEVEL` (`main.py:42-45`, `localplatform/localplatform.py:50-53`).

### 6.3 Service and self-update

Service `plugin_loader` (`dist/plugin_loader-release.service:1-16`): `User=root`, `Restart=always`, `KillMode=process` (only the main PID is killed on stop timeout), `TimeoutStopSec=15` (shorter than the 40 s aiohttp shutdown and the per-plugin 5 s+ stop), `WorkingDirectory=${HOMEBREW_FOLDER}/services`.

Environment knobs: `PRIVILEGED_PATH`, `UNPRIVILEGED_PATH`, `UNPRIVILEGED_USER`, `PLUGIN_PATH`, `CHOWN_PLUGIN_PATH`, `SERVER_HOST`, `SERVER_PORT`, `LIVE_RELOAD`, `KEEP_SYSTEMD_SERVICE`, `USE_CEF_CLOSE_WORKAROUND`, `LOG_LEVEL`, `LINUX_SERVICE_MANAGER` (systemd/openrc/other = stubbed), `DECKY_REPO`, `DECKY_BRANCH`, `DECKY_PR`, `DECKY_NOCONSOLE` (`localplatform/localplatform.py:32-53`, `localplatformlinux.py:11-28`, `updater.py:45-47`).

`do_update` (`updater.py:232-284`): pick asset `PluginLoader` (`-arm64` on ARM Linux) from the selected release; unless `KEEP_SYSTEMD_SERVICE=1`, download the branch service file from `https://raw.githubusercontent.com/<repo>/<DECKY_BRANCH>/dist/plugin_loader-{release|prerelease}.service`, replace `${HOMEBREW_FOLDER}`, copy to `/etc/systemd/system/plugin_loader.service`; download the binary to `PluginLoader.new` with `updater/update_download_percentage` events, write `.loader.version`, replace binary, chmod 777, `chcon -t bin_t` under SELinux, emit `updater/finish_download`, restart service. Testing builds: GitHub PR list, Actions runs for `head_sha`, artifact zip from `https://nightly.link/<repo>/actions/artifacts/<id>.zip` (`updater.py:293-352`).

### 6.4 Store channels and network traffic

| Who | Request | Source |
|---|---|---|
| Frontend | `GET <store>?sort_by=&sort_direction=` (list), `GET <store>/versions` (update map `{name: [version, hash, artifact?]}`), header `X-Decky-Version` | `frontend/src/store.tsx:88-123` |
| Store URLs | `0` `https://plugins.deckbrew.xyz/plugins`, `1` `https://testing.deckbrew.xyz/plugins`, `2` `store-url` | `store.tsx:61-86`, `browser.py:218-222` |
| Default artifact | `https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/<hash>.zip` | `store.tsx:173-175` |
| Backend | install counter `POST <store>/<name>/versions/<version>/increment?isUpdate=<True|False>` | `browser.py:217-229` |
| Backend | `GET https://api.github.com/repos/<repo>/releases` 30 s after start, then every 6 h, header `X-GitHub-Api-Version: 2022-11-28` | `updater.py:109-146` |
| Backend | service file, release asset, PR/Actions API, nightly.link (user-triggered) | `updater.py:254-352` |
| Backend | `remote_binary` URLs at install | `helpers.py:111-133` |
| Backend | React DevTools `http://<ip>:8097` (developer mode) | `utilities.py:431-452` |

Update check rule: a store version counts as an update when it differs from the installed version, both are valid semver and remote > local; missing local version is treated as `0.0.0`; frozen plugins are skipped (`frontend/src/store.tsx:147-171`, `plugin-loader.tsx:320-333`).

### 6.5 Loader version string

`importlib.metadata.version("decky_loader")` → `v<maj>.<min>.<patch>[-pre<N>][-dev<N>]`, `dev` for 0.0.0, `unknown` on error (`backend/decky_loader/helpers.py:70-89`). Used in `DECKY_VERSION`, the inject URL, User-Agent and `X-Decky-Version`.

---

## 7. Known quirks plugins may depend on

All **[undocumented]**; each is current upstream behaviour, not a recommendation.

| # | Quirk | Source |
|---|---|---|
| Q1 | An **update runs the old backend's `_uninstall`** (update = uninstall + install), and clears the plugin from `frozenPlugins`, `hiddenPlugins`, `disabled_plugins` and `pluginOrder`; `pluginOrder` is not restored for updates | `browser.py:265-272,157-161,291-295` |
| Q2 | Failed hash or failed download on update leaves the plugin **uninstalled**; failed paths leave the file watcher disabled and emit no `plugin_download_finish` | `browser.py:259-307` |
| Q3 | JS `PyError.message` is empty for backend exceptions (backend sends `message`, frontend reads `error`); text only in `stack`/`pythonTraceback`; `name` = `"Python <Class>"`; plugin exceptions arrive as class `Exception` with `str(e)` of the original and the **loader's** traceback | `wsrouter.py:74-76`, `frontend/src/wsrouter.ts:60-73,166`, `plugin/messages.py:43-44` |
| Q4 | Calls to a stopped plugin are DISCARDed: the JS promise never settles | `frontend/src/wsrouter.ts:175-186` |
| Q5 | A non-JSON-serialisable return value makes the call hang forever | `sandboxed_plugin.py:211-214` |
| Q6 | `emit` before the loader connects to the plugin socket is lost | `localsocket.py:111-114` |
| Q7 | `_main` is not awaited before RPC starts; `_migration` is; private (`_`-prefixed) methods are not callable via RPC | `sandboxed_plugin.py:123-133`, `loader.py:227-228` |
| Q8 | Module `__name__` is `"_"`; plugin root is not on `sys.path`; `decky_loader.*` modules importable under short names (`helpers`, `settings`, …) | `sandboxed_plugin.py:94-96,112` |
| Q9 | `flags` key is mandatory; package.json without `version` prevents loading | `plugin/plugin.py:36,42` |
| Q10 | Hot reload is active in production for `debug`-flagged plugins on any `main.py`/`dist/index.js` write under the plugin folder | `loader.py:29`, `localplatform.py:41-42` |
| Q11 | Loader restart while Steam is running kills `steamwebhelper` | `main.py:249-254` |
| Q12 | `utilities/start_ssh`/`stop_ssh` enable CEF remote debugging instead | `utilities.py:72-73` |
| Q13 | Per-plugin settings/data/logs dirs are recursively chowned to the host user on every load, keyed by folder name, and survive uninstall | `plugin/plugin.py:72-79`, `browser.py:163` |
| Q14 | `SettingsManager()` moves stray `*.json` from `~/homebrew` into `settings/`; corrupt JSON is silently replaced on next write | `settings.py:23-27,43-49` |
| Q15 | `decky.logger` echoes to stderr; at most 5 log files are kept per plugin, named by start time | `decky.py:199-213` |
| Q16 | `loader/call_legacy_plugin_method` never rejects; it returns `{success:false, result:str(e)}` | `loader.py:211-222` |
| Q17 | Plugin frontend URL uses the raw plugin name (spaces etc. unencoded); `{name}` HTTP lookups 500 on unknown names | `plugin-loader.tsx:524`, `loader.py:142` |
| Q18 | Stop: SIGTERM immediately, SIGKILL after 5 s; the `{"uninstall":true}` line races the SIGTERM | `plugin/plugin.py:147-191` |
| Q19 | `disable_plugin` does not flip the in-memory `disabled` flag reported by `loader/get_plugins` | `utilities.py:484-491`, `loader.py:137-139` |
| Q20 | Install count POST goes to the selected store even for third-party URLs; `isUpdate` is Python `True`/`False` | `browser.py:217-229` |
| Q21 | `install_type` is cosmetic; the backend detects updates by plugin.json name | `browser.py:183-187,309-313` |

---

## Open questions

Things the code alone cannot settle; to be checked on a device (SteamOS, loader from the official release binary).

1. **multiprocessing start method.** No `set_start_method` call exists; the release is built with Python 3.14, whose POSIX default is `forkserver`, not `fork`. Whether the frozen PyInstaller binary actually forks (inheriting the loader's `sys.modules`, logging and `sys.path`) or spawns via forkserver changes what a plugin process sees (2.1, 2.3, Q8). Check `ps` parentage and `multiprocessing.get_start_method()` inside a plugin.
2. Exact inherited environment of a plugin process under the frozen binary (PyInstaller variables such as `LD_LIBRARY_PATH`, `_MEIPASS2`, `PYTHONPATH`), and the final `sys.path` order.
3. Which system Python paths `get_system_pythonpaths()` adds on current SteamOS, and whether any plugin relies on system site-packages.
4. Answered: `_unload` and `_uninstall` do not always run (Q18). A plugin can miss the SIGTERM (SteamDeckHomebrew/decky-loader#975) and is then killed after 5 s ([known differences](known-differences.md)).
5. Whether plugin processes survive a `systemctl stop` that hits `TimeoutStopSec=15` with `KillMode=process`.
6. Current Steam CDP tab titles/URLs (5.1): the title list includes legacy names; confirm which one matches today and whether `Page.domContentEventFired` still fires on JS context restarts.
7. Behaviour of `/plugins/{name}/dist|assets|data/{path}` with `..` segments (aiohttp path normalisation vs. `os.path.join`).
8. Whether Steam's CSP or the `localhost` vs `127.0.0.1` difference matters for CORS/cookies (inject uses `localhost:1337`, frontend uses `127.0.0.1:1337`).
9. Whether frontend `loader/get_plugins` can run before backend `import_plugins` finishes on a slow boot (partial list; plugins then appear only after a reload).
10. Real-world `pluginOrder` after a store update (Q1): the frontend may rewrite the list from its own state.
