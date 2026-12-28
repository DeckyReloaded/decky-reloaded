# Full compatibility test

Status: parts A and B are built (`tests/compat/full.py`). `.github/workflows/full-compat.yml`, started by hand on GitHub, runs
both, A on four machines; `scripts/dev/full-compat.sh` runs A in WSL. C is run by hand on a device
(`scripts/dev/panels.py`), with a sample of the plugins.

The contract test (`tests/compat/`, minimal plugins) says whether the loader keeps its promises; this test says
whether real plugins notice a difference. It runs before a stable release, not on every push; two of the contract test's plugins go
through it on every change (`tests/compat/test_full.py`), so it is known to work.

Rule: every plugin is run the same way on unmodified Decky Loader, its newest stable release
(`scripts/decky_release.py`), and on DeckyReloaded. Any repeatable difference is a DeckyReloaded bug, unless
`tests/compat/known-differences.json` names the plugin, the field and the reason. A plugin that fails the same way on both
is "broken at source".

The run ends green (`IDENTICAL`) when nothing else differs. A plugin whose pinned release was taken down (HTTP 404) is
counted as "no longer published" and does not fail the run; one that could not be tested for any other reason does.

## Plugins

List of 2026-12-27: 1218 plugins with a downloadable release (121 from the official store, 1097 only on DeckyHub), 329
with the root flag. One is left out: `decky-windows-tool` ships the WinRing0 driver, which
Windows Defender quarantines. The list, addresses and SHA-256 are pinned in
`tests/compat/full-plugins.json`, so both loaders get the same ZIPs and a run can be repeated.
`tests/compat/plugin_list.py` makes the list again from both public lists, with each plugin's newest stable release.

## Three parts

| Part | Where | Plugins | Covers |
|---|---|---|---|
| A. Backend, user mode | disposable GitHub Actions machines or WSL, in a sandbox | all 1218 (root plugins run as the user) | install, load, calls, reload, disable, uninstall |
| B. Backend, root mode | disposable GitHub Actions machine, started by hand | the 329 root plugins and the 121 official ones (421 together) | the same, with real root and the switch to the normal user |
| C. Panel | Legion, in Steam | about 30 picked official plugins and my own | the panel opens, no new errors |

**Sandbox (A, B).** These are other people's programs, so no network, no Windows drives, no home folder, no access to
other processes, and a fresh `homebrew` folder per plugin. Without a network the results also do not depend on
somebody's server. Checked on WSL: `unshare` gives all of this without root.

**Panel (C).** Panels need a running Steam with an account, so they cannot run in CI. Running every panel on the
Legion would run over a thousand unreviewed programs in my Steam account; the sample leaves out plugins that
have the root flag, write to the system or the hardware, or need a login. The sample must include old-style (IIFE,
API 0) and new-style (ESM) panels, and plugins that use loader internals. Before the panels, `panels.py` checks API 3 of
`@decky/api` 1.2: a `tabsHook` patch changes the Performance tab of the Quick Access menu and is gone after `removePatch`
(first run 2026-12-12 on stable Steam: it works; Decky 3.3.1 has no API 3 there).

## One plugin, one run (A, B)

1. Start the loader with an empty `homebrew` folder. DeckyReloaded gets the folders as it installs them: the plugins outside
   `homebrew`, with links both ways, and a working folder of its own.
2. Install the ZIP through the loader's own install route, from a local file.
3. Wait for the plugin to load; record whether its process is alive.
4. Call a method that does not exist, by the new and the old route: the error must come from the plugin's process.
5. Reload, disable, enable, uninstall; stop the loader.

A plugin whose process ends by itself counts as dead on both loaders, and its calls are not compared: Decky leaves it
dead and never answers, DeckyReloaded restarts it and answers with an error. Both are intended.
So is a plugin that only Decky has to kill on stop (a Decky bug fixed in DeckyReloaded); the report counts them and
lists what else differs after the kill separately.

Differences DeckyReloaded makes on purpose are left out (`unintended` in `full.py`): a plugin that neither loader can
install (Decky leaves its files behind and says nothing, DeckyReloaded removes them and answers with an error), events a plugin sends in its
first 2 seconds, which Decky loses, and a plugin disabled while running, which Decky reports as enabled until it
restarts.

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

Part B, 2026-12-09, DeckyReloaded `e5f3692` (the code of commit `abc5502`), 401 plugins with real root: no regression
found. 360 work on Decky, 17 need the network to install, 24 are broken at source. The run itself ended with 17
differences and a red result. All but one were short programs (`curl`, `systemctl`) that one side happened to be seen
running; the test now records only programs that run for a second or longer. The last one is a Decky fault fixed in
DeckyReloaded: in Ally Companion's log, Decky reports an error for the empty line at the end of a plugin's socket.
Decky had to kill 349 of the 401 plugins on stop and DeckyReloaded none of those, so how often it happens depends on
the machine.

Part A again, 2026-12-09, with plugin calls and events going through the core (step 3 of `plugin-host.md`): the same
numbers, no regression. The 18 plugins that differed were run again with both corrections above, on the code that also
keeps a disabled plugin disabled; only SteamU still differs, as before. Part B on the same code (commit `e299b65`): the
same numbers as above, with Ally Companion and Legion Go 2 Controller different.

Part A again, 2026-12-10, with the core starting the plugins (step 4, first half): the same numbers, no regression.
SteamU differs as before, and Legion Go 2 Controller: its `_unload` starts a clean-up program that runs for some
seconds, and Decky kills the plugin before `_unload` gets that far. The last 317 plugins also ran with the loader
changing file owners itself instead of starting `chown`.

Part A again, 2026-12-10, with the list of plugins and the operations in the core (step 4, second half): the same
numbers, no regression; SteamU and Legion Go 2 Controller differ as before. Part B on the same code (commit `4972614`):
359 work, 17 need the network to install, 24 are broken at source, and only Legion Go 2 Controller differs.

Part A again, 2026-12-10, with the installer in the core (step 5, piece b): the same numbers, no regression. SteamU and
Legion Go 2 Controller differ as before, and 11 plugins without a `package.json`, all in DeckyReloaded's favour: Decky
reports "Could not download remote binaries" for them and does not load them after the install, only later;
DeckyReloaded loads them at once. They are AI Deck, Deck Localize, DeckFAQs, Decky Easytier, Decky Trailers,
DeckyDiscordIntegration, Jelly Tunes, Roku Remote, SpeedHack, SpoofDPI Armada and Wake on Controller. Afterwards the
core got two small changes the test does not reach: a failed uninstall, and which installs the store counts.

Part A again, 2026-12-10, with files, Steam's window and the panel's connection in the core (steps 5 and 6 finished): the same
numbers and the same 13 plugins as in the last run, no regression. Before it, a try with four plugins found one: the
core sent old-style panels with the line ends of the file, Decky always with `\n`. Fixed. Part B was not run on this code.

The core left only refusals to the Python backend: reloading, disabling, enabling or uninstalling a plugin that is not
loaded, and calls to one that is not loaded or has no `main.py`.

A sample of part A with the Python host in the backend's place (`--every 8`, step 7, piece a), 2026-12-10: 143 plugins,
the same as with the backend; only SteamU differs, as before. The other known ones were run by name with the same result:
AI Deck and Legion Go 2 Controller.

Part A again, 2026-12-10, without Decky's backend (step 7 finished, commit `e9eb8eb`): 1025 plugins work, 63 are broken at source,
50 need the network to install; the same 13 differ as before, and three more:

- Steamcord did not start: the host's program was called `host.py` and hid the plugin's own module `host`. Fixed, it is
  `drl_host.py` now. No other published plugin has a module with the name of something DeckyReloaded adds.
- DeckMTP and TS3 QuickAccess worked only on DeckyReloaded: they delete `LD_LIBRARY_PATH`, which released Decky always sets and
  Decky from source does not. The test sets it now.

Part B on the code with all three fixed (commit `fecc425`), 401 plugins with real root: no regression. 360 work, 17 need the network to
install, 23 are broken at source. Five differ, all known: Ally Companion, Legion Go 2 Controller, and AI Deck, Decky Easytier and SpoofDPI
Armada without a `package.json`. With Proton VPN Decky itself took too long once; the second run was identical.

Part A again at the end of stage 1c, 2026-12-11, with the install windows, update sources, crash report and connection to GitHub in the core:
1138 plugins, 1026 work, 62 are broken at source and 50 need the network to install. 13 differ, all of them known: SteamU, Legion Go 2
Controller and the 11 plugins without a `package.json`. No regression.

Part B on the same code (commit `0827b20`), 401 plugins with real root: 361 work, 17 need the network to install, 23 are broken at source.
Four differ, all known: AI Deck, Decky Easytier, SpoofDPI Armada and Legion Go 2 Controller. No regression.

Part A again, 2026-12-11, after the code review at the end of stage 1c (requests under foreign names refused, calls answered from one
place): the same numbers and the same 13 plugins. No regression. Part B on that code (commit `f9a82d4`): the same numbers and the same four
plugins as on `0827b20`. No regression.

Part C, 2026-12-10, DeckyReloaded `51ee500` on a Legion Go 2 (`scripts/dev/panels.py`): the 19 installed plugins and 31 official ones, 24
new-style and 7 old-style, each installed, opened, looked at on a game's page and removed. All 19 panels open, and 27 of the 31. The
other four fail because of their own code; nothing in them depends on the loader (read in their code, not run on Decky):

| Plugin | What happens | Why |
|---|---|---|
| CheatDeck 1.1.6 | the panel shows the error | looks for `createElement` in a Steam module that does not contain it any more |
| TabMaster 2.15.1 | the panel opens; it does not follow achievements | reads `appAchievementProgressCache.m_achievementProgress`, which is undefined in this Steam |
| PlayTime 3.3.2 | the panel stays empty when the plugin has no settings yet | expects an `Error` from `SteamClient.Storage`, Steam gives a plain object |
| Deck Shelves 2.0.0 | Steam's page hangs | outside English and Portuguese it inserts its element before itself, and its own `MutationObserver` starts that again, without end |

Safe mode did not help with the last one, as Steam's window hung and did not close. Since then the core restarts a window that hangs
([steam.md](steam.md)).

The same day on the Steam beta (client 1796769581, the build with ES modules), DeckyReloaded `9e8f954`: all 19 installed panels,
the settings, the store and safe mode after a window that hangs work as on stable.

Part C again at the end of stage 1c, 2026-12-11, DeckyReloaded `9408fdd` (the core of `50a417b`) on the same device with the stable client: the
19 installed panels and 30 of the 31 official plugins, the same as before: 27 open, CheatDeck, TabMaster and PlayTime fail as in the table.
Deck Shelves hung Steam's window right after the install, and the core restarted the window after a minute. Started again later it did not
always hang. With it and a test plugin that hangs the window 3 s after it loads, safe mode came after the third time and named Deck
Shelves, the one that had really hung the window then.

ScreenSaver 1.1.2 writes its own times into Steam's settings when it is removed (dim after 5 minutes, sleep after 10), so the device went to
sleep during the test; whoever runs the list has to set them again.

Part A at the stage 2a checkpoint, 2026-12-12, DeckyReloaded `c0a6109` (update channels, plugin logs, what's new, going back one
version, backup and restore): 1138 plugins, 1026 work, 50 need the network to install, 62 are broken at source. The same 13 differ as at the
end of stage 1c. No regression. Part C on the same code: the 19 installed panels open on the stable client; the 31 official ones were not run
again, as stage 2a does not change how panels load.
Part B on the same code (run 48985286062), 401 plugins with real root: 361 work, 17 need the network to install, 23 are broken at source.
Five differ, all known: AI Deck, Decky Easytier, SpoofDPI Armada, Legion Go 2 Controller and Ally Companion. No regression.

Part A at the stage 2b checkpoint, 2026-12-12, DeckyReloaded `4a79ee3` (DRL detection, more `plugin.json` fields, events): 1138 plugins,
1026 work, 50 need the network to install, 62 are broken at source. The same 13 differ as at stage 2a, in the same fields. No regression.
Part B on the same code (run 49002338896): 361 work, 17 need the network to install, 23 are broken at source; the same five differ. No
regression.

Part A before 1.0.0-pre.1, 2026-12-25, on the code without the list of blocked plugins, compared with Decky Loader 4.0.0: a new list of
1195 plugins. 1117 work on Decky, 50 need the network to install, 28 are broken at source; Decky had to kill 237 on stop, DeckyReloaded none
of those. SteamU and the 11 plugins without a `package.json` differ as before, and three more:

- Screen Recorder: only Decky logs an error, a `BrokenPipeError`, because it closes the socket while the plugin still sends.
- Launch Curtain is for Windows only. It refuses to write through the link to `homebrew/data`.
- **Cornerman does not work fully on DeckyReloaded**: its daemon does not start. It takes its own folder out of `sys.path` by the path it was
  started with, but Python resolves the link `~/homebrew/plugins` there, so its `http` package hides Python's. One word in the plugin fixes
  it (`realpath` for `abspath`).

Part B on commit `c1c8c90` (run 51851787102), 414 plugins with real root: 383 work, 17 need the network to install, 14 are broken at source.
Four differ, all known: AI Deck, Decky Easytier, SpoofDPI Armada and Ally Companion. No regression.

Both parts on GitHub, 2026-12-28, on the code of 1.0.0-pre.3 (run 52353055052), compared with Decky Loader 4.0.0: a new list of 1218 plugins.
Part A: 1142 work on Decky, 49 need the network to install, 27 are broken at source; Decky had to kill 590 on stop, DeckyReloaded none of
those. 13 differ, all known: SteamU, Cornerman, DeckShare and ten without a `package.json`. Part B, 421 plugins with real root: 390 work, 17
need the network to install, 14 are broken at source; AI Deck, Decky Easytier and SpoofDPI Armada differ. No regression.
One plugin, Timeout, was not tested in that run, which failed for it: the file of its release was replaced four minutes after the
start. With the new file it was run alone afterwards, on the same code: `IDENTICAL`. It is in the numbers above.

## What it does not prove

- Plugin functions that need the network, a game, SteamOS services or hardware are only started, not exercised.
- Plugins that download binaries on install do not get them, so their install is not covered. Since step 5 neither is
  their start: DeckyReloaded removes what could not be installed completely, Decky leaves it behind. (39 plugins; the
  other 11 that Decky reports this way are those without a `package.json` above.)
- Panels outside the sample are not opened. Their files are served and compared, not run.
- The loaders run from source, not as released, and without the user's other plugins.
- Without root (part A) the loader's own ownership changes are switched off (`CHOWN_PLUGIN_PATH=0`): in that mode they
  set off Decky's file watcher in an endless loop. Part B covers them.
- arm64 is not covered.
