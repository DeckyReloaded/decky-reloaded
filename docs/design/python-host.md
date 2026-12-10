# The Python host: a whole CPython instead of PyInstaller

Step 7 of [plugin-host.md](plugin-host.md). Status: pieces a and b are done: the core runs plugins through
the host (`forkhost.py`) when it is started with `backend/host.py` instead of `main.py`. The old backend is still the default.

After this step the core does everything but run plugins. Python is left with one small program, the host, which forks a
process per plugin. `PluginLoader`, PyInstaller, `aiohttp`'s server and Decky's backend are gone.

## Today, measured

Legion Go 2, 2026-12-10, 19 plugins. PSS counts shared memory once.

| Process | PSS | After this step |
|---|---|---|
| `drl-core` | 8 MiB | stays |
| PyInstaller's launcher | 0 MiB | gone |
| Python backend | 35 MiB | gone |
| `multiprocessing` resource tracker | 15 MiB | gone |
| forkserver, with the code plugins share | 9 MiB | becomes the host |
| unpacked files in `/tmp/_MEI*` (in memory there) | 53 MiB on disk | gone |

From the core's start to the backend's `hello` it takes 0.7 s, every time; the CPython below starts in 0.08 s on the
development machine.

`/var`, where the programs are, has 230 MiB on SteamOS, 126 MiB of them free. The whole standalone CPython takes 113 MiB, so it has
to be cut, and two of them must not be kept without a need.

The same with the host, 2026-12-10, CPython 3.14.10 from `python-build-standalone`, two runs:

| | Backend | Host |
|---|---|---|
| all processes, PSS | 402 MiB | 323 and 338 MiB |
| the host or backend says `hello` after | 0.70 s | 0.25 s |
| all plugins started after | 1.87 s | 0.69 and 0.80 s |

## Files

| File | What |
|---|---|
| `drl-core` | the core, with the panel's files, the translations and the host's Python code built in |
| `python-<version>-<build>/` | CPython with the packages below; read-only, replaced only when its name changes |

- Source: `python-build-standalone`, `install_only_stripped`, gnu, x86_64 and aarch64, version and SHA-256 pinned. The gnu
  build, not musl: plugins bring compiled modules made for glibc. Today's build already uses the same CPython.
- Left out: `libpython` (the program has it built in), Tcl/Tk, IDLE, `test`, `ensurepip`, `pydoc_data`. Compiled `.pyc` files are included,
  because nothing writes there later. About 65 MiB on disk, 16 to 21 MiB to download. The program must not be
  stripped again: it no longer starts.
- The panel's files come from the core's memory, so `files` in `hello` and the folder it names are gone.
- The host's code is written at each start to the folder of the core's socket, which only root can write.

### Updates

A release has `drl-core` and `python-…` for each CPU. The updater reads the Python's name from the new core's release and
downloads it only when that folder is not there, so most updates are 8 MiB instead of 28.

- The new Python is unpacked next to the old one, under a temporary name, then renamed. The old one is removed only after the new
  version has proved itself (`--watch-update`), so going back still works without a download.
- Free space is checked before anything is downloaded; too little gives an error that says how much is missing.
- From 0.1.0 with `PluginLoader`: no release has been published, so there is nothing to migrate but the Legion.

## What plugins find

Survey of the plugins' own code, 1162 published plugins with a backend, 2026-12-10:

| They use | Plugins | So |
|---|---|---|
| `decky`, `decky_plugin` | nearly all | unchanged |
| `settings` (`SettingsManager`) | about 115 | stays, `settings.py` as it is |
| `certifi`, `aiohttp` without bringing them | 74, 62 | stay, with everything `aiohttp` needs, in the versions Decky ships |
| `helpers` (`get_ssl_context`, `get_user`, `get_user_id`, …) | 17 | stays, without what only the loader used |
| `watchdog`, `aiohttp_cors`, `jinja2`, `typing_extensions` without bringing them | 3, 2, 2, 6 | `watchdog`, `aiohttp_cors`, `jinja2` and `aiohttp_jinja2` stay; `typing_extensions` is not in Decky either |
| `injector` (`get_tab`, `Tab`), `localplatform.localsocket` | 1, 1 | stay, about 300 lines |
| `sys.executable` | 62 | now a real Python; in Decky it is the loader, so most of these work around it |
| `LD_LIBRARY_PATH`, `LD_LIBRARY_PATH_ORIG` | 274 | see below |
| `gi`, from the system's Python | about 44 | the system's paths are still added at the end of `sys.path` |

**`LD_LIBRARY_PATH`.** PyInstaller points it at its own libraries, and system programs that plugins start then load the wrong
ones. That is what the 274 plugins work around. Here nothing sets it. But about ten plugins delete or read one of the two variables
without asking whether it exists, some at their start. Plugin processes therefore get both, empty: the system's loader
ignores an empty one.

Also as in Decky: `multiprocessing` in a plugin works (the host's main module does nothing when it is imported again),
short names for `decky_loader` modules, `__name__` is `_`, the process title, SIGTERM, then `_unload`, and SIGKILL after 5 s.

Different on purpose: `sys._MEIPASS` and `sys.frozen` do not exist, and the standard library is complete.

## The host

One thread, no `asyncio`, no `multiprocessing`. It imports what plugins share, then waits for the core on the socket
from [plugin-host.md](plugin-host.md), "Channel", protocol 4:

| direction | type | fields | effect |
|---|---|---|---|
| host → core | `hello` | `protocol: 4`, `python`; also what the backend told: `token`, `user_agent`, `files`, `version`, `repo`, `branch`, `pr` | ready |
| core → host | `start` | `id`, `name`, `flags`, `file` (its `main.py`), `folder`, `plugins` (the folder of all plugins), `version`, `author`, `api_version` | forks the plugin |
| core → host | `stop` | `pid` | SIGTERM, SIGKILL after 5 s |
| host → core | `plugin_started`, `plugin_exited` | as in version 3, the first with the `id` of `start` | |
| host → core | `start_failed` | `id`, `name`, `error` | no process was made |

- The process title is set before anything else: the library for it looks next to the environment, which then changes.
- Only the host signals plugin processes, because only it knows whether a pid was already reaped.
- `uninstall` is still told through the plugin's own socket first; the core does that.
- The core gone, or SIGTERM: the host ends every plugin, then itself. A host that was killed cannot do that, so the core ends them and starts over, like today when the backend ends.
- Each plugin starts as leader of its own process group. Cleaning up its child processes (plan §4) builds on this, after
  the step.

## What moves to the core

| From the backend | Note |
|---|---|
| a plugin's folders in `settings`, `data`, `logs`, owners and modes | same owners and modes, checked by the contract and full tests |
| watching the plugins folder | `inotify`; starts 10 s after the start, only `dist/index.js`, `main.py` and `plugin.json`; copied files make one reload, not one each (`watcher.rs`) |
| remote debugging on or off at the start (`cef_forward`) | |
| what the system's Python adds to `sys.path` | asked once, as the normal user |
| every call it still answers | see below |

**Calls left to the backend.** The core answers them itself: an unknown route with `RouteNotFoundError`, an unknown plugin or
wrong arguments with an error of the same name as Python's. The text of an error may differ. Arguments Python accepts and the core
does not (a number where it wants true or false) must work. In the full test of 2026-12-10 only
refusals were left: operations on a plugin that is not loaded, and calls to one that is not loaded or has no `main.py`.
The test calls few of the routes, so odd arguments need tests of their own.

Done with piece a, because the contract test needs it: the refusals (`refusals.rs`), Steam's CORS questions, regular expressions
in the file picker, `params` and forms in `http_request`. With piece b:

- names the core's own resolver does not find, `.local` ones for example, are asked of the system's `getent`; addresses may have a
  password or be IPv6;
- `http_request` knows `cookies`, `allow_redirects`, `max_redirects`, `params` as a text and any timeout. From
  `Accept-Encoding` it leaves out what it cannot unpack (`br`, `zstd`), so the server answers with something else;
- a number or text where Decky's Python takes it for true or false.

Still refused: hosts that are not ASCII, and the rarer options of aiohttp (`auth`, `ssl`, `proxy`, …).

**What stays with the host.** The panel's files, the token and the version still come with its `hello`: it is there 0.25 s after
the start, and the files are packed next to it in piece c. Building them into the core would make every build of
the core need the panel built first.

**Owners.** As root, Decky sets the modes of a plugin's files through links, so a link in a plugin's folder changes a
file anywhere. The core never follows one there: it first takes the folder from the top, so the user cannot put a link in a
file's place meanwhile, and gives it back from the bottom.

**CPUs without AVX2 or ADX** are no longer supported (owner's decision, 2026-12-10). The core says so in the log
and stops; the installer checks before it changes anything.

**Systems without systemd**, Windows and macOS: their parts of Decky's backend go. DeckyReloaded never had an installer for
them.

## Pieces

| Piece | What | Works alone |
|---|---|---|
| a. host: done | host program, protocol 4, plugin folders, `sys.path`, refusals | the old backend stays the default, the host when the core is given `host.py`; contract test with both, full test on a sample |
| b. the rest: done | file watcher, remote debugging at the start, calls left over | no call reaches Python any more |
| c. packing | building `python-…`, releases, installer, updater, unit; Decky's backend and PyInstaller are deleted | |
| d. proof | memory and start before and after, the full test, parts A and B | |

## Risks

- A plugin that depends on something PyInstaller did. The full test starts every plugin both ways; what needs Steam or the
  network it does not see.
- `/var` on other systems may be smaller still. Measured only on the Legion.
- Going back from a broken version needs the old Python, so it must not be removed too early.

## Done when

- The contract test is identical, and the full test shows no difference but the known ones.
- On the Legion: all plugins load, panel, crash, reload, install, update and going back; less memory and a start that is not slower.
- Nothing is left of `backend/` but the host and the modules plugins import.
