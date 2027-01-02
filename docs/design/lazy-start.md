# Starting a backend on first use

Each Python backend takes about 17 MiB while idle (7 take 121 MiB,
[Legion Go 2, 2026-12-25](../measurements/2026-12-25-legion.md)). A backend that only answers its panel need not run
before the first question.

## Opt-in only

A backend may work without being asked: timers, watching files, events to its panel. The loader cannot tell. So only a
plugin that says so starts late, in `plugin.json`:

```json
"decky_reloaded": { "start": "on_first_call" }
```

Decky Loader ignores the key and starts the plugin as always.

## How it works

- The core loads the plugin, its panel included, and starts no process.
- The first call starts it; calls that arrive meanwhile wait, in order. Then it runs until the loader stops or the plugin
  is loaded again.
- `_migration` and `_main` run at that first start. A plugin that must migrate right after an update must not opt in.
- A panel that calls its backend as soon as it loads gains nothing.
- Uninstalling a backend that never ran starts it first, so `_uninstall` runs.
- A start that fails answers the waiting calls with an error; the next call tries again.
- A backend that crashed is started again at once, as any other.
- Safe mode and turned-off plugins are as before.

## Limits

- The first call takes as long as a start does.
- It helps only plugins whose authors add the key.
- The plugin list says `Starts when first used` until then; the Quick Access menu does not.
- Not measured: how many plugins' panels call their backend at once, and how much memory this saves on a device.
