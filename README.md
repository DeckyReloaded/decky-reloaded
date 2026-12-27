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

**A plugin loader for SteamOS handhelds that runs Decky Loader plugins without changes.** It restarts plugins that
crash, gets Steam's interface back from a bad plugin, lets you undo an update and shows where a plugin comes from before
you install it. Going back to Decky Loader takes a few clicks and no internet.

[Features](#features) · [Requirements](#requirements) · [Installation](#installation) · [Quick start](#quick-start) · [Common problems](#common-problems) · [Documentation](#documentation)

<a href="docs/images/store.png"><img src="docs/images/store.png" alt="The plugin store in Game Mode with 1242 plugins from the sources that are turned on" width="100%"></a>

</div>

> [!WARNING]
> **DeckyReloaded (DRL) is a next-generation Decky Loader.** It started from Decky Loader 4.0.0, with the core rewritten
> in Rust and native support for plugins written in Rust. The goal is a more reliable loader that runs the plugins you
> already use.
>
> Compatibility with Decky Loader plugins is the top priority. In the future DRL may offer features Decky Loader does not
> have, so some plugins made for DRL may not run on Decky Loader.
>
> This is prototype software under active development, maintained by one person with [a lot of help from AI](#ai-disclosure).
> Back up your data and read the [installation guide](docs/GUIDE.md) first. The installer can take you back to Decky Loader,
> with the plugins and settings you had there.

> Status: public beta, a test version for people who want to try it and report problems. An independent fork of Decky
> Loader, not affiliated with SteamDeckHomebrew or Valve.

## Features

| | What it does |
|---|---|
| **[Your plugins, unchanged](docs/wiki/FAQ.md)** | Decky Loader plugins, their settings and folders work as they are; checked against unchanged Decky Loader, its newest stable release, with every plugin of the plugin lists before 1.0.0-pre.1 and every stable release, and with the plugin contract on every change |
| **[Sources and store](docs/wiki/Features.md#where-plugins-come-from)** | DeckyHub and Decky Extended by default, Decky Loader's store when you turn it on, any list or GitHub repository; each plugin shown once |
| **[Install window](docs/wiki/Features.md#before-you-install)** | Where the file is from, whether it wants root and fits the device, what else it downloads and which plugin it replaces; downloads are checked when the source gives a checksum |
| **[Crash protection](docs/wiki/Features.md#plugins-that-misbehave)** | Crashed plugins restart; one that crashes Steam's interface twice is turned off; a crash screen helps with the rest; safe mode after 3 crashes |
| **[Updates you can undo](docs/wiki/Features.md#updates)** | Updates only from the same author, from the source with the newest version; **Back to x.y** restores the previous version and its settings |
| **[Backup and report](docs/wiki/Features.md#settings-and-data)** | Settings and the list of plugins in one file; a restore downloads the plugins again; a problem report that sends nothing |
| **[Less memory](docs/measurements/2026-12-25-legion.md)** | About 145 MiB instead of Decky Loader 4.0.0's 307 MiB for the loader and 7 plugins in Python on a Legion Go 2; the gain grows with the number of plugins |
| **[Plugins in Rust](docs/plugins/rust.md)** | A backend without Python: less memory, faster start, still runs on Decky Loader |

No telemetry. The panel in 23 languages.

<table>
<tr>
<td align="center" width="33%"><a href="docs/images/quick-access.png"><img src="docs/images/quick-access.png" alt="The plugin list in the Quick Access menu" width="100%"></a><br><a href="docs/GUIDE.md">Quick Access menu</a></td>
<td align="center" width="33%"><a href="docs/images/safe-mode.png"><img src="docs/images/safe-mode.png" alt="Safe mode after Steam closed three times in a row" width="100%"></a><br><a href="docs/wiki/Features.md#plugins-that-misbehave">Safe mode</a></td>
<td align="center" width="33%"><a href="docs/images/panel-error.png"><img src="docs/images/panel-error.png" alt="A plugin whose panel showed an error" width="100%"></a><br><a href="docs/wiki/Features.md#plugins-that-misbehave">Panel error</a></td>
</tr>
</table>

<table>
<tr>
<td align="center" width="50%"><a href="docs/images/install.png"><img src="docs/images/install.png" alt="The install window with the source of the plugin and a root warning" width="100%"></a><br><a href="docs/wiki/Features.md#before-you-install">Install window</a></td>
<td align="center" width="50%"><a href="docs/images/crash.png"><img src="docs/images/crash.png" alt="The crash screen names the plugin and offers to turn it off" width="100%"></a><br><a href="docs/wiki/Features.md#plugins-that-misbehave">Crash screen</a></td>
</tr>
<tr>
<td align="center" width="50%"><a href="docs/images/plugins.png"><img src="docs/images/plugins.png" alt="The list of installed plugins with one update" width="100%"></a><br><a href="docs/wiki/Features.md#updates">Plugins</a></td>
<td align="center" width="50%"><a href="docs/images/sources.png"><img src="docs/images/sources.png" alt="Plugin sources that can be turned on, off and moved" width="100%"></a><br><a href="docs/wiki/Features.md#where-plugins-come-from">Sources</a></td>
</tr>
<tr>
<td align="center" width="50%"><a href="docs/images/steam-update.png"><img src="docs/images/steam-update.png" alt="The message when a Steam update broke the panel" width="100%"></a><br><a href="docs/wiki/Features.md#plugins-that-misbehave">After a Steam update</a></td>
<td align="center" width="50%"><a href="docs/images/installer-manage.png"><img src="docs/images/installer-manage.png" alt="The installer window: update, go back to Decky Loader, switch version" width="100%"></a><br><a href="docs/GUIDE.md">Installer window</a></td>
</tr>
<tr>
<td align="center" width="50%"><a href="docs/images/rescue.png"><img src="docs/images/rescue.png" alt="The rescue page in a browser" width="100%"></a><br><a href="docs/wiki/Features.md#plugins-that-misbehave">Rescue page</a></td>
<td align="center" width="50%"><a href="docs/images/plugin-menu.png"><img src="docs/images/plugin-menu.png" alt="A plugin's menu: information, reload, reinstall, turn off, uninstall" width="100%"></a><br><a href="docs/wiki/Features.md#updates">Plugin menu</a></td>
</tr>
</table>

**What you give up compared with Decky Loader**

- It is new and has one maintainer; Decky Loader has a team and years of use.
- It needs Linux with systemd and, on x86_64, a processor with AVX2 and ADX (Intel since Broadwell, AMD since Zen). There is
  no Windows version.
- The plugin sources that are on by default are not reviewed by Decky Loader's team. Their store is in the list and can be
  turned on.
- No test builds from pull requests.

## Requirements

| Requirement | Details |
|---|---|
| **Device** | A handheld with Steam's Game Mode. Tested on a Lenovo Legion Go 2 (x86_64) and an AYN Odin 3 (ARM64) |
| **System** | SteamOS, Armada; Bazzite and CachyOS Handheld (installer tested) |
| **Steam** | Stable or Beta client |
| **Decky Loader** | Not needed. If installed, it is kept untouched and comes back when you want it |

Not checked yet: a Steam Deck itself, and Steam's interface on Bazzite and CachyOS Handheld.

## Compatibility

| | Status |
|---|---|
| **SteamOS** (x86_64) | ✅ tested on a Lenovo Legion Go 2 |
| **Armada** (ARM64) | ✅ tested on an AYN Odin 3 |
| **Bazzite, CachyOS Handheld** | ⚠️ installer tested, Steam's interface not yet |
| **Steam client** | ✅ Stable and Beta |
| **Decky Loader plugins** | ✅ all but one (Cornerman), compared with the newest stable Decky Loader; [known differences](docs/compat/known-differences.md) |
| **Windows, Linux without Game Mode** | ❌ not supported |

More about other systems: [the installer on other systems](docs/design/other-systems.md).

## Installation

In Desktop Mode, open a terminal (Konsole on SteamOS) and run:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-pre.1/decky-reloaded.sh && bash decky-reloaded.sh install
```

Until 1.0.0 every release is a beta, a test version: the installer takes the newest one and says so. Go back to Game
Mode: DeckyReloaded is in the Quick Access menu. If you have no admin password yet, the installer offers a temporary one
and removes it when it is done.

**With a window instead:** on KDE Plasma, which SteamOS has, open `decky-reloaded-installer.desktop` from the
[newest release](https://github.com/DeckyReloaded/decky-reloaded/releases). After installing, the same window is
**DeckyReloaded** in the application menu: update, switch to the version before, go back to Decky Loader.

<a href="docs/images/installer.png"><img src="docs/images/installer.png" alt="The installer window before installing" width="60%"></a>

**Coming from Decky Loader:** your plugins and settings come along, and Decky Loader's folder is kept untouched as
`~/homebrew-decky`.

### Updating and going back

- **Update:** Settings → General → **Check for updates**. Choose **Stable** or **Beta** in **Update channel**.
- **Back to Decky Loader:** in Desktop Mode, **DeckyReloaded** in the application menu → **Go back to Decky Loader**, or
  `bash /var/lib/decky-reloaded/app/decky-reloaded.sh uninstall`. It needs no internet. Decky Loader comes back exactly as it
  was; DeckyReloaded's plugins wait in `~/homebrew-reloaded` for the next time.
- **A chosen version:** `bash decky-reloaded.sh install --version TAG`. Every release is signed and checked.

## Quick start

1. Open the Quick Access menu and the plug icon: your plugins are there, as on Decky Loader.
2. Open the **store** (the shop icon at the top) and install a plugin; the install window shows what it does first.
3. Open DeckyReloaded's **Settings** (the gear icon at the top) → **Sources** and turn on Decky Loader's store or add another
   list if you want more plugins.

## Common problems

| What you see | What to do |
|---|---|
| No DeckyReloaded in the Quick Access menu | In Desktop Mode open **DeckyReloaded – rescue** in the application menu |
| Steam's interface crashed | A plugin that did it twice is turned off by itself; otherwise the crash screen offers to turn off, uninstall or go back with the plugin it names |
| All plugins are off | Safe mode: turn them on one by one in Settings → Plugins |
| A plugin stopped working after an update | Its **…** menu → **Back to x.y** |

More: [when something does not work](docs/troubleshooting.md). Bugs: an [issue](https://github.com/DeckyReloaded/decky-reloaded/issues)
with the problem report (Settings → General → **Save report**). Questions:
[Discussions](https://github.com/DeckyReloaded/decky-reloaded/discussions). Security problems: [SECURITY.md](SECURITY.md).

## Documentation

- [Guide](docs/GUIDE.md): installation, features, FAQ, going back to Decky Loader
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
