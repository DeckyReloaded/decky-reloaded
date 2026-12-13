# Development

- Plugin contract kept by this loader: [docs/compat/CONTRACT.md](compat/CONTRACT.md).
- Contract test: `bash tests/compat/run-local.sh --core <drl-core> --compare tests/compat/baseline/decky-374ac9b-user.json`
  (Linux or WSL, Python 3.14).
- Installer tests: `python3.14 -W error -m unittest discover -s tests/installer`.
- Rust core (`crates/`): `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`.

Developer scripts (Windows with WSL): [scripts/dev/README.md](../scripts/dev/README.md).
