# Measurements

Start, stop, memory and idle CPU of the loader, on the Legion Go 2 (x86_64) and on the AYN Odin 3 (aarch64). The newest
comparison, with Decky Loader 4.0.0, is [2026-12-25-legion.md](2026-12-25-legion.md); the README takes its numbers from
there. The older reports compare with Decky Loader 3.3.1 or with earlier builds of DeckyReloaded.

## Method

[scripts/measure-loader.py](../../scripts/measure-loader.py) runs on the device as root, against the loader that is
installed and running (`plugin_loader` for Decky Loader, `decky-reloaded` for DeckyReloaded). Each run:

| Value | How |
|---|---|
| `stop_s` | time of `systemctl stop`, plugins' `_unload` included |
| `ready_s` | from `systemctl start` until `127.0.0.1:1337/auth/token` answers: Decky's backend is up, or DeckyReloaded has started every plugin |
| `plugins_s` | from `systemctl start` until every enabled plugin is logged as `Loaded` |
| `processes` | processes in the service's cgroup after 60 s |
| `pss_mib` | sum of PSS of those processes (shared pages counted once): the main memory figure |
| `rss_mib`, `cgroup_mib` | RSS sum and the cgroup's `memory.current` (includes page cache), for reference |
| `cpu_idle_pct` | the cgroup's CPU time over the next 60 s, in % of one core, with the device idle in Game Mode |
| `cpu_by_process` | the same 60 s split by process (`/proc/<pid>/stat`), the busiest first; processes that used none are left out |
| `panel_s` | from `systemctl start` until Steam's page, which the loader reloads, lists every enabled plugin: the Quick Access menu is ready |
| `steam_heap_mib` | the JavaScript heap of Steam's page after the settling time (`performance.memory`) |

Three runs per case; the tables show medians and the JSON files every run. "No plugins" disables every plugin in
`loader.json` for the measurement (the list is put back afterwards); "with plugins" uses the same plugin set on both
loaders.

`panel_s` starts with the loader, not with Steam: a start of the device also waits for Steam.

## Installing

`--install MB` builds a test plugin of MB megabytes that do not compress, serves it from the device and installs it
as the panel does: the install window looks into the file first, then the user agrees (`drl/confirm_install`). It
reads `VmHWM`, the core's peak memory, before and after, and removes the plugin.
[scripts/measure-core.sh](../../scripts/measure-core.sh) gives the core process alone: its PSS and its threads.

## Plugin calls

`--calls N` measures calls instead of start and memory: it adds a small test plugin, restarts the loader, and times
calls from Steam's own page over the panel's connection. Afterwards it removes the plugin and restarts the loader.

| Value | How |
|---|---|
| `ping_ms` | N calls of `utilities/ping`, which no plugin takes part in |
| `echo_ms` | N calls of a plugin method that returns its argument, each after the previous reply |
| `echo_100kb_ms` | the same with 100 KB of text, N/10 calls |
| `parallel_calls_per_s` | N calls sent at once, until the last reply |
| `first_call_after_start_ms` | a call right after the plugin was reloaded, 5 times |

Three runs take about 6 minutes: start it in the background (`systemd-run`) with its output in a file.
