# How a plugin knows it runs on DeckyReloaded

Only plugins with a backend in Rust can tell ([rust-plugins.md](rust-plugins.md)). Python plugins get Decky Loader's
environment and nothing more, so they cannot tell the two loaders apart.

| Variable, in a backend in Rust | Example | Under Decky Loader (the `main.py` shim) |
|---|---|---|
| `DRL_VERSION` | `1.0.0` | not set |
| `DRL_PLUGIN_PROTOCOL` | `1` | not set |
| `DRL_PLUGIN_SOCKET` | the socket the backend serves | not set: the shim passes its own |

- The version has no leading `v`. A build from source says `dev`.
- `DECKY_VERSION` is the Decky Loader that DeckyReloaded was compared with, its newest stable release when the build was
  packed (`v` and the number), not DeckyReloaded's own version: a plugin that needs Decky 3.x would read DeckyReloaded's 1.x as
  an old Decky and turn features off. Run from source it is `dev`, as Decky from source says.
- The panel of a plugin learns it from its own backend; there is no `window.DeckyReloaded`.

## In the panel

- `updater/get_version_info` gives plugins Decky Loader's version (`DECKY_VERSION`) as `current`. DeckyReloaded's own is in
  `drl/version_info`, for its own panel.
- `drl/about` returns DeckyReloaded's version, for scripts.
