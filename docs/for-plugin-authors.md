# For plugin authors

## Plugins in Python: nothing to change

A plugin made for Decky Loader is a plugin for DeckyReloaded. Build it from
[Decky's plugin template](https://github.com/SteamDeckHomebrew/decky-plugin-template) and test it on Decky Loader as usual;
DeckyReloaded runs it the same way:

- the same `decky` module (`decky_plugin` too), the same `DECKY_*` variables and folders
  (`~/homebrew/settings/<plugin>`, `data`, `logs`), `_main`, `_unload`, `_uninstall` and `_migration`;
- the same `@decky/api` calls and events in the panel, and the same globals (`window.DFL`, `DeckyPluginLoader`);
- `flags: ["root"]` runs the backend as root, as on Decky Loader.

Every plugin of the plugin lists is checked against unchanged Decky Loader before 1.0.0-rc.1 and before every stable
release ([releases.md](releases.md)); what differs is in [known differences](compat/known-differences.md). If your plugin
works on Decky Loader and not here, that is a bug in DeckyReloaded: please open an issue.

What is different, and why it should not matter:

- **Where the files are.** The plugin's files are in `/home/.decky-reloaded/plugins/<plugin>`, a folder only root can
  change; `~/homebrew/plugins` leads there, and `DECKY_PLUGIN_DIR` is still `~/homebrew/plugins/<plugin>`. A backend without
  root cannot write into its own plugin folder here (on Decky Loader it can, and loses it at every update): keep what
  you write in `DECKY_PLUGIN_SETTINGS_DIR`, `DECKY_PLUGIN_RUNTIME_DIR` or `DECKY_PLUGIN_LOG_DIR`.
- **A plugin the user turned off stays off** after an update or a reinstall; Decky Loader turns it on again.
- **`window.DFL`** is `@decky/ui` 4.16 on stable Steam and 5.x on beta Steam, picked when Steam starts. A plugin built
  with 5.x that calls a 5.x-only finder (`findVar` and similar) gets an empty result on stable Steam instead of an
  error: check the result and fall back.

### Updates without an updater of your own

One optional field in `plugin.json` lets DeckyReloaded find and install your updates, wherever the plugin was installed
from. Decky Loader ignores it.

```json
"decky_reloaded": {
  "updates": "https://github.com/you/your-plugin"
}
```

The address is your GitHub repository (the newest release that is not a prerelease, and its ZIP) or a plugin list in
[DeckyReloaded's format](source-format.md). Updates come only from the same author; the user is asked when the address
changes. Python plugins get nothing else from DeckyReloaded: the Decky Loader API is the whole API.

## Plugins with a backend in Rust

A plugin's backend can be a Rust program instead of `main.py`: it uses less memory and starts sooner, gets
DeckyReloaded's own features (a restart of its backend, what it uses shown
before install), and still runs on Decky Loader through a small `main.py`. Start here: [plugins/rust.md](plugins/rust.md),
the `drl-plugin` library and the
[plugin template](https://github.com/DeckyReloaded/rust-plugin-template).

## Getting your plugin to users

DeckyReloaded keeps no plugin list of its own. Add your plugin to DeckyHub or Decky Extended, which DeckyReloaded reads
by default; users can also add your GitHub repository as a source, or install the ZIP from a release.
