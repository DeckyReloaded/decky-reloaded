# Features

DeckyReloaded does what Decky Loader does, apart from test builds of pull requests and some
[known differences](../compat/known-differences.md). On top of that:

## Where plugins come from

- **Sources** (Settings → Sources): DeckyHub and Decky Extended are on by default; Decky Loader's store can be turned on.
  Add any plugin list or a GitHub repository, and put the lists in the order you prefer. DeckyReloaded keeps no list of its
  own.
- **Store:** all plugins of your sources in one list, each shown once, with search, sorting and categories.
- **Install from a file or an address** (Settings → Sources), also without developer mode.

## Before you install

The install window looks into the file first and shows where it is from, whether it wants full access (root), whether it fits the
device, what else it downloads, where its updates come from and which plugin it replaces. A download is checked
against its checksum; when the source gives none, the window says **No checksum**.

## Plugins that misbehave

- A plugin whose backend crashes is started again, a few times, then stopped with a note in the plugin list.
- A plugin that crashes Steam's interface twice within a minute is turned off by itself, and a notification says which.
- When that does not help, a **crash screen** names the plugin it suspects and lets you turn it off, uninstall it or
  go back to its previous version, without leaving Game Mode.
- After 3 crashes in a row, DeckyReloaded starts in **safe mode** with all plugins off, so you can find the one at fault.
- A plugin's panel that fails to load shows an error instead of breaking the Quick Access menu.
- A plugin that uses a lot of memory is reported.
- **Turn all off / Turn all on** (Settings → Plugins) to look for the plugin behind a problem.
- **Rescue page** for when the panel does not show: in Desktop Mode the shortcut **DeckyReloaded – rescue** opens a
  page in the browser that turns plugins and safe mode on and off, uninstalls a plugin or puts it back one version, switches to the version of DeckyReloaded you had
  before, goes back to Decky Loader and saves a report, also offline. Online it can update DeckyReloaded too.
- **After a Steam update** that breaks the panel, a message in Game Mode says so, and DeckyReloaded installs a newer version by
  itself as soon as no game runs.

## Updates

- Updates come from the source with the newest version, and only from the same author; a version from another author
  is offered separately.
- **Back to the previous version:** after an update, the old version and its settings are kept; the plugin's menu puts
  them back.
- A plugin you turned off stays off after an update. With **Developer mode** on (Settings → General), updates
  of a plugin can be frozen from its menu.
- An update is announced once, and not while a game runs.
- **What's new** for an update, from the author's release notes.

## Settings and data

- **Backup and restore** (Settings → General): DeckyReloaded's settings, the list of your plugins and their settings in one
  file in `~/drl-backups`. Restoring on another device downloads the missing plugins again; those from a ZIP file you install
  yourself. Other data of plugins is not in it. Plugin settings can hold passwords: keep the file to yourself.
- **Uninstall** can also delete the plugin's settings, data and logs.
- **Problem report** (Settings → General): versions, plugins and logs in one file, nothing sent.
- **Usage:** how much memory and disk DeckyReloaded and its plugins take, optionally above the plugin list.
- **Log** of each plugin, readable and copyable from its menu → **Information**.

## Other

- **Connect to GitHub** (optional): 5000 checks an hour instead of 60, read-only access to public data.
- Steam's stable and beta client both work.
- The panel in 23 languages.
- No telemetry: DeckyReloaded sends nothing about you or your device.
