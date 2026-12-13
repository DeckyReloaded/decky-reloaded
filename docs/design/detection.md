# How a plugin knows it runs on DeckyReloaded

Only plugins with a backend in Rust can tell ([rust-plugins.md](rust-plugins.md)). Python plugins get Decky Loader's
environment and nothing more, so they cannot tell the two loaders apart.

| Variable, in a backend in Rust | Example | Under Decky Loader (the `main.py` shim) |
|---|---|---|
| `DRL_VERSION` | `0.1.0` | not set |
| `DRL_FEATURES` | `permissions,updates,resources,min_version,cleanup,events` | not set |
| `DRL_PLUGIN_PROTOCOL` | `1` | not set |
| `DRL_PLUGIN_SOCKET` | the socket the backend serves | not set: the shim passes its own |

- The version has no leading `v`. A build from source says `dev`.
- `DECKY_VERSION` is `v3.3.1`, the Decky Loader whose contract DeckyReloaded keeps, not DeckyReloaded's own version: a plugin
  that needs Decky 3.x would read DeckyReloaded's 1.x as an old Decky and turn features off.
- Ask for a feature, not for a version: a feature name is only ever added, never taken away or renamed.
- The panel of a plugin learns it from its own backend; there is no `window.DeckyReloaded`.

## Features

| Name | What the plugin can use |
|---|---|
| `permissions` | `decky_reloaded.permissions` in `plugin.json`: what the plugin uses, shown before it is installed |
| `updates` | `decky_reloaded.updates` in `plugin.json`: its own source of updates ([plugin-updates.md](plugin-updates.md)) |
| `resources`, `min_version`, `cleanup` | the fields of the same name in `decky_reloaded` ([install-window.md](install-window.md)) |
| `events` | game start and end, sleep and wake-up ([events.md](events.md)) |

## Where it comes from

The list is `FEATURES` in `crates/drl-core/src/lib.rs`. The core gives it to the Python host as `DRL_FEATURES`; the host
takes it out of its own environment, so Python plugins never see it, and puts it, `DRL_VERSION` and `DRL_PLUGIN_PROTOCOL`
into a backend in Rust's environment when it starts one (`forkhost.py`). The panel of DeckyReloaded itself asks with
`drl/about` (`manager.rs`).
