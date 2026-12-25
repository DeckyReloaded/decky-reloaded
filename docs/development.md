# Development

- Plugin contract kept by this loader: [docs/compat/CONTRACT.md](compat/CONTRACT.md).
- **Everything at once** (Windows with WSL): `bash scripts/dev/check.sh`.
- Contract test: `bash tests/compat/run-local.sh --core <drl-core> --compare` (Linux or WSL, Python 3.14). It records what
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

Developer scripts (Windows with WSL): [scripts/dev/README.md](../scripts/dev/README.md).
