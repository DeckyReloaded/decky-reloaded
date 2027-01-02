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

The address is one of these, always with `https://`:

- your GitHub repository, `https://github.com/you/your-plugin`: the newest release that is not a prerelease, and its ZIP.
  Only one file of the release may have `.zip` in its name (a `plugin.zip.sha256` counts too), else the release is skipped.
  Its tag must hold the version number, the same as `version` in `package.json`: `v1.2.3` for `1.2.3`;
- a plugin list in [DeckyReloaded's format](source-format.md), an address that ends in `.json`. Use it when your releases have
  several ZIPs: the list names the right one.

Any other address is ignored, with a line in the loader's log.

Updates come only from the same author or from the address your plugin names; a version from another author is offered
separately. The user is asked when the address changes. Python plugins get nothing else from DeckyReloaded: the Decky Loader API is the whole API.

Calls and events that start with `drl/` are private to DeckyReloaded's own panel. They may change or disappear in any
version, so do not use them in a plugin.

### A backend that only answers its panel

Add this to `plugin.json` and DeckyReloaded starts your backend at its first call instead of with the loader, which saves
the memory of one that is never asked. Decky Loader ignores it. Do not add it when your backend works on its own (timers,
watching files, events to the panel) or has to migrate right after an update: [design/lazy-start.md](design/lazy-start.md).

```json
"decky_reloaded": { "start": "on_first_call" }
```

## Plugins with a backend in Rust

A plugin's backend can be a Rust program instead of `main.py`: it uses less memory and starts sooner, can
ask to be started again, and still runs on Decky Loader through a small `main.py`. Start here: [plugins/rust.md](plugins/rust.md),
the `drl-plugin` library and the
[plugin template](https://github.com/DeckyReloaded/rust-plugin-template).

## Getting your plugin to users

DeckyReloaded keeps no plugin list of its own. Add your plugin to
[DeckyHub](https://github.com/mazillka/deckyhub-registry) or [Decky Extended](https://decky-extended-plugins.beallio.com/),
which DeckyReloaded reads by default; users can also add your GitHub repository as a source (it needs `plugin.json` at its root,
and releases as above), or install the ZIP from a release.
