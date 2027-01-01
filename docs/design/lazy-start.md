# Starting a backend on first use

Not built. A proposal, to be decided after the check in "First, measure".

Each Python backend takes about 17 MiB while idle (7 take 121 MiB,
[Legion Go 2, 2026-12-25](../measurements/2026-12-25-legion.md)). A backend that only answers its panel need not run
before the first question.

## First, measure

Every plugin's panel is loaded at the start, and one that calls its backend right then starts it at once: nothing is
saved. Before building this, count in the log of a device with many plugins which backends get no call from loading
until the Quick Access menu is used. If hardly any, drop the idea.

## Opt-in only

A backend may work without being asked: timers, watching files, events to its panel. The loader cannot tell. So only a
plugin that says so starts late, in `plugin.json`:

```json
"decky_reloaded": { "start": "on_first_call" }
```

Decky Loader ignores the key and starts the plugin as always.

## How it would work

- The core loads the plugin, its panel included, and starts no process.
- The first call starts it; calls that arrive meanwhile wait, in order, as during a reload. Then it runs until the
  loader stops: ending it again would lose what it holds in memory.
- `_migration` and `_main` run at that first start. A plugin that must migrate right after an update must not opt in.
- Uninstalling a backend that never ran starts it first, so `_uninstall` runs.
- A start that fails answers the waiting calls with the error and counts for the supervisor as a crash does.
- Safe mode and turned-off plugins are as before.
- The panel's plugin list says "not started yet" instead of showing no memory.

## Limits

- The first call takes as long as a start does.
- It helps only plugins whose authors add the key.
