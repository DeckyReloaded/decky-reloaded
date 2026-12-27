# The Python host: a whole CPython instead of PyInstaller

The core does everything but run plugins. Python is left with one small program, the host (`forkhost.py`), which forks a
process per plugin.

## Files

`scripts/pack.sh` packs two files for each CPU (`x86_64`, `arm64`):

| Release file | Size, unpacked | What |
|---|---|---|
| `decky-reloaded-<cpu>.tar.gz` | 3.7 MB, 11 MB | `drl-core`, `backend/` (the host's code, the panel, the translations, the version), the unit, the installer with its shortcuts, the licenses, and the name of the Python it needs |
| `python-<version>-<id>-<cpu>.tar.gz` | 23 to 27 MB, 72 to 87 MB | CPython with the packages below; `<id>` changes with what is inside |

The files of the first have the date they were packed, because Steam keeps the panel's files and takes one of the same date and size
as unchanged. The second is always the same bytes from the same sources.

Installed:

| Place | What |
|---|---|
| `/var/lib/decky-reloaded/app` | a link to `app-a` or `app-b`, the version in use. Changing it is one step, so a power cut leaves the old or the new version, never half of one |
| `/opt/decky-reloaded/python-…` | the Python. Not in `/var`: SteamOS has 230 MiB there, too little for two of them. `/opt` is on the big partition, and only root can write there too |

- Source: `python-build-standalone`, `install_only_stripped`, gnu, x86_64 and aarch64, version and SHA-256 pinned. The gnu
  build, not musl: plugins bring compiled modules made for glibc.
- The packages come from `backend/poetry.lock`, with their checksums.
- Left out: `libpython` (the program has it built in), Tcl/Tk, IDLE, `test`, `ensurepip`, `pydoc_data`. Compiled `.pyc` files are included,
  because nothing writes there later.
- `drl-core` without arguments starts the Python and host it was packed with. As with PyInstaller, that Python ignores its environment
  variables and the user's packages, and writes no `.pyc` files.
- `scripts/check-release.sh` starts the packed files with a plugin that imports every shared package; CI does it on both CPUs.

### Updates

- The program and its Python are downloaded, checked and unpacked next to the version in use; a Python that is there already is not
  downloaded again, so most updates are 3.7 MB.
- The version before and its Python stay, so going back works without a download ([rescue.md](rescue.md), "Keeping the version
  before").
- Free space is checked before each download; too little gives an error that says how much is missing.

## What plugins find

Survey of the plugins' own code, 1162 published plugins with a backend, 2026-12-10:

| They use | Plugins | So |
|---|---|---|
| `decky`, `decky_plugin` | nearly all | unchanged |
| `settings` (`SettingsManager`) | about 115 | stays, `settings.py` as it is |
| `certifi`, `aiohttp` without bringing them | 74, 62 | stay, with everything `aiohttp` needs, in the versions Decky ships |
| `helpers` (`get_ssl_context`, `get_user`, `get_user_id`, …) | 17 | stays, without its web server's part |
| `watchdog`, `aiohttp_cors`, `jinja2`, `typing_extensions` without bringing them | 3, 2, 2, 6 | `watchdog`, `aiohttp_cors`, `jinja2` and `aiohttp_jinja2` stay; `typing_extensions` is not in Decky either |
| `injector` (`get_tab`, `Tab`), `localplatform.localsocket` | 1, 1 | stay as they are |
| `sys.executable` | 62 | now a real Python; in Decky it is the loader, so most of these work around it |
| `LD_LIBRARY_PATH`, `LD_LIBRARY_PATH_ORIG` | 274 | see below |
| `gi`, from the system's Python | about 44 | the system's paths are still added at the end of `sys.path` |

**`LD_LIBRARY_PATH`.** PyInstaller points it at its own libraries, and system programs that plugins start then load the wrong
ones. That is what the 274 plugins work around. Here nothing sets it. But about ten plugins delete or read one of the two variables
without asking whether it exists, some at their start. Plugin processes therefore get both, empty: the system's loader
ignores an empty one.

Also as in Decky: `multiprocessing` in a plugin works (the host's main module does nothing when it is imported again),
short names for `decky_loader` modules, `__name__` is `_`, the process title, SIGTERM, then `_unload`, and SIGKILL after 5 s.
The working folder is `~/homebrew/services` (Decky's service runs there and plugins inherit it); the host makes it, as
the user, when it is missing (no Decky Loader was ever installed). Not `~/homebrew` itself: some plugins write a `.json`
there by a relative path, and Decky's `SettingsManager` moves every `.json` of `~/homebrew` into its settings folder. `DECKY_VERSION` comes
from `build.json`, written by `scripts/pack.sh`: the newest stable Decky Loader at that time, not DeckyReloaded's own version;
`dev` from source ([detection.md](detection.md)).

A plugin with a backend in Rust ([rust-plugins.md](rust-plugins.md)) is forked the same way, and the child, once it has the
plugin's user and environment, runs the program in its place (`exec`), with `DRL_PLUGIN_SOCKET`, `DRL_PLUGIN_PROTOCOL`
and `DRL_VERSION` added. No Python stays in that process. Python plugins get none of the `DRL_*` variables.

Different on purpose: `sys._MEIPASS` and `sys.frozen` do not exist, and the standard library is complete.

## The host

One thread, no `asyncio`, no `multiprocessing`. It imports what plugins share, then waits for the core on the socket
from [plugin-host.md](plugin-host.md), "Channel", protocol 4:

| direction | type | fields | effect |
|---|---|---|---|
| host → core | `hello` | `protocol: 4`, `python`, `token`, `user_agent`, `files`, `version`, `repo`, `branch`, `pr`, `decky` (`DECKY_VERSION`) | ready |
| core → host | `start` | `id`, `name`, `flags`, `file` (its `main.py`), `folder`, `plugins` (the folder of all plugins), `shown` (the same folder as plugins are told it, `~/homebrew/plugins`), `version`, `author`, `api_version`, `backend` (a program to run instead of `main.py`, or null), `protocol` | forks the plugin |
| core → host | `stop` | `pid`, `clean` (bool) | SIGTERM, SIGKILL after 5 s; `clean`: its programs end too ([plugin-host.md](plugin-host.md), "Programs a plugin leaves running") |
| host → core | `plugin_started` | `id` of `start`, `name`, `pid`, `socket` (path), `label` (name with version, for logs), `native` (it runs `backend`) | calls can go to it |
| host → core | `plugin_exited` | `name`, `pid`, `code` (negative: the signal), `expected` (it was asked to end) | |
| host → core | `start_failed` | `id`, `name`, `error` | no process was made |

- Its folder is on the plugins' import path, so its name must be nobody else's: as `host.py` it hid Steamcord's own module `host`.
- The process title is set before anything else: the library for it looks next to the environment, which then changes.
- Only the host signals plugin processes, because only it knows whether a pid was already reaped.
- `uninstall` is still told through the plugin's own socket first; the core does that.
- The core gone, or SIGTERM: the host ends every plugin, then itself. A host that was killed cannot do that, so the core ends them and starts over, and systemd starts the service again.
- Before its `hello` a host locks the homebrew folder (`flock`), and keeps it locked until it ends. When the core was killed, its
  host may still be ending plugins while the next one starts: that one waits for the lock, 8 s at most, so an old copy of a
  plugin does not undo what the new one sets. In an encrypted home still locked then, it takes the lock at the first `start`.
- Memory: the host turns the kernel's huge pages off for itself, the plugins and the programs these start, because a plugin uses
  only a part of each 2 MiB. A minute after its start each Python plugin
  gives back what glibc kept from it. Both together save about 10% of the whole loader's memory with 16 plugins.
- Each plugin starts as leader of its own process group, which tells its programs from those of others
  ([plugin-host.md](plugin-host.md), "Programs a plugin leaves running").

## What moved to the core

| From Decky's backend | Note |
|---|---|
| a plugin's folders in `settings`, `data`, `logs`, owners and modes | same owners and modes, checked by the contract and full tests |
| watching the plugins folder | `inotify`; starts 10 s after the start, only `dist/index.js`, `main.py` and `plugin.json`; copied files make one reload, not one each (`watcher.rs`) |
| remote debugging on or off at the start (`cef_forward`) | |
| what the system's Python adds to `sys.path` | asked once, as the normal user; an encrypted home still locked then: at the first `start` |
| calls nothing else takes (`refusals.rs`) | see below |

**Refusals.** An unknown route gets `RouteNotFoundError`, an unknown plugin or
wrong arguments an error of the same name as Python's. The text of an error may differ. Arguments Python accepts and the core
does not (a number where it wants true or false) must work.
The full test calls few of the routes, so odd arguments need tests of their own. Among them:

- names the core's own resolver does not find, `.local` ones for example, are asked of the system's `getent`; addresses may have a
  password or be IPv6;
- `http_request` knows `cookies`, `allow_redirects`, `max_redirects`, `params` as a text and any timeout. From
  `Accept-Encoding` it leaves out what it cannot unpack (`br`, `zstd`), so the server answers with something else;
- a number or text where Decky's Python takes it for true or false.

Still refused: hosts that are not ASCII, and the rarer options of aiohttp (`auth`, `ssl`, `proxy`, …).

**What stays with the host.** The panel's files, the token and the version still come with its `hello`: it is there 0.25 s after
the start, and the files are packed next to it. Building them into the core would make every build of
the core need the panel built first.

**Owners.** As root, Decky sets the modes of a plugin's files through links, so a link in a plugin's folder changes a
file anywhere. The core never follows one there: it first takes the folder from the top, so the user cannot put a link in a
file's place meanwhile, and gives it back from the bottom.

**CPUs without AVX2 or ADX** are no longer supported (decided 2026-12-10). The core says so in the log
and stops; the installer checks before it changes anything.

**Systems without systemd**, Windows and macOS: their parts of Decky's backend are gone. DeckyReloaded never had an installer
for them.
