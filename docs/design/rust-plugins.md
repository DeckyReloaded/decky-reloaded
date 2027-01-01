# Plugins with a backend in Rust

The loader's side, the `drl-plugin` library with its `main.py` shim (`crates/drl-plugin`), the example (`examples/rust-plugin`)
and the build script. For authors: [plugins/rust.md](../plugins/rust.md). Not tried yet: the template's plugin on Decky Loader
and on an `aarch64` device.

## The split

- **Python plugins get Decky Loader's API, nothing more.** DeckyReloaded follows what Decky defines there. Of a Python plugin's
  `decky_reloaded` block only `updates` counts: its own source of updates, so that DeckyReloaded finds and installs its
  updates and the author needs no updater of their own ([plugin-updates.md](plugin-updates.md)); Decky Loader ignores the field.
- **Plugins with a backend in Rust get DeckyReloaded's own API:** Decky's minimum, plus the version of DeckyReloaded
  (`DRL_VERSION`) and a restart on their own request.
- The panel of every plugin stays JavaScript (Steam runs nothing else) and keeps using `@decky/api` as it is:
  `callable(name)` and `addEventListener(event, …)`. DeckyReloaded's extras reach the panel through the plugin's own
  backend, never through a second panel API.
- Measured gain, Legion Go 2, 2026-12-13: CSS Loader's backend 31.8 → 9.8 MiB PSS, Vibrance HDR's
  21.8 → 6.9 MiB, start about 40 % shorter, calls and idle CPU the same.

## A plugin's files

```
plugin.json          "decky_reloaded": { "backend": { "x86_64": "bin/backend-x86_64", "aarch64": "bin/backend-aarch64" }, … }
main.py              the shim: the same file in every Rust plugin, from the template; only Decky Loader runs it
dist/index.js        the panel, unchanged
bin/backend-x86_64   static musl ELF
bin/backend-aarch64  static musl ELF (optional: without it the plugin is for x86_64 only)
```

- Everything DeckyReloaded reads is in the `decky_reloaded` block; Decky Loader ignores it. A plugin is a Rust plugin when the
  block has `backend`; `protocol` belongs to it, `updates` is for every plugin. Other fields are ignored.
- The loader checks the program when it reads the plugin, before installing and before every start (`installed.rs`): a
  relative path inside the plugin, no link on the way, an ELF program for the device's CPU. No program for this CPU
  (`no_backend`) or a newer `decky_reloaded.protocol` than the loader's (`newer_loader`): the install window says so in
  words and nothing is installed; an installed one is not loaded.

## Running it

### On DeckyReloaded

`main.py` is not run. The host forks the plugin's process as for a Python plugin, gives it the plugin's user and
environment, and the process then runs the program in its place (`exec`), so no Python stays in it (`forkhost.py`,
`sandboxed_plugin.py` `exec_native`). That reuses everything the host does for a process: its user, its group, stopping it,
ending the programs it leaves, telling the core when it ended.

- The same user as a Python plugin (`root` flag honoured, as for Python), the same `DECKY_*`, `HOME`, `USER`, working folder
  `~/homebrew/services`, its own process group.
- Plus `DRL_PLUGIN_SOCKET` (the socket to serve), `DRL_VERSION` and `DRL_PLUGIN_PROTOCOL`. These are for
  Rust backends only; Python plugins get no `DRL_*`.
- The same supervision as Python plugins: crash restarts (2 s, 10 s, 30 s, then stop), crash screen, safe mode, SIGTERM and
  SIGKILL after 5 s, memory warning, its log in the report, updates, going back, backups.
- The core connects to the socket like it does to a Python plugin's, so calls, events and `loader/plugin_event` need no
  new route.
- **Restart on its own request:** a backend that exits with code 75 (`EX_TEMPFAIL`) is started again at once and it does not
  count as a crash. A second such exit within 10 s counts as a crash, so a plugin cannot loop (`manager.rs`).

### On Decky Loader (the shim)

Decky ignores the `decky_reloaded` block and imports `main.py`. The shim:

- starts the binary for `platform.machine()` with the environment Decky gave it (Decky sets `DECKY_*` in the plugin's process,
  so the child inherits them, `root` included), plus `DRL_PLUGIN_LOG`: the log `decky.py` opened for this start, so one
  start writes one log file (`DECKY_PLUGIN_LOG` is not in the environment). It sets the binary's execute bit when a
  loader left it off;
- relays calls (`Plugin.__getattr__` for every name not starting with `_`) and events (`decky.emit`), one line each of up
  to 64 MiB;
- on `_unload`: when Decky's `SandboxedPlugin.uninstalling` is set (found through the `decky.emit` closure), first sends
  `{"uninstall": true}`, so the binary runs the uninstall step even if Decky kills the shim during the unload step. Then,
  on `_unload` and `_uninstall`: sends `{"lifecycle": "unload"}` or `"uninstall"` and waits for the step, up to 4 s (Decky
  kills after 5). The program ends when the shim's process does: its connection closes. A step it began still ends then,
  and the uninstall step runs if it was asked for, all within 10 s of the close (`FINISH` in the library). On its way
  out the program removes the socket and the shim's `drl-plugin-*` folder in `/tmp` it was made in (a loader's own
  folder stays);
- starts the program again when it exits with 75 (`restart()`), as DeckyReloaded does; any other exit is logged, and the
  calls that wait and all later ones fail at once with a sentence for the user;
- ends itself, as at a stop, within about 2 s when Decky was killed: Decky stops no plugin then, and a backend left behind
  would hold the lock its next one waits for. The other way round, a program whose shim ended before it connected, or that
  gets no connection in 15 s, ends too;
- patches Decky's socket reader to wait at EOF instead of spinning (SteamDeckHomebrew/decky-loader#975, open), else
  `_unload` and `_uninstall` never run before Decky's SIGKILL;
- runs the packed program itself. Decky installs an update by uninstalling the old version and removing its
  folder before it unpacks the new one (`browser.py`, `374ac9b`), so the new binary is a new file and Linux has no running
  executable to refuse. Only a ZIP whose plugin name differs from the running one's, in the same folder, unpacks over a
  running binary: Decky stops nothing then, fails with "Text file busy" and leaves the folder half replaced (seen on the
  Legion, 2026-12-13; decky-loader#993). A plugin keeps its name across versions, so this is not worked around.

**One backend at a time.** A binary that outlives the shim (killed by Decky during a step, or `KillMode=process` after the
loader was killed) can still be restoring hardware when the next version or a reload starts. So each backend takes a
lock after it binds its socket and before its migration step: `/run/drl-plugin/<name>.lock` when it runs as root (a
folder only root writes; the runtime folder belongs to the user), else `.drl-backend.lock` in `DECKY_PLUGIN_RUNTIME_DIR`.
A new backend waits for it as long as it takes, never going on without it; calls wait in the socket's queue meanwhile.
The old one holds it until it exits, at most 10 s after the close, or 20 s while work in `spawn_blocking` runs. An uninstall
removes the lock's file, so a backend that got the lock of a removed file takes the new one's. Tested in
`tests/compat/test_shim.py` (the shim under a stand-in for Decky, with the contract test's binary) and in the crate's
`tests/native.rs` (a backend without the shim).

Proven: `tests/compat/plugins/compat-rust` (a backend built with this library, and this shim) gives the same answers,
events and steps on the newest stable Decky Loader and on DeckyReloaded in the contract test. On Decky the
shim is one Python process more next to the binary, so a Rust plugin costs there about what a Python one does. On DeckyReloaded it
costs nothing.

DeckyReloaded's extras do not exist under the shim. The library says so (`drl_plugin::available()` is false) and every extra has a
plain fallback (an event simply never comes).

## Protocol, version 1

One JSON object per line on the Unix socket the binary serves. The base is Decky's own worker protocol
(`plugin/messages.py`, `sandboxed_plugin.py` at `374ac9b`):

| Direction | Line | Answer |
|---|---|---|
| in | `{"id", "method", "args"}` (args a list, `api_version` 1) | `{"type": 1, "id", "res", "success"}` |
| out | `{"type": 2, "event", "args"}` | none: an event for the panel |
| in | `{"uninstall": true}`, maybe with `"confirm": true` | `{}` with `confirm`; the next stop runs the uninstall step after the unload step |
| in, DeckyReloaded only | `{"drl_event", "args"}` | `{}` once handled |
| in, the shim only | `{"lifecycle": "unload" \| "uninstall", "id"}` | a reply to `id` once the step ran |

- Legacy calls (`api_version` 0, named arguments) are refused: Rust plugins start at `api_version` 1.
- `DRL_PLUGIN_PROTOCOL` is the version the loader speaks. Additions only; a binary ignores lines it does not know, the
  loader never sends a line the binary's protocol version does not have: the plugin states its version as
  `decky_reloaded.protocol` in `plugin.json` (the template fills it in), so the loader knows it before the start. A plugin
  that needs a newer protocol than the loader has is refused in the install window.
- Stop: SIGTERM (or SIGINT) → unload step, uninstall step when asked, exit 0. The loader kills after 5 s, so a plugin's
  steps must fit in 5 s on both loaders; the 10 s limit only bounds a binary that outlives the shim. As in Decky
  Loader, an update and going back to an earlier version ask for the uninstall step too (seen on the Odin); the
  plugin's settings, data and logs stay.

## The library

The crate `drl-plugin`, on crates.io since DeckyReloaded 1.0.0-pre.1. Licence MIT OR Apache-2.0, so any plugin may link it. It gives:

- Decky's minimum: methods for the panel, `emit`, a logger writing the plugin's log like `decky.logger` (name, rotation,
  format), the folders (`settings`, `runtime`, `log`, `plugin`, homes), `main` / `unload` / `uninstall` / `migration`
  steps, the `DECKY_*` values;
- settings saved without data loss (temporary file and rename), in the JSON `SettingsManager` writes, so a plugin
  rewritten from Python keeps its users' settings;
- `version()`, `available()` and `restart()`, for DeckyReloaded's extras;
- `Plugin::call`, which runs a method without a loader, for the plugin's own tests.

It does not: talk to Steam, give a panel library, run on more than one thread (so handlers need not be `Send`), or offer
anything for Python.

[DeckyKit-RS](https://github.com/Rayekkk/DeckyKit-RS) keeps a fork of the library and the shim (`crates/dk-plugin`,
`shim/main.py`): a fix of the protocol, the steps, the lock or the shim goes to both.

## Tools for authors

- `examples/rust-plugin`: the smallest plugin, for this repository's tests. New plugins start from the template repository
  `DeckyReloaded/rust-plugin-template` (crate + panel from Decky's template + shim + build script + CI).
- `scripts/build-rust-plugin.sh` builds `x86_64` and `aarch64` musl with `rust-lld`, no C compiler, and the ZIP in the
  layout both loaders install (about 1 MB a program).
- Nothing is built for or sent to Decky's store (decided 2026-12-13): the ZIP is installed from a source, a file or a
  URL, on DeckyReloaded and on Decky Loader alike.

## Tests

- The contract test has a real Rust plugin (`compat-rust`, built in CI): on DeckyReloaded natively, on unmodified Decky
  through the shim, user and root.
- Core and installer tests: the `backend` field, ELF and CPU checks, the missing-binary message.
