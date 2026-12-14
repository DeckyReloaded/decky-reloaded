<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
  <img src="docs/images/logo-light.svg" alt="DeckyReloaded" width="96">
</picture>

# DeckyReloaded

[![Last commit](https://img.shields.io/github/last-commit/DeckyReloaded/decky-reloaded?label=last%20commit&style=flat-square&logoColor=white&logo=git&color=0969DA)](https://github.com/DeckyReloaded/decky-reloaded/commits/main)
[![License](https://img.shields.io/badge/license-GPL--2.0-9A6700?style=flat-square&logoColor=white&logo=opensourceinitiative)](LICENSE)<br>
[![Tested on](https://img.shields.io/badge/tested_on-Legion_Go_2%2C_Odin_3-6E40C9?style=flat-square&logoColor=white&logo=lenovo)](#requirements)
[![SteamOS](https://img.shields.io/badge/SteamOS-Stable_and_Beta-0E7490?style=flat-square&logoColor=white&logo=steam)](#requirements)

**A plugin loader for SteamOS handhelds that runs every Decky Loader plugin without changes.** It restarts plugins that
crash, gets Steam's interface back from a bad plugin, lets you undo an update and shows what a plugin does before you
install it. Going back to Decky Loader is one command.

[Features](#features) · [Requirements](#requirements) · [Installation](#installation) · [Quick start](#quick-start) · [Common problems](#common-problems) · [Documentation](#documentation)

</div>

> Status: 1.0.0-rc.1, the first public beta: a test version for people who want to try it and report problems. An
> independent fork of Decky Loader, not affiliated with SteamDeckHomebrew or Valve.

## Features

| | What it does |
|---|---|
| **[Your plugins, unchanged](docs/wiki/FAQ.md)** | Every Decky Loader plugin, its settings and folders work as they are; checked against unchanged Decky Loader with every plugin of the plugin lists before 1.0.0-rc.1 and every stable release, and with the plugin contract on every change |
| **[Sources and store](docs/wiki/Features.md#where-plugins-come-from)** | DeckyHub and Decky Extended by default, Decky Loader's store when you turn it on, any list or GitHub repository; each plugin shown once |
| **[Install window](docs/wiki/Features.md#before-you-install)** | Where the file is from, what the plugin uses and changes, who else changes the same, whether it wants root; checked downloads and a block list |
| **[Crash protection](docs/wiki/Features.md#plugins-that-misbehave)** | Crashed plugins restart; a crash screen names the plugin that broke Steam's interface; safe mode after 3 crashes |
| **[Updates you can undo](docs/wiki/Features.md#updates)** | Updates only from the same author, from the source with the newest version; **Back to x.y** restores the previous version and its settings |
| **[Backup and report](docs/wiki/Features.md#settings-and-data)** | Settings and plugins in one file to restore on any device; a problem report that sends nothing |
| **[Plugins in Rust](docs/plugins/rust.md)** | A backend without Python: less memory, faster start, still runs on Decky Loader |

No telemetry. The panel in 24 languages.

## Requirements

| Requirement | Details |
|---|---|
| **Device** | A handheld with Steam's Game Mode. Tested on a Lenovo Legion Go 2 (x86_64) and an AYN Odin 3 (ARM64) |
| **System** | SteamOS, Armada; Bazzite and CachyOS Handheld (installer tested) |
| **Steam** | Stable or Beta client |
| **Decky Loader** | Not needed. If installed, it is kept untouched and comes back with one command |

Not checked yet: a Steam Deck itself, and Steam's interface on Bazzite and CachyOS Handheld.

## Compatibility

| | Status |
|---|---|
| **SteamOS** (x86_64) | ✅ tested on a Lenovo Legion Go 2 |
| **Armada** (ARM64) | ✅ tested on an AYN Odin 3 |
| **Bazzite, CachyOS Handheld** | ⚠️ installer tested, Steam's interface not yet |
| **Steam client** | ✅ Stable and Beta |
| **Decky Loader plugins** | ✅ all, compared with Decky Loader 3.3.1; [known differences](docs/compat/known-differences.md) |
| **Windows, Linux without Game Mode** | ❌ not supported |

More about other systems: [the installer on other systems](docs/design/other-systems.md).

## Installation

In Desktop Mode, open a terminal (Konsole on SteamOS) and run:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-rc.1/decky-reloaded.sh && bash decky-reloaded.sh install
```

Until 1.0.0 every release is a beta, a test version: the installer takes the newest one and says so. Go back to Game
Mode: DeckyReloaded is in the Quick Access menu. If you have no admin password yet, the installer offers a temporary one
and removes it when it is done. On KDE Plasma you can instead open `decky-reloaded-installer.desktop` from the
[newest release](https://github.com/DeckyReloaded/decky-reloaded/releases).

**Coming from Decky Loader:** your plugins and settings come along, and Decky Loader's folder is kept untouched as
`~/homebrew-decky`.

### Updating and going back

- **Update:** Settings → General → **Check for updates**. Choose **Stable** or **Beta** in **Update channel**.
- **Back to Decky Loader:** `bash decky-reloaded.sh uninstall`. Decky Loader comes back exactly as it was; DeckyReloaded's
  plugins wait in `~/homebrew-reloaded` for the next time.
- **A chosen version:** `bash decky-reloaded.sh install --version TAG`. Every release is signed and checked.

## Quick start

1. Open the Quick Access menu and the plug icon: your plugins are there, as on Decky Loader.
2. Open the **store** (the shop icon at the top) and install a plugin; the install window shows what it does first.
3. In **Settings → Sources**, turn on Decky Loader's store or add another list if you want more plugins.

## Common problems

| What you see | What to do |
|---|---|
| No DeckyReloaded in the Quick Access menu | `bash decky-reloaded.sh status`, then `sudo systemctl restart decky-reloaded` |
| Steam's interface crashed | The crash screen offers to turn off, uninstall or go back with the plugin it names |
| All plugins are off | Safe mode: turn them on one by one in Settings → Plugins |
| A plugin stopped working after an update | Its **…** menu → **Back to x.y** |

More: [when something does not work](docs/troubleshooting.md). Bugs: an [issue](https://github.com/DeckyReloaded/decky-reloaded/issues)
with the problem report (Settings → General → **Save report**). Questions:
[Discussions](https://github.com/DeckyReloaded/decky-reloaded/discussions). Security problems: [SECURITY.md](SECURITY.md).

## Documentation

- [Wiki](docs/wiki/Home.md): installation, features, FAQ, going back to Decky Loader
- [For plugin authors](docs/for-plugin-authors.md) and [plugins in Rust](docs/plugins/rust.md)
- [Security and the threat model](docs/security.md), [how a beta becomes stable](docs/releases.md)
- [Architecture](docs/ARCHITECTURE.md), [the plugin contract](docs/compat/CONTRACT.md),
  [known differences from Decky Loader](docs/compat/known-differences.md), [changelog](CHANGELOG.md)
- [Building and testing](docs/development.md), [how the project is run](GOVERNANCE.md)

## AI disclosure

Most of this code was written by AI. What I tested, and what I haven't, is listed under [Compatibility](#compatibility),
and every release is in the [changelog](CHANGELOG.md). I'm an IT engineer, I know what this code does, and I run it on my
own hardware. Bugs are on me, not the AI.

## About this project

Released under [GPL-2.0](LICENSE), like Decky Loader; other licenses are listed in [NOTICE](NOTICE). Built on
[Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) by the SteamDeckHomebrew team and its contributors,
[@decky/ui](https://github.com/SteamDeckHomebrew/decky-frontend-lib), and the idea of
[marios8543's Steam Deck UI Inject](https://github.com/marios8543/steamdeck-ui-inject). Translations from the Decky Loader
translators. Thank you all.
