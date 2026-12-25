# For plugin authors

## Plugins in Python: nothing to change

A plugin made for Decky Loader is a plugin for DeckyReloaded. Build it from
[Decky's plugin template](https://github.com/SteamDeckHomebrew/decky-plugin-template) and test it on Decky Loader as usual;
DeckyReloaded runs it the same way:

- the same `decky` module (`decky_plugin` too), the same `DECKY_*` variables and folders
  (`~/homebrew/settings/<plugin>`, `data`, `logs`), `_main`, `_unload`, `_uninstall` and `_migration`;
- the same `@decky/api` calls and events in the panel, and the same globals (`window.DFL`, `DeckyPluginLoader`);
- `flags: ["root"]` runs the backend as root, as on Decky Loader.

Every plugin of the plugin lists is checked against unchanged Decky Loader before 1.0.0-pre.1 and before every stable
release ([releases.md](releases.md)); what differs is in [known differences](compat/known-differences.md). If your plugin
works on Decky Loader and not here, that is a bug in DeckyReloaded: please open an issue.

What is different, and why it should not matter:

- **Where the files are.** The plugin's files are in `/home/.decky-reloaded/plugins/<plugin>`, a folder only root can
  change; `~/homebrew/plugins` leads there, and `DECKY_PLUGIN_DIR` is still `~/homebrew/plugins/<plugin>`. A backend without
  root cannot write into its own plugin folder here (on Decky Loader it can, and loses it at every update): keep what
  you write in `DECKY_PLUGIN_SETTINGS_DIR`, `DECKY_PLUGIN_RUNTIME_DIR` or `DECKY_PLUGIN_LOG_DIR`. `__file__` is in
  `/home/.decky-reloaded/plugins`: use it for the plugin's own files, and `DECKY_HOME` to find `~/homebrew`.
- **Programs your plugin leaves running are ended** (SIGTERM) when it is turned off, uninstalled, reloaded, updated or
  crashes; Decky Loader leaves them running. Start one that has to stay with `start_new_session=True`.
- **A plugin the user turned off stays off** after an update or a reinstall; Decky Loader turns it on again.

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

Calls and events that start with `drl/` are private to DeckyReloaded's own panel. They may change or disappear in any
version, so do not use them in a plugin.

## Plugins with a backend in Rust

A plugin's backend can be a Rust program instead of `main.py`: it uses less memory and starts sooner, can
ask to be started again, and still runs on Decky Loader through a small `main.py`. Start here: [plugins/rust.md](plugins/rust.md),
the `drl-plugin` library and the
[plugin template](https://github.com/DeckyReloaded/rust-plugin-template).

## Getting your plugin to users

DeckyReloaded keeps no plugin list of its own. Add your plugin to DeckyHub or Decky Extended, which DeckyReloaded reads
by default; users can also add your GitHub repository as a source, or install the ZIP from a release.
