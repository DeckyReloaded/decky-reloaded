# Events for plugins

DeckyReloaded tells plugins when a game starts or ends and when the device goes to sleep or wakes up. A plugin only
writes the methods or listeners it wants; nothing to import, nothing in `plugin.json`. Decky Loader never calls them,
so on Decky the plugin keeps doing what it does today. The feature's name is `events` ([detection.md](detection.md)).

| Event | Backend method of `Plugin` | Panel, with `addEventListener` from `@decky/api` | Arguments |
|---|---|---|---|
| A game starts | `async def _drl_game_start(self, appid)` | `drl/game_start` | Steam's app id; 0 for a non-Steam game |
| A game ends | `async def _drl_game_stop(self, appid)` | `drl/game_stop` | the same |
| The device goes to sleep | `async def _drl_suspend(self)` | `drl/suspend` | none |
| The device woke up | `async def _drl_resume(self)` | `drl/resume` | none |

```python
class Plugin:
    async def _drl_suspend(self):
        restore_fan_curve()  # sleep waits for this, up to 3 s

    async def _drl_game_start(self, appid):
        decky.logger.info(f"game {appid} started")
```

```ts
addEventListener('drl/resume', () => refresh());
```

- **Sleep waits for the plugins**, up to 3 seconds altogether (decided so; logind allows 5). A plugin that takes
  longer does not hold the device awake. The other events wait for nobody.
- A method that raises is written to the plugin's log; the others still get the event.
- Every running plugin gets every event, in no particular order between plugins.
- Legacy plugins (`api_version` 0) get `self` as with their other methods.

## Where they come from

| Event | Source |
|---|---|
| Games | the panel, from Steam's `GameSessions.RegisterForAppLifetimeNotifications`; it tells its own plugins at once and the core with `drl/game(appid, running)` |
| Sleep | the core, from logind's `PrepareForSleep`, read with `busctl monitor`; a delay lock from `systemd-inhibit --mode=delay` is held while awake and let go once the plugins are done. Then the core tells the panel (`drl/suspend`, `drl/resume`) |

Sleep comes from logind and not from Steam, so it does not depend on Steam's API (its resume notification moved in the
2025 beta) and it reaches the backends also when the panel is not running. Only logind's own signal counts: the match
names its sender.

In the panel only plugins that are running get the events: a turned off or uninstalled plugin's listeners stay registered
with `@decky/api`, so the panel checks that the plugin is loaded (`plugin-loader.tsx`, `tellPlugins`).

The core reaches a plugin's backend on a connection of its own to the plugin's socket with one line,
`{"drl_event": "<event>", "args": [...]}`, and the plugin answers `{}` once its method has returned, or at once without
one (`sandboxed_plugin.py`, `plugins.rs` `tell_all`, `sleep.rs`).
