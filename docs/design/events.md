# Events for plugins

**Not in 1.0, planned for later** (decided 2026-12-14): no plugin gets these events at launch. The code was removed in one commit (the `drl/game` route, `sleep.rs`, `tell_all`, `Event` and
`on_event` in `drl-plugin`, the `events` feature); bringing it back starts from that commit. The design below is what it was.

DeckyReloaded tells backends in Rust when a game starts or ends and when the device goes to sleep or wakes up
([rust-plugins.md](rust-plugins.md)). Python plugins get Decky Loader's API only, so none of these; under Decky Loader a
Rust plugin gets none either and does what it would do without them. The feature's name is `events`
([detection.md](detection.md)).

| Event | Line to the backend | Arguments |
|---|---|---|
| A game starts | `{"drl_event": "game_start", "args": [appid]}` | Steam's app id; 0 for a non-Steam game |
| A game ends | `{"drl_event": "game_stop", "args": [appid]}` | the same |
| The device goes to sleep | `{"drl_event": "suspend", "args": []}` | none |
| The device woke up | `{"drl_event": "resume", "args": []}` | none |

The backend answers `{}` once it has handled the event. The `drl-plugin` library turns these into callbacks. A plugin that
wants them in its panel sends its own event from the backend (`emit`).

- **Sleep waits for the plugins**, up to 3 seconds altogether (decided so; logind allows 5). A plugin that takes
  longer does not hold the device awake. The other events wait for nobody.
- Every running backend in Rust gets every event, in no particular order between plugins.

## Where they come from

| Event | Source |
|---|---|
| Games | the panel, from Steam's `GameSessions.RegisterForAppLifetimeNotifications`; it tells the core with `drl/game(appid, running)` |
| Sleep | the core, from logind's `PrepareForSleep`, read with `busctl monitor`; a delay lock from `systemd-inhibit --mode=delay` is held while awake and let go once the plugins are done |

Sleep comes from logind and not from Steam, so it does not depend on Steam's API (its resume notification moved in the
2025 beta) and it reaches the backends also when the panel is not running. Only logind's own signal counts: the match
names its sender.

The core reaches a backend on a connection of its own to the plugin's socket, with the one line above (`plugins.rs`
`tell_all`, `sleep.rs`). Only processes the host started as backends in Rust get it (`native` in `plugin_started`).
