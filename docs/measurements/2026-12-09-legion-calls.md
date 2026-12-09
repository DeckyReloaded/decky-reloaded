# Plugin calls on the Legion Go 2, 2026-12-09

Calls before and after step 3 of the Rust core ([../design/plugin-host.md](../design/plugin-host.md)): until then a
call went panel → core → Python backend → plugin, since then panel → core → plugin. 19 plugins, Game Mode, no game.
Method: [README.md](README.md#plugin-calls), `--calls 1000 --runs 3 --settle 30`; the middle value of three runs. Every
run is in [2026-12-09-legion/](2026-12-09-legion/): `drl-43befd4-calls`, `drl-before-step3-*`, `drl-step3-*`.

| Value | `43befd4` | Two faults fixed | Step 3 |
|---|---|---|---|
| `ping` (the core answers), p50 / p95 | 0.1 / 0.2 ms | 0.1 / 0.3 ms | 0.1 / 0.3 ms |
| plugin call, one after another, p50 / p95 | 41.1 / 42.8 ms | 0.4 / 0.8 ms | 0.2 / 0.6 ms |
| plugin call, 100 KB there and back, p50 / p95 | 3.6 / 6.0 ms | 4.0 / 6.5 ms | 3.1 / 4.6 ms |
| first call after the plugin's start, p50 / slowest of 5 | 2.0 / 5.6 s | 2.0 / 2.0 s | 0.05 / 0.05 s |
| 1000 calls at once | 12 225 calls/s | 12 361 calls/s | 14 599 calls/s |

Start and memory did not change (`--runs 3` with the same two builds): ready after 1.65 and 1.64 s, PSS 397 and
399 MiB, idle CPU 0.95 and 0.93 %.

Calls on an unchanged Decky Loader were not measured.

## Two faults of our own found by the first measurement

Neither is in Decky. Both were fixed before step 3, so that it is compared with a working path.

1. **Every small call waited about 41 ms in the core.** The core did not set `TCP_NODELAY` on its sockets, so a small
   message sent right after another waited for the receiver's delayed ACK. Set on both sides now; a test covers it.
2. **The frontend's entry file ran twice and the two copies cut each other off every 5 s.** Steam loads
   `index.js?v=<version>`, while the built chunks imported `./index.js`: two addresses, so two modules, each with its
   own WebSocket. `/ws` takes one connection, so each copy closed the other's and came back after 5 s, and a call made
   meanwhile waited. Since `0e797d8`, where `index.ts` began to import `steam-ui` directly and shared code moved into
   the entry file. Now the entry has no static imports, and the build fails if a chunk imports it.
