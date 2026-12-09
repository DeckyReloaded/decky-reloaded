# Full compatibility test

Status: part A is built (`tests/compat/full.py`, run with `scripts/dev/full-compat.sh`); B is written
(`.github/workflows/full-compat.yml`) but has not run yet; C is not built.

The contract test (`tests/compat/`, 6 minimal plugins) says whether the loader keeps its promises; this test says
whether real plugins notice a difference. It runs before a stage checkpoint, not on every push.

Rule: every plugin is run the same way on unmodified Decky Loader (`main@374ac9b`) and on DeckyReloaded. Any
repeatable difference is a DeckyReloaded bug. A plugin that fails the same way on both is "broken at source".

## Plugins

Survey of 2026-12-09: 1139 plugins with a downloadable release (118 from the official store, 1021 only on DeckyHub),
1116 with a backend, 312 with the root flag. One is left out: `decky-windows-tool` ships the WinRing0 driver, which
Windows Defender quarantines. The list, addresses and SHA-256 are pinned in
`tests/compat/full-plugins.json`, so both loaders get the same ZIPs and a run can be repeated.

## Three parts

| Part | Where | Plugins | Covers |
|---|---|---|---|
| A. Backend, user mode | WSL, in a sandbox | all 1138 (root plugins run as the user) | install, load, calls, reload, disable, uninstall |
| B. Backend, root mode | disposable GitHub Actions machine, started by hand | the 312 root plugins and the 118 official ones (401 together) | the same, with real root and the switch to the normal user |
| C. Panel | Legion, in Steam | about 30 picked official plugins and the owner's own | the panel opens, no new errors |

**Sandbox (A, B).** These are other people's programs, so no network, no Windows drives, no home folder, no access to
other processes, and a fresh `homebrew` folder per plugin. Without a network the results also do not depend on
somebody's server. Checked on WSL: `unshare` gives all of this without root.

**Panel (C).** Panels need a running Steam with an account, so they cannot run in CI. Running every panel on the
Legion would run over a thousand unreviewed programs in the owner's Steam account; the sample leaves out plugins that
have the root flag, write to the system or the hardware, or need a login. The sample must include old-style (IIFE,
API 0) and new-style (ESM) panels, and plugins that use loader internals.

## One plugin, one run (A, B)

1. Start the loader with an empty `homebrew` folder.
2. Install the ZIP through the loader's own install route, from a local file.
3. Wait for the plugin to load; record whether its process is alive.
4. Call a method that does not exist, by the new and the old route: the error must come from the plugin's process.
5. Reload, disable, enable, uninstall; stop the loader.

A plugin whose process ends by itself counts as dead on both loaders, and its calls are not compared: Decky leaves it
dead and never answers, DeckyReloaded restarts it and answers with an error. Both are intended.
So is a plugin that only Decky has to kill on stop (a Decky bug fixed in DeckyReloaded); the report counts them and
lists what else differs after the kill separately.

Compared: the answers, events, process state after each step, kinds of errors in the loader and plugin logs, files left
in `settings`, `data`, `logs` and `plugins`, leftover processes. Times, paths, process ids and ports are normalized as
in `tests/compat/run.py`. A difference is repeated twice on both loaders, with
longer waits, and counts only if it stays.

## Results

Part A, 2026-12-09, DeckyReloaded `e5f3692`, 1138 plugins: no regression found.

| | Plugins |
|---|---|
| Work on Decky | 1025 |
| Need the network to install (`remote_binary`), so only their start after "enable" is compared | 50 |
| Broken at source: 38 cannot be installed or loaded from their ZIP, 25 fail at start | 63 |
| Different on DeckyReloaded | 1 |
| Killed on stop by Decky, not by DeckyReloaded | 171 |

The one difference is in DeckyReloaded's favour. SteamU ends its own process 1.5 s after the stop request, which on
Decky is before `_unload` and `_uninstall` ever run, so its files stay behind; on DeckyReloaded both run.

Plugins whose result differed, or whose process was seen as dead, were run again after corrections to the test itself.

## What it does not prove

- Plugin functions that need the network, a game, SteamOS services or hardware are only started, not exercised.
- Plugins that download binaries on install (50) do not get them, so their install is not covered.
- Panels outside the sample are not opened. Their files are served and compared, not run.
- The loaders run from source, not as the released PyInstaller binary, and without the user's other plugins.
- Without root (part A) the loader's own ownership changes are switched off (`CHOWN_PLUGIN_PATH=0`): in that mode they
  set off Decky's file watcher in an endless loop. Part B covers them.
- arm64 is not covered.
