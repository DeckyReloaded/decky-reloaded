# DeckyReloaded

A plugin loader for the Steam Deck and other SteamOS / Gamescope handhelds. It runs every
[Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) plugin without changes.

**Independent fork of Decky Loader, not affiliated with SteamDeckHomebrew or Valve.** See [Credits](#credits).

> Status: in development, not released yet.

## Goals

- **Drop-in replacement:** everything that works on Decky Loader works on DeckyReloaded, plugins included.
- **Stability:** plugins isolated and restarted after a crash, a safe mode when the Steam UI keeps crashing.
- **No central store:** you choose where plugins come from (DeckyHub and Decky Extended by default, Decky's store when you turn it on, any
  other list or GitHub repository); DeckyReloaded keeps no plugin list of its own.
- **Safety from the loader:** permissions shown before install, checked downloads, a block list.
- **Handhelds:** SteamOS, Bazzite, CachyOS Handheld and Armada, on x86_64 and ARM64.

## Installation

In Desktop Mode, open a terminal (Konsole on SteamOS) and run:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/latest/download/decky-reloaded.sh && bash decky-reloaded.sh install
```

If you have no admin password yet, the installer offers to set a temporary one and removes it when it is done.
`install --beta` installs the newest beta instead.

On KDE Plasma (SteamOS, Bazzite's desktop) you can instead download `decky-reloaded-installer.desktop` from the latest
release and open it. GNOME's Files does not run downloaded launchers: on GNOME use the command above.

Switching from Decky Loader keeps Decky's `~/homebrew` folder untouched as `~/homebrew-decky` and gives
DeckyReloaded a copy, so your plugins and settings come along.

### Going back to Decky Loader

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/latest/download/decky-reloaded.sh && bash decky-reloaded.sh uninstall
```

Decky Loader comes back exactly as it was before. DeckyReloaded's plugins and settings stay in
`~/homebrew-reloaded` for the next time; the installer lists the plugins Decky Loader does not have or has in an older
version.

When the panel does not start, `bash decky-reloaded.sh report` saves a problem report in `~/homebrew/logs`. With
`install --version TAG` the installer puts a chosen release in place, also an older one.

## Development

- Plugin contract kept by this loader: [docs/compat/CONTRACT.md](docs/compat/CONTRACT.md).
- Contract test: `bash tests/compat/run-local.sh --core <drl-core> --compare tests/compat/baseline/decky-374ac9b-user.json`
  (Linux or WSL, Python 3.14).
- Installer tests: `python3.14 -W error -m unittest discover -s tests/installer`.
- Rust core (`crates/`): `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`.

## Credits

DeckyReloaded is built on [Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) by the SteamDeckHomebrew
team and its [contributors](https://github.com/SteamDeckHomebrew/decky-loader/graphs/contributors), and on
[@decky/ui](https://github.com/SteamDeckHomebrew/decky-frontend-lib). The original plugin loader idea comes from
[marios8543's Steam Deck UI Inject](https://github.com/marios8543/steamdeck-ui-inject). Translations come from the
Decky Loader translators. Thank you all. Details: [NOTICE](NOTICE).

## License

GPL-2.0, like Decky Loader ([LICENSE](LICENSE)).
