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
main.py              crates/drl-plugin/shim/main.py of DeckyReloaded's repository, unchanged: only Decky Loader runs it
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
- `backend` names a program for each processor. DeckyReloaded refuses to install a plugin with no program for the device's
  processor, and one whose `protocol` is newer than its own. Decky Loader installs both; without a program for the
  processor, every call there fails with an error.
- `flags` work as for any plugin: with `root` the backend runs as root.
- `updates` in `decky_reloaded` is optional: the plugin's own source of updates, a GitHub repository or a list
  ([source-format.md](../source-format.md)). A Python plugin may use it as well. Other fields are ignored.

## The backend

`Cargo.toml`:

```toml
[[bin]]
name = "backend"
path = "src/main.rs"

[dependencies]
drl-plugin = "0.1.0-pre.1"
```

`src/main.rs`:

```rust
use drl_plugin::{Event, Plugin, info, json};

fn plugin() -> Plugin {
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
}

fn main() {
    plugin().run()
}
```

| What | In Python | Here |
|---|---|---|
| a method the panel calls | `async def add(self, a, b)` | `.method("add", \|args\| async move { … })`; an `Err(text)` is the exception the panel gets |
| start, migration, stop, uninstall | `_main`, `_migration`, `_unload`, `_uninstall` | `.on_main`, `.on_migration`, `.on_unload`, `.on_uninstall` |
| an event for the panel | `await decky.emit("name", *args)` | `emit("name", vec![…])` |
| the log | `decky.logger.info(…)` | `info!`, `warn!`, `error!` (or `log(Level::Info, text)`): the same file, named and rotated as Decky does |
| folders | `decky.DECKY_PLUGIN_SETTINGS_DIR` … | `settings_dir()`, `runtime_dir()`, `log_dir()`, `plugin_dir()`, `user_home()`, `homebrew_dir()`: `Option<PathBuf>`, `None` outside a loader (the plugin's tests) |
| settings | `SettingsManager` | `Settings::open("name")`: the same file and format, so settings carry over from a Python version; a write never leaves half a file |

The uninstall step also runs when the plugin is updated or goes back to an earlier version, on both loaders: an update
is an uninstall and an install, as in Decky Loader. The plugin's settings, data and logs stay in those cases, so do not
delete them in `.on_uninstall`; the loader removes them when the user asks for it.

The unload and uninstall steps together must fit in 5 s: both loaders kill the plugin after that. Under Decky Loader a
step that has begun still ends if Decky kills `main.py` first, within 10 s; work in `spawn_blocking` gets 10 s more. One backend of a plugin runs at a time: a
new one (an update, a reload) waits until the one before it has ended, so its steps never overlap; stopped while it waits, it ends
without running any step. Read files from the
plugin's own folder at the start, not in `.on_unload` or `.on_uninstall`: an update may already have removed them.

`drl_plugin::restart()` ends the backend so it is started again at once, not counted as a crash, on both loaders (on
Decky Loader the shim starts it again). The unload step does not run: put back what has to be put back before the call. On
DeckyReloaded a second restart within 10 s counts as a crash; Decky Loader has no such limit, so do not restart in a loop.

- `.on_event`: a game starts or ends (`Event::GameStart(app id)`, `GameStop`), the device goes to sleep or wakes up
  (`Suspend`, `Resume`). Sleep waits for the plugins up to 3 s altogether. Only on DeckyReloaded.

`drl_plugin::available()` and `version()` say whether the plugin runs on DeckyReloaded and which one; on Decky Loader
they give `false` and `None`. A plugin works the same on both loaders. The panel's API is Decky Loader's: calls and
events that start with `drl/` are private to DeckyReloaded's own panel and may change in any version.

Everything runs on one thread, so a method may hold `Rc` and `RefCell` (see `examples/rust-plugin`). Work that
blocks (copying a large file, waiting for a program with `std::process`) holds up every other call: give it to
`tokio::task::spawn_blocking`, with `tokio = { version = "1", features = ["rt"] }` in `Cargo.toml`. A method that
panics answers its call with an error; the others go on. The plugin's log says where it panicked, but not the message,
which may hold a path or a secret.

## Testing without a device

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(plugin().call("add", vec![json!(2), json!(3)]), Ok(json!(5)));
    }
}
```

`Plugin::call` runs a method as the panel would, without a loader. The contract test of this repository runs a real
plugin of this kind (`tests/compat/plugins/compat-rust`) on unmodified Decky Loader and on DeckyReloaded and checks that
both give the same answers.

## Building

In a clone of [DeckyReloaded's repository](https://github.com/DeckyReloaded/decky-reloaded) (a plugin made from the template
below has its own `scripts/build.sh`):

```sh
scripts/build-rust-plugin.sh path/to/plugin
```

builds both processors (`x86_64` and `aarch64`, static musl, linked by `rust-lld`: no C compiler, any host) and writes
`out/<folder>/` and `out/<folder>.zip`, which both loaders install. Install the ZIP in
Settings → Sources on DeckyReloaded, or on the Developer page of Decky Loader's settings. It needs the targets once: `rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl`, and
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

The template also has a GitHub Actions workflow that runs `scripts/build.sh` on every push to `main` and every pull request, and
uploads the ZIP. It does not build for Decky's store: the ZIP is what both loaders install.

## What it does not do

- Nothing for Python plugins: they get Decky Loader's API, the same on both loaders.
- No panel library: the panel uses `@decky/api` and `@decky/ui` as any plugin does.
- No calls with named arguments (`api_version` 0).
