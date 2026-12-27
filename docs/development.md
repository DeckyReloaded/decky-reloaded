# Development

- Plugin contract kept by this loader: [docs/compat/CONTRACT.md](compat/CONTRACT.md).
- **Everything at once** (Windows with WSL): `bash scripts/dev/check.sh`.
- Contract test: `bash tests/compat/run-local.sh --core <drl-core> --compare` (Linux or WSL, Python 3.14). Build the core
  and the test's Rust backend first:
  `cargo build --release -p drl-core -p compat-rust-backend --target x86_64-unknown-linux-musl`. The test records what
  Decky Loader does and compares DeckyReloaded with it. It also names the plugins' programs still running after the
  loader stopped (`leftovers`: none may).
- **The Decky Loader compared with is always the newest stable release.** `scripts/decky_release.py` asks GitHub for it,
  and nothing else in the repository names a version. The answer is kept for an hour and the files for good in
  `~/.cache/drl-decky`, so tests also run offline; Decky's recorded result is kept there per commit. The tests say when
  that release is not in [upstream.md](upstream.md) yet: then a difference may come from Decky, and the release has to be
  reviewed first. `scripts/pack.sh` writes the version into the build, where plugins read it as `DECKY_VERSION`.
- The contract test's Rust plugin on Decky Loader as released (its frozen `PluginLoader`):
  `bash tests/compat/run-local.sh --released`.
- A plugin's backend in Python against its port to Rust: `python3.14 tests/compat/diff.py <case.json> --python <plugin
  folder> --rust <binary>`, the same steps in the same sandbox (stand-ins for programs, copies bound over `/sys` paths in
  a user namespace); answers, events, files and programs run must match. Its own test: `tests/compat/test_diff.py`.
- Installer tests: `python3.14 -W error -m unittest discover -s tests/installer`.
- Rust core (`crates/`): `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`.
- Panel (`frontend/`, Node 26, pnpm 10): `npx -y pnpm@10 install --frozen-lockfile`, then `npx -y pnpm@10 run lint`,
  `run typecheck`, `run test` and `run build`.
- Python host (Linux or WSL), in a Python 3.14 venv after `pip install ./backend pyright`:
  `python -W error -m unittest discover -s tests/backend`, and `pyright` in `backend/`.
- After a change of a dependency: `python3 scripts/third-party.py` writes `dist/THIRD-PARTY.txt` again; CI refuses an old one.
- A package to install (Linux or WSL): build the panel, then
  `cargo build --locked --release -p drl-core --target x86_64-unknown-linux-musl` and
  `bash scripts/pack.sh x86_64 target/x86_64-unknown-linux-musl/release/drl-core 0.1.0 target/dev/release`. Copy the two
  packages and `dist/decky-reloaded.sh` to the device and run there
  `bash decky-reloaded.sh install --file decky-reloaded-x86_64.tar.gz --python-file python-*-x86_64.tar.gz`.

Developer scripts (Windows with WSL): [scripts/dev/README.md](../scripts/dev/README.md).
