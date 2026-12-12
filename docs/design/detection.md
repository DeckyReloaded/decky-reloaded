# How a plugin knows it runs on DeckyReloaded

A plugin can check where it runs, in its backend and in its panel, with nothing to import and nothing to declare. On Decky
Loader the same check simply finds nothing, so one plugin works on both loaders without a separate version.

| Where | On DeckyReloaded | On Decky Loader |
|---|---|---|
| Backend (Python) | `DRL_VERSION`, e.g. `0.1.0`; `DRL_FEATURES`, e.g. `permissions,updates,resources` | not set |
| Panel (TypeScript) | `window.DeckyReloaded`: `{ version: "0.1.0", features: ["permissions", "updates"] }`, read-only | `undefined` |

```python
import os
on_drl = os.getenv("DRL_VERSION") is not None
features = set(filter(None, os.getenv("DRL_FEATURES", "").split(",")))
```

```ts
const drl = (window as any).DeckyReloaded as { version: string; features: readonly string[] } | undefined;
const hasUpdates = drl?.features.includes('updates') ?? false;
```

- The version has no leading `v` (unlike `DECKY_VERSION`, which DeckyReloaded keeps as Decky has it). A build from source
  says `dev`.
- Ask for a feature, not for a version: a feature name is only ever added, never taken away or renamed.
- `window.DeckyReloaded` is set before any plugin is loaded. Programs a plugin starts inherit both variables.
- Everything in `decky_reloaded` of `plugin.json` is optional: a plugin without it works as it does on Decky.

## Features

| Name | What the plugin can use |
|---|---|
| `permissions` | `decky_reloaded.permissions` in `plugin.json`: what the plugin uses, shown before it is installed |
| `updates` | `decky_reloaded.updates` in `plugin.json`: its own source of updates ([plugin-updates.md](plugin-updates.md)) |
| `resources`, `min_version`, `cleanup` | the fields of the same name in `decky_reloaded` ([install-window.md](install-window.md)) |
| `events` | game start and end, sleep and wake-up ([events.md](events.md)) |

## Where it comes from

The list is `FEATURES` in `crates/drl-core/src/lib.rs`. The core gives it to the Python host as `DRL_FEATURES`; the host
adds `DRL_VERSION` (its own version, the one the core learns in the host's `hello`), and every plugin inherits both. The
panel asks for both with `drl/about` (`manager.rs`) before it loads plugins. The contract test does not see either
variable: it compares only Decky's.
