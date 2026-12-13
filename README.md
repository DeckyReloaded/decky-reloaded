<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <img src="docs/images/logo-light.svg" alt="DeckyReloaded" width="96">
  </picture>
</p>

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

## Supported

| | |
|---|---|
| Systems | SteamOS and Armada (tested on a Legion Go 2 and an AYN Odin 3); Bazzite and CachyOS Handheld (installer tested) |
| Processors | x86_64 and ARM64 (aarch64) |
| Steam | Stable and Beta client |
| Channels | Stable and Beta ([how a beta becomes stable](docs/releases.md)) |
| Plugins | every Decky Loader plugin; plugins with a backend in Rust ([for plugin authors](docs/for-plugin-authors.md)) |

Not supported: Windows, and desktop Linux without Steam's Game Mode.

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

## Help

- The [wiki](https://github.com/DeckyReloaded/decky-reloaded/wiki): installation, features, FAQ, guides for plugin authors.
- Something does not work: [When something does not work](docs/troubleshooting.md), then an issue with the problem report.
- Questions and ideas: [GitHub Discussions](https://github.com/DeckyReloaded/decky-reloaded/discussions).
- A security problem: [SECURITY.md](SECURITY.md).
- Making plugins: [for plugin authors](docs/for-plugin-authors.md).
- How the project is run: [GOVERNANCE.md](GOVERNANCE.md).

## Development

- Plugin contract kept by this loader: [docs/compat/CONTRACT.md](docs/compat/CONTRACT.md).
- Contract test: `bash tests/compat/run-local.sh --core <drl-core> --compare tests/compat/baseline/decky-374ac9b-user.json`
  (Linux or WSL, Python 3.14).
- Installer tests: `python3.14 -W error -m unittest discover -s tests/installer`.
- Rust core (`crates/`): `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`.

## AI disclaimer

This project was built with substantial help from AI coding assistants. Most of the code,
tests and documentation were written by AI agents (Anthropic's Claude Code) working under my direction:
I defined what each feature should do, made the design and safety decisions, reviewed the
results and chose what was released.

The AI was used to:

- port Decky Loader's backend to a Rust core and keep its Python plugin host compatible;
- build the automated test suites (about 300 tests for the Rust core, the plugin host, the installer and the panel,
  plus a contract test that compares every result with unchanged Decky Loader);
- audit the code for bugs, security issues and wasted work, with every finding checked by
  independent review passes and, where possible, reproduced before it was fixed;
- check how hundreds of real plugins load and translate the panel, and write this documentation.

Nothing here is untested AI output. I tested DeckyReloaded on a Lenovo Legion Go 2 with SteamOS and an
AYN Odin 3 with Armada, with my own plugins and those from the plugin lists. Features were
held back until they behaved correctly on the real devices, and behaving exactly like Decky Loader for every plugin,
signed releases and a way back to Decky Loader that leaves it untouched were kept as hard requirements.

Even so, DeckyReloaded runs as root and installs and runs plugins written by other people on your device. It is
provided as is, without warranty (see [License](#license)); use it at your own risk.

## Credits

DeckyReloaded is built on [Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) by the SteamDeckHomebrew
team and its [contributors](https://github.com/SteamDeckHomebrew/decky-loader/graphs/contributors), and on
[@decky/ui](https://github.com/SteamDeckHomebrew/decky-frontend-lib). The original plugin loader idea comes from
[marios8543's Steam Deck UI Inject](https://github.com/marios8543/steamdeck-ui-inject). Translations come from the
Decky Loader translators. Thank you all. Details: [NOTICE](NOTICE).

## License

GPL-2.0, like Decky Loader ([LICENSE](LICENSE)).
