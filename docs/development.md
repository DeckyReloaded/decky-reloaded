# Development

- Plugin contract kept by this loader: [docs/compat/CONTRACT.md](compat/CONTRACT.md).
- Contract test: `bash tests/compat/run-local.sh --core <drl-core> --compare tests/compat/baseline/decky-374ac9b-user.json`
  (Linux or WSL, Python 3.14). It also names the plugins' programs still running after the loader stopped
  (`leftovers`: none may).
- The contract test's Rust plugin on Decky Loader as released (the frozen `PluginLoader` pinned in
  `tests/compat/decky-release.json`): `python3.14 tests/compat/released_decky.py fetch`, run `run.py` on it, then
  `released_decky.py check <result.json>`.
- A plugin's backend in Python against its port to Rust: `python3.14 tests/compat/diff.py <case.json> --python <plugin
  folder> --rust <binary>`, the same steps in the same sandbox (stand-ins for programs, copies bound over `/sys` paths in
  a user namespace); answers, events, files and programs run must match. Its own test: `tests/compat/test_diff.py`.
- Installer tests: `python3.14 -W error -m unittest discover -s tests/installer`.
- Rust core (`crates/`): `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`.

Developer scripts (Windows with WSL): [scripts/dev/README.md](../scripts/dev/README.md).
