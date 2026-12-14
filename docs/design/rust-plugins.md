# Plugins with a backend in Rust

Status: stage 2d. Done: the loader's side (reading, checking, running, events, restart; Python plugins back to Decky's
API), the `drl-plugin` library with its `main.py` shim (`crates/drl-plugin`), the example (`examples/rust-plugin`), the
build script, the contract test on both loaders, runs on the Legion (x86_64) and the Odin (aarch64): install, calls,
events, restart, `root`, an arm64-only plugin, update and going back with settings, uninstall, the refusals for another CPU and for a newer protocol, suspend and resume
(both reach the binary and the panel; suspend waits 0.4 s for the plugin on the Odin) (measurements: `2026-12-13-legion-2d.md`, `2026-12-13-odin-2d.md`). The template repository
(`DeckyReloaded/rust-plugin-template`) builds from scratch and its plugin works on the Legion. Not yet: the template's
plugin on Decky Loader and on an `aarch64` device. For authors: [plugins/rust.md](../plugins/rust.md).

## The split

- **Python plugins get Decky Loader's API, nothing more.** DeckyReloaded follows what Decky defines there. The
  DeckyReloaded-only extras that Python plugins had (events `_drl_*` and `drl/…`, the whole `decky_reloaded` block in
  `plugin.json`: `permissions`, `updates`, `resources`, `min_version`, `cleanup`, `arch`; `DRL_VERSION`, `DRL_FEATURES`,
  `window.DeckyReloaded`) are withdrawn. Of a Python plugin's `decky_reloaded` block only `updates` counts: its own
  source of updates, so that DeckyReloaded finds and installs its updates and the author needs no updater of their own
  ([plugin-updates.md](plugin-updates.md)); Decky Loader ignores the field.
- **Plugins with a backend in Rust get DeckyReloaded's own API:** Decky's minimum, plus what is useful and distinctive.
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
  block has `backend`; then the block's other fields (next sections) apply too.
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
- Plus `DRL_PLUGIN_SOCKET` (the socket to serve), `DRL_VERSION`, `DRL_FEATURES` and `DRL_PLUGIN_PROTOCOL`. These are for
  Rust backends only; Python plugins no longer get `DRL_*`.
- The same supervision as Python plugins: crash restarts (2 s, 10 s, 30 s, then stop), crash screen, safe mode, SIGTERM and
  SIGKILL after 5 s, memory warning, its log in the report, updates, going back, backups, the block list.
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
- relays calls (`Plugin.__getattr__` for every name not starting with `_`) and events (`decky.emit`);
- on `_unload`: when Decky's `SandboxedPlugin.uninstalling` is set (found through the `decky.emit` closure), first sends
  `{"uninstall": true}`, so the binary runs the uninstall step even if Decky kills the shim during the unload step. Then,
  on `_unload` and `_uninstall`: sends `{"lifecycle": "unload"}` or `"uninstall"` and waits for the step, up to 4 s (Decky
  kills after 5). The program ends when the shim's process does: its connection closes. A step it began still ends then,
  and the uninstall step runs if it was asked for, all within 10 s of the close (`FINISH` in the library). On its way
  out the program removes the socket and the shim's `drl-plugin-*` folder in `/tmp` it was made in (a loader's own
  folder stays);
- starts the program again when it exits with 75 (`restart()`), as DeckyReloaded does; any other exit is logged and later
  calls fail;
- patches Decky's socket reader to wait at EOF instead of spinning (SteamDeckHomebrew/decky-loader#975, open), else
  `_unload` and `_uninstall` never run before Decky's SIGKILL;
- runs the packed program itself. Decky 3.3.1 installs an update by uninstalling the old version and removing its
  folder before it unpacks the new one (`browser.py`, `374ac9b`), so the new binary is a new file and Linux has no running
  executable to refuse. Only a ZIP whose plugin name differs from the running one's, in the same folder, unpacks over a
  running binary: Decky stops nothing then, fails with "Text file busy" and leaves the folder half replaced (seen on the
  Legion, 2026-12-13; decky-loader#993). A plugin keeps its name across versions, so this is not worked around.

**One backend at a time.** A binary that outlives the shim (killed by Decky during a step, or `KillMode=process` after the
loader was killed) can still be restoring hardware when the next version or a reload starts. So each backend takes a
lock after it binds its socket and before its migration step: `/run/drl-plugin/<name>.lock` when it runs as root (a
folder only root writes; the runtime folder belongs to the user), else `.drl-backend.lock` in `DECKY_PLUGIN_RUNTIME_DIR`.
A new backend waits for it as long as it takes, never going on without it; calls wait in the socket's queue meanwhile.
The old one holds it until it exits, at most 10 s after the close. Tested in `tests/compat/test_shim.py` (the shim under a
stand-in for Decky, with the contract test's binary): an uninstall during a killed unload step, the second backend, the log.

Proven: `tests/compat/plugins/compat-rust` (a backend built with this library, and this shim) gives the same answers,
events and steps on unmodified Decky `374ac9b` and on DeckyReloaded in the contract test. Cost on Decky: one Python plugin process more (a simple one took 28 to 29 MiB PSS on
Decky 3.3.1, Legion, 2026-12-09) next to the binary, so on Decky a Rust plugin costs about what a Python one does. On
DeckyReloaded the shim costs nothing. Measured with `scripts/dev/measure-plugin.py` on the template's plugin, Legion Go 2,
2026-12-13, 3 runs: on Decky 3.3.1 the shim's process 24.4 MiB PSS and the binary 1.1 MiB, start from a reload 2135 ms
(a Python plugin there: 2135 ms, the reload itself), calls 0.7 ms middle, 0.9 ms at 95 %; on DeckyReloaded the binary
alone, 1.1 MiB, start 68 ms, calls 0.2 and 0.3 ms.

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
  that needs a newer protocol than the loader has is refused in the install window, as with `min_version`.
- Stop: SIGTERM (or SIGINT) → unload step, uninstall step when asked, exit 0. The loader kills after 5 s, so a plugin's
  steps must fit in 5 s on both loaders; the 10 s limit only bounds a binary that outlives the shim. As in Decky
  Loader, an update and going back to an earlier version ask for the uninstall step too (seen on the Odin); the
  plugin's settings, data and logs stay, and `cleanup` runs only on a real uninstall.

## The library

The crate `drl-plugin`, from the measurement's prototype of the same name rewritten as a public API; on crates.io with the
1.0 release (everything stays private until then). Licence MIT OR Apache-2.0, so any plugin may link it. It gives:

- Decky's minimum: methods for the panel, `emit`, a logger writing the plugin's log like `decky.logger` (name, rotation,
  format), the folders (`settings`, `runtime`, `log`, `plugin`, homes), `main` / `unload` / `uninstall` / `migration`
  steps, the `DECKY_*` values;
- settings saved without data loss (temporary file and rename), in the JSON `SettingsManager` writes, so a plugin
  rewritten from Python keeps its users' settings;
- the extras in the next section, each with `available()`;
- `Plugin::call`, which runs a method without a loader, for the plugin's own tests.

It does not: talk to Steam, give a panel library, run on more than one thread (so handlers need not be `Send`), or offer
anything for Python.

## Extras (all accepted 2026-12-13)

| Extra | What the plugin gets | What the user sees | Cost |
|---|---|---|---|
| Game start and end, sleep and wake-up, sleep waiting up to 3 s | callbacks in the backend | a fan curve or TDP restored before sleep | code exists (`sleep.rs`, `events.md`), moves to Rust plugins only |
| Detection | `DRL_VERSION`, features | nothing | exists |
| `resources`: declared hardware | a warning when two plugins declare the same | a line in the install window | exists |
| `min_version` | a warning on an older loader | a line in the install window | exists |
| `cleanup`: files outside `~/homebrew` removed on uninstall | | a line in the install window | exists; root-side bounds already reviewed |
| `arch` | which CPUs it supports | a refusal in the install window | exists |
| `permissions`: declared, shown before install | | a list in the install window | exists; enforcing them is stage 3 |
| `updates`: the plugin's own update source | | updates without the store | exists; Python plugins too |
| Restart the backend alone, from the plugin | exit code 75; `drl_plugin::restart()` | none | done |

Not candidates: anything a Python plugin would need; anything the loader can do without the author (those stay for
every plugin).

## Tools for authors

- `examples/rust-plugin`: the smallest plugin, for this repository's tests. New plugins start from the template repository
  `DeckyReloaded/rust-plugin-template` (crate + panel from Decky's template + shim + build script + CI).
- `scripts/build-rust-plugin.sh` builds `x86_64` and `aarch64` musl with `rust-lld`, no C compiler, and the ZIP in the
  layout both loaders install (about 1 MB a program).
- Nothing is built for or sent to Decky's store (decided 2026-12-13): the ZIP is installed from a source, a file or a
  URL, on DeckyReloaded and on Decky Loader alike.
- Everything here is written so it can move to the wiki in 2e.

## Tests

- The contract test has a real Rust plugin (`compat-rust`, built in CI): on DeckyReloaded natively, on unmodified Decky
  through the shim, user and root. Done.
- Core and installer tests: the `backend` field, ELF and CPU checks, the missing-binary message.
- Legion (x86_64) and Odin (aarch64) with the example plugin: install, call, event, update, go back, uninstall.
- Measured before and after on the Legion: start, the loader's PSS, calls.
- Full test (plan §3.3) without regressions for Python plugins after the extras are withdrawn.
