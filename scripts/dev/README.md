# Developer scripts

For a Windows machine with WSL (Ubuntu, `python3.14` installed) and the Rust toolchain on Windows with the
`x86_64-unknown-linux-musl` target. Cargo runs on Windows; Linux binaries and tests are built for musl there and
run in WSL. Python always runs in WSL (Python 3.14 only).

| Script | Where | What |
|---|---|---|
| `check.sh` | Git Bash | **everything below that a change has to pass, with one command**: the panel, Rust, the release build, `compat.sh`, `test-backend.sh`, shellcheck, actionlint, and as a warning `pnpm audit --prod` |
| `check-rust.sh` | Git Bash | `cargo fmt`, `clippy -D warnings` for Windows and Linux, `cargo test` on Windows, Linux tests in WSL, `cargo deny`, and that `dist/THIRD-PARTY.txt` is up to date |
| `test-backend.sh` | WSL | unit tests of the Python host and the installer (`-W error`), pyright error count must not grow over `HEAD` |
| `compat.sh` | WSL | the contract test (`tests/compat`, user mode) against the newest stable Decky Loader, and the tests of `tests/compat` |
| `deck-test.py` | anywhere (Python, SSH) | backend and sandboxed installer tests on a real Steam Deck that has DeckyReloaded |
| `../decky_release.py` | anywhere (Python) | the newest stable Decky Loader: version, commit, released program, source. Every test and script asks it, so no version is written down here |
| `../../tests/compat/plugin_list.py` | WSL | pins the plugins of the full test again, from both plugin lists; needs `GITHUB_TOKEN` |
| `full-compat.sh` | WSL | the full compatibility test: real plugins, sandboxed, on Decky and on DeckyReloaded (about 40 minutes); ends with `IDENTICAL` or `DIFFERENT` (a difference in `known-differences.json` is not one). `--out <folder>` is required; `--every 8`: a sample |
| `metadata.sh` | WSL | does the core read and unpack plugins like Decky: every plugin the full test downloaded, Rust against `PluginWrapper` and Python's `zipfile` |
| `../pack.sh` | WSL | the files of a release for one CPU, into `target/dev/release`: `bash scripts/pack.sh x86_64 target/x86_64-unknown-linux-musl/release/drl-core 0.1.0 target/dev/release`; `../check-release.sh` starts them (needs root) |
| `vm.py` | WSL with KVM | a test machine in QEMU without a window: start from an ISO, screen to PNG, keys, stop (`docs/design/other-systems.md`); needs `qemu-system-x86 qemu-utils ovmf` and the `kvm` group |
| `panels.py` | a device with DeckyReloaded, Game Mode | part C of the full test: opens the panels of installed plugins, or installs, opens and removes the ones in a list; results and pictures in a folder |
| `shot.py` | a device with DeckyReloaded, Game Mode | a picture of one Steam page over the debugging port, also of toasts and the Quick Access menu, after JavaScript run in `SharedJSContext`; with DeckyReloaded's Python (`/opt/decky-reloaded/python-*/bin/python3`) |
| `wiki.py` | anywhere (Python) | the GitHub wiki into a folder (a clone of `decky-reloaded.wiki.git`): pages of its own from `docs/wiki/`, the rest copied from `docs/` with links fixed |
| `i18n.py` | anywhere (Python) | translations: `todo OUT_DIR` lists per language what is missing or whose English changed; `merge IN_DIR` writes translations back; `frontend/tests/locales.test.ts` checks every language in CI |
| `measure-plugin.py` | a device, Game Mode, as root (next to `../measure-loader.py`) | one plugin's backend: start, memory per process, idle CPU, calls; on DeckyReloaded and on Decky Loader (a backend in Rust there: drl-plugin's `main.py` and the binary) |
| `switch-loader.sh` | a test device, as root, next to `dist/decky-reloaded.sh` | `decky`: Decky Loader with its own `~/homebrew`; `drl <folder>`: DeckyReloaded again from the packs in that folder; waits for the port. Restore Magic Black after it |
| `legacy-updaters.py` | WSL (Python) | would every released version of a plugin take a release ZIP from its own updater: `python3.14 legacy-updaters.py <plugin repo> <ZIP>`, the code of each tag, one process per tag |
| `blackguard.py` | a device with DeckyReloaded, Game Mode | a black layer on Steam's page while Magic Black cannot cover the OLED screen (tests that restart Steam or the loader); stops after 15 minutes or at `/tmp/drl-blackguard.stop` |

`check.sh`, `check-rust.sh`, `test-backend.sh`, `compat.sh`, `metadata.sh`, `wiki.py` and `legacy-updaters.py` end with `ALL OK`
or `FAIL: ...` and a matching exit code.

`compat.sh` and `full-compat.sh` need the core and the test's Rust backend
(`cargo build --release -p drl-core -p compat-rust-backend --target x86_64-unknown-linux-musl`); `pack.sh` packs the frontend that
`pnpm run build` in `frontend/` last wrote to `backend/decky_loader/static`.

From Git Bash, a WSL script runs as `MSYS_NO_PATHCONV=1 wsl.exe -e bash "$(wslpath ...)"`, or simply from
PowerShell: `wsl -e bash scripts/dev/<script>` in the repository folder.

## Setting up a new machine

- Rust: `rustup` picks the toolchain from `rust-toolchain.toml` (with the musl targets); `cargo install cargo-deny`.
- `shellcheck` and `actionlint` on Windows' PATH.
- WSL Ubuntu with `python3.14` (e.g. the deadsnakes PPA) and `python3-pip-whl` (for `/usr/share/python-wheels`);
  the scripts create their own venvs under `~/.cache/`.
- Node 26 (as CI) and pnpm 10 (`npx -y pnpm@10 install` in `frontend/`).

`inspect.rs` against unpacking, on real plugins, each as `<folder>/<list>/<plugin>/plugin.zip` (about 2 minutes; after `cargo test --release -p drl-core --lib --target
x86_64-unknown-linux-musl --no-run`, in WSL):
`DRL_PLUGINS_DIR=<folder> target/x86_64-unknown-linux-musl/release/deps/drl_core-<hash> --ignored --nocapture same_as_unpacking`.
