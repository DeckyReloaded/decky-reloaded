# Writing a plugin with a backend in Rust

A plugin's backend can be a program in Rust instead of a `main.py`. On DeckyReloaded it runs without Python: a typical
backend takes 7 to 10 MiB instead of 22 to 32 and starts about 40 % sooner (measured on a Legion Go 2). The same plugin
also runs on Decky Loader, through a small `main.py` that this library provides. How the loader does it:
[design/rust-plugins.md](../design/rust-plugins.md).

The panel stays what it is in any plugin: JavaScript built from Decky's plugin template, calling the backend with
`callable` from `@decky/api` and listening with `addEventListener`.

## The files

```
plugin.json          the plugin's manifest, below
package.json         name and version, as in any plugin
main.py              crates/drl-plugin/shim/main.py, unchanged: only Decky Loader runs it
dist/index.js        the panel
Cargo.toml, src/     the backend: a binary called `backend`
```

`plugin.json`:

```json
{
  "name": "My Plugin",
  "author": "me",
  "flags": [],
  "api_version": 1,
  "decky_reloaded": {
    "backend": { "x86_64": "bin/backend-x86_64", "aarch64": "bin/backend-aarch64" },
    "protocol": 1
  }
}
```

- `api_version` is 1: the panel calls methods with a list of arguments.
- `backend` names a program for each processor; leave one out and the plugin is not offered there. DeckyReloaded
  refuses to install a plugin with no program for the device, and one whose `protocol` is newer than its own.
- `flags` work as for any plugin: with `root` the backend runs as root.
- The rest of `decky_reloaded`, all optional, is for plugins with a backend in Rust only, except `updates`, which a
  Python plugin may use as well:

| Field | What it does |
|---|---|
| `permissions` | what the plugin uses (`hardware`, `network`, `games`), shown before it is installed |
| `resources` | what it changes on the device (`tdp`, `fan`, …): a warning when another plugin changes the same |
| `min_version` | the oldest DeckyReloaded it is made for: older ones show a warning |
| `cleanup` | its files outside `~/homebrew` (`~/.config/…`, `~/.cache/…`, `~/.local/share/…`, `~/.local/state/…`; never Steam's `~/.local/share/Steam`), deleted with its data |
| `updates` | its own source of updates: a GitHub repository or a list ([source-format.md](../source-format.md)) |

## The backend

`Cargo.toml`:

```toml
[[bin]]
name = "backend"
path = "src/main.rs"

[dependencies]
drl-plugin = "0.1"
```

`src/main.rs`:

```rust
use drl_plugin::{Event, Plugin, Settings, emit, info, json};

fn main() {
    Plugin::new()
        .method("add", |args| async move {
            Ok(json!(args[0].as_i64().unwrap_or(0) + args[1].as_i64().unwrap_or(0)))
        })
        .on_main(|| async { info!("started") })
        .on_event(|event| async move {
            if event == Event::Suspend {
                // the device waits for this, up to 3 s for all plugins together
            }
        })
        .on_unload(|| async { info!("stopping") })
        .run()
}
```

| What | In Python | Here |
|---|---|---|
| a method the panel calls | `async def add(self, a, b)` | `.method("add", \|args\| async move { … })`; an `Err(text)` is the exception the panel gets |
| start, migration, stop, uninstall | `_main`, `_migration`, `_unload`, `_uninstall` | `.on_main`, `.on_migration`, `.on_unload`, `.on_uninstall` |
| an event for the panel | `await decky.emit("name", *args)` | `emit("name", vec![…])` |
| the log | `decky.logger.info(…)` | `info!`, `warn!`, `error!`: the same file, named and rotated as Decky does |
| folders | `decky.DECKY_PLUGIN_SETTINGS_DIR` … | `settings_dir()`, `runtime_dir()`, `log_dir()`, `plugin_dir()`, `user_home()`, `homebrew_dir()` |
| settings | `SettingsManager` | `Settings::open("name")`: the same file and format, so settings carry over from a Python version; a write never leaves half a file |

The uninstall step also runs when the plugin is updated or goes back to an earlier version, on both loaders: an update
is an uninstall and an install, as in Decky Loader. The plugin's settings, data and logs stay in those cases, so do not
delete them in `.on_uninstall`; the loader removes them when the user asks for it.

The unload and uninstall steps together must fit in 5 s: both loaders kill the plugin after that. Under Decky Loader a
step that has begun still ends if Decky kills `main.py` first, within 10 s. One backend of a plugin runs at a time: a
new one (an update, a reload) waits until the one before it has ended, so its steps never overlap. Read files from the
plugin's own folder at the start, not in `.on_unload` or `.on_uninstall`: an update may already have removed them.

Only on DeckyReloaded (on Decky Loader they never happen, so plan for that):

- `.on_event`: a game starts or ends (`Event::GameStart(app id)`, `GameStop`), the device goes to sleep or wakes up
  (`Suspend`, `Resume`). Sleep waits for the plugins up to 3 s altogether.
- `drl_plugin::available()`, `version()`, `features()`: whether it runs on DeckyReloaded, and what that one offers.
- `drl_plugin::restart()`: ends the backend so it is started again at once, not counted as a crash. The shim does the
  same on Decky Loader. A second restart within 10 s counts as a crash.

Everything runs on one thread, so a method may hold `Rc` and `RefCell` (see `examples/rust-plugin`). A method that
panics answers its call with an error; the others go on.

## Testing without a device

```rust
#[test]
fn adds() {
    assert_eq!(plugin().call("add", vec![json!(2), json!(3)]), Ok(json!(5)));
}
```

`Plugin::call` runs a method as the panel would, without a loader. The contract test of this repository runs a real
plugin of this kind (`tests/compat/plugins/compat-rust`) on unmodified Decky Loader and on DeckyReloaded and checks that
both give the same answers.

## Building

```sh
scripts/build-rust-plugin.sh path/to/plugin
```

builds both processors (`x86_64` and `aarch64`, static musl, linked by `rust-lld`: no C compiler, any host) and writes
`out/<folder>/` and `out/<folder>.zip`, which both loaders install. Install the ZIP from the developer
settings. It needs the targets once: `rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl`, and
in `.cargo/config.toml`:

```toml
[target.x86_64-unknown-linux-musl]
linker = "rust-lld"

[target.aarch64-unknown-linux-musl]
linker = "rust-lld"
```

### A new plugin: the template

[rust-plugin-template](https://github.com/DeckyReloaded/rust-plugin-template) is a whole plugin to start from: the
backend in `backend/`, the panel from Decky's plugin template, `main.py`, and `scripts/build.sh`, which tests, builds
both processors and packs the ZIP. It keeps `main.py` equal to the shim of the `drl-plugin` version it uses.

The template also has a GitHub Actions workflow that runs `scripts/build.sh` and uploads the ZIP (not tried yet). It
does not build for Decky's store: the ZIP is what both loaders install.

## What it does not do

- Nothing for Python plugins: they get Decky Loader's API, the same on both loaders.
- No panel library: the panel uses `@decky/api` and `@decky/ui` as any plugin does.
- No calls with named arguments (`api_version` 0).
