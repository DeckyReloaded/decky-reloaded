# Changelog

All notable changes to DeckyReloaded, newest first.

## [1.0.0] - YYYY-MM-DD

The first public version, released first as the beta 1.0.0-rc.1. DeckyReloaded is a plugin loader for SteamOS handhelds
that runs Decky Loader plugins without changes, in Decky Loader's place. Decky Loader's own folder is kept untouched.

**Install** in Desktop Mode, in a terminal:
`curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-rc.1/decky-reloaded.sh && bash decky-reloaded.sh install`

**Going back to Decky Loader:** `bash decky-reloaded.sh uninstall`. Decky Loader comes back as it was; DeckyReloaded's
plugins and settings wait in `~/homebrew-reloaded`.

**Known limits**

- Tested on a Lenovo Legion Go 2 (SteamOS, x86_64) and an AYN Odin 3 (Armada, ARM64), not yet on a Steam Deck. The
  compatibility test with every plugin runs on x86_64; ARM64 is checked on the Odin 3 only.
- Bazzite and CachyOS Handheld: the installer is tested, Steam's interface not yet.
- On x86_64 a CPU with AVX2 and ADX is needed (Intel since Broadwell, AMD since Zen); the installer checks it first.
- What differs from Decky Loader, and why:
  [known differences](https://github.com/DeckyReloaded/decky-reloaded/blob/main/docs/compat/known-differences.md).

**Reporting a problem:** save a report (Settings → General → **Save report**, or `bash decky-reloaded.sh report`) and
attach it to an [issue](https://github.com/DeckyReloaded/decky-reloaded/issues). Questions go to
[Discussions](https://github.com/DeckyReloaded/decky-reloaded/discussions), security problems to a private report
([SECURITY.md](https://github.com/DeckyReloaded/decky-reloaded/blob/main/SECURITY.md)).

### ✨ Added

- The panel in all 24 languages: every text of DeckyReloaded translated, also the ones Decky Loader left in English
  or empty (Georgian was empty).
- "Turn all off" and "Turn all on" in the settings' plugin list, to look for the plugin behind a problem.
- A GitHub repository can be added as a source of its own: one plugin, by the repository's owner, from its releases.
- Plugins built for Steam beta that look for Steam's internals with `findVar` also load on stable Steam (TabMaster from DeckyHub).
- `decky-reloaded.sh report` saves a problem report like the panel's when the panel or the loader does not start; the
  installer's menu has it too. `install --version TAG` installs a chosen release, also an older one.
- Going back to Decky Loader lists the plugins it does not have, or has in an older version.
- A rescue page for when the panel does not show in Steam: in Desktop Mode, the shortcut "DeckyReloaded – rescue" (on
  the desktop and in the application menu) opens a page in the browser that turns plugins and safe mode on and off,
  switches to the version of DeckyReloaded you had before, goes back to Decky Loader and saves a problem report. It
  works offline; it finds a Flatpak browser such as Vivaldi also when SteamOS' "Install Firefox" is the default, and
  without a browser it shows the installer's menu instead.
- The version of DeckyReloaded you had before stays on the device after an update, so going back to it needs no
  network: on the rescue page, in the installer's menu, or `decky-reloaded.sh rollback`.
- Plugins with a backend in Rust (`decky_reloaded.backend` in `plugin.json`, a program for each processor): DeckyReloaded runs
  the program without Python, supervised like any plugin; the same plugin runs on Decky Loader through a small `main.py`. Only
  these plugins get DeckyReloaded's own features: its version and features, a restart of their own backend, and in `decky_reloaded` what they use, what they change on the
  device (the install window warns when another plugin changes the same), their own source of updates, the oldest
  DeckyReloaded they need, and their files outside `~/homebrew`, which uninstalling deletes with their data. Python plugins
  get exactly Decky Loader's API, plus one optional field: their own source of updates (`decky_reloaded.updates`), so
  DeckyReloaded finds and installs their updates without an updater in the plugin. A plugin with no program for the device's processor, or one that needs a newer
  DeckyReloaded, is refused in the install window.
- For authors of such plugins: the `drl-plugin` library (MIT or Apache-2.0) with the `main.py` that runs the backend on Decky
  Loader, an example plugin, `scripts/build-rust-plugin.sh` (both processors, no C compiler) and a guide in `docs/plugins/rust.md`.
- Backup and restore in General: DeckyReloaded's settings, the plugins with where they came from, and their settings in one
  file in `~/drl-backups`. Restoring restarts DeckyReloaded and then installs the plugins that are missing.
- Back to the previous version of a plugin: after an update the old version and its settings are kept, and the plugin's
  menu (and its crash screen) can put them back. The version gone back from is not offered again; a newer one is.
- Restart DeckyReloaded on the Developer page, with a second press to confirm.
- A plugin's log in its menu: Information → Log shows the end of its log from this start, with tokens hidden, and can copy it.
- What's new in a plugin: its update window shows the notes of its GitHub releases since the installed version, "Update
  all" has them by each plugin, and Information shows those of the installed version. They are shown as plain text.
- DeckyReloaded's own logo in the settings, notifications and crash screens, in place of Decky Loader's.
- Installs on systems where `/opt` is read-only, such as Armada: Python goes to `/var/opt/decky-reloaded` there.
- `decky-reloaded.sh status` tells when Decky Loader's installer (also `ujust setup-decky` on Bazzite) was run while
  DeckyReloaded was in use, and how to set it right.
- Save report in General → About: versions, plugins and the logs since the loader started go into one file in
  `~/homebrew/logs`. Nothing is sent.
- Works on the Steam beta client as well as the stable one: the loader detects how Steam's UI is built and loads
  the matching `@decky/ui` (4 for stable, 5 for beta).
- Plugin API version 3 from Decky Loader 4.0: plugins can patch Quick Access tabs.
- A DeckyReloaded button in the SteamVR dashboard bar (Steam beta).
- A plugin that crashes Steam's interface no longer leaves the crash screen up: the loader retries once, and if the
  same plugin crashes it again, turns that plugin off and says so in a notification. It can be turned back on in
  the settings.
- A broken plugin component, route patch or Quick Access tab patch now fails on its own instead of taking the
  route list or the Quick Access menu with it. Plugin parts drawn over Steam's interface (global components,
  notifications) disappear when they crash instead of covering the screen with the crash screen.
- On the Steam beta, startup tries again when Steam reloads while the loader is reading its modules.
- Fixes for Steam updates can arrive as data: the loader downloads extra ways to find Steam's parts
  (`lookups.json` in DeckyReloaded/steam-watch) at most every 6 hours and uses them from its next start. The file
  only says what to look for, never runs code; entries that do not follow the format are ignored.
- A plugin whose backend crashes starts again on its own after 2 s, then 10 s, then 30 s; after a fourth crash
  within 10 minutes it stays stopped until it is reloaded. Before, a crashed backend stayed down until a reload,
  and one that died in its first seconds, before the loader had connected to it, was not noticed at all. The plugin
  list in the settings shows when a plugin crashed and when it starts again, or that it was stopped after repeated
  crashes.
- What a plugin leaves running, such as a music player, ends when the plugin is disabled, uninstalled, reloaded or crashes.
  Programs it started apart on purpose stay.
- Safe mode: when Steam closes or freezes three times in a row, or the loader fails to start three times, it runs without plugins instead of
  stopping itself. The panel says which plugin was loading last and turns on all plugins, or all except that one, with one button.
- A Steam interface that a plugin froze is restarted after a minute.
- A notification when a plugin, with the programs it started, holds more than 1 GB of memory for 5 minutes or longer.
- When a plugin cannot be installed, a notification says why: not a ZIP file, not a Decky plugin, packed wrong, the
  source code instead of the release, a wrong checksum, a failed download. Before, the window just closed.
- When a new DeckyReloaded version does not start, the one before comes back by itself and a notification says so. The
  installer does the same.
- The plugin list and every install window say where a plugin comes from: its source, a ZIP file or its GitHub repository.
- An update from another author than the installed plugin, or over one installed from a ZIP file, is shown separately and left out of
  "Update all"; the install window says who wrote the installed and the new version. Some lists go on with other people's plugins under the
  same name.
- The install window looks into the file before it asks: what the plugin uses, whether it gets root, whether it fits the device's
  processor, what it downloads on top and which plugin it replaces. A file that cannot be installed says so there.
- The install window warns when a plugin with another name unpacks into an installed plugin's folder and so replaces it,
  also when that plugin does not load or the folder holds something else.
- A plugin that gets root for the first time has its own question.
- An update that wants more than the installed version has a question of its own: new permissions, another address for updates, or no
  word any more about what the plugin uses. In "Update all" those plugins can be skipped, the others are updated.
- "Information" in the menu of an installed plugin says the same about it.
- A public list of harmful plugins: one that is on it cannot be installed, and an installed one is turned off once, with a notification that
  says why. The loader only reads the list and sends nothing.

- The uninstall window can also delete the plugin's settings, data and logs, and says how much that is. Off by default.
- The plugin list says when a plugin's panel cannot be loaded or showed an error; "Information" has the error, to send to the author.
- An optional connection to GitHub, in the settings under "Sources" and in the store: scan a code with a phone and type 8 characters there.
  GitHub then answers 5000 questions about plugins in an hour instead of 60. DeckyReloaded can only read what is public, and the panel and
  the plugins in it never see the key. "Disconnect" also cancels it at GitHub.

### 🔧 Changed

- Texts: sentence case everywhere in English ("Check for updates", "Plugin version"), "DeckyReloaded" instead of
  "the loader", clearer wording in a few places; a plugin's menu is titled with its name.
- Plugins' files live in `/home/.decky-reloaded/plugins`, which only root can change; `~/homebrew/plugins` leads there,
  and plugins see the same paths as before. The installer moves them, and moves them back when going back to Decky Loader.
- Only this device's root, DeckyReloaded itself and the Steam user get DeckyReloaded's token; other users, system
  services and the network get none, also with `SERVER_HOST` changed.
- A plugin downloaded over plain `http://` from another device needs its SHA-256, or it is not installed.
- A plugin's update that wants root needs the install window: the plugin cannot confirm it for itself.
- Remote CEF debugging and React DevTools say that anyone on the network can take over the device while they are on.
- Plugins' ZIP files unpack to at most 100,000 files and 4 GiB.
- A Rust plugin's files to delete with its data are never in Steam's `~/.local/share/Steam`.
- Default plugin sources are DeckyHub and Decky Extended; Decky Loader's store is on the list, turned off. DeckyReloaded keeps no
  plugin list of its own any more, and drops it from the sources of those who had it.
- Installing a plugin no longer holds its whole ZIP in memory: a 50 MB plugin used to raise the loader's memory by 52 MB. The
  loader also runs on fewer threads (5 instead of 18 on a Legion Go 2), with plugin calls as fast as before.
- Updates of DeckyReloaded are signed: the loader and the installer only take a release signed with my key,
  kept offline, and check every file against it. Builds of pull requests can no longer be installed.
- Updates and the installer take the highest version in the channel, not the last published one, so a fix for an older
  version never takes Beta users back. Betas are numbered `1.0.0-rc.1`, `1.0.0-rc.2` and so on.
- The installer of a release first looks for a newer release in its channel and, when there is one, runs that release's
  installer instead, checked against the same signature, so an old download link still gets the installer's fixes.
  It tells apart no network, GitHub's limit on requests (with the time to try again) and other GitHub errors. Without a
  terminal it no longer goes back from a newer beta to an older stable version: that needs `install --version`.
- The update channels are Stable and Beta. After a switch from Beta to Stable, when the newest stable version is older, the
  settings offer to go back to it instead of calling it an update. The Testing page for builds of pull requests is gone; a
  Testing channel carried over from Decky Loader becomes Stable. The installer says beta too: `install --beta`.
- A new crash screen: it says in one sentence what failed and why, with one main button that fits the cause. Everything the old one could do
  is under "More options"; uninstalling, turning everything off and SSH need a second press. It works with a gamepad, in English and Polish.
- The crash screen can save a report with the error, the versions and the list of plugins to `~/homebrew/logs`. Nothing is sent.
- The store fits six plugins on the screen instead of two. A plugin opens a window with its full description, repository, tags and
  the choice of a version. The button says "Update to …" or "Installed". Plugins without a picture show their first letter.
- The store can be filtered by category. Search, sorting and the filter are in one line. The "About" tab describes DeckyReloaded's store.
- Plugin sources and installing from a ZIP file or an address have a settings page of their own, "Sources". Each source says how many plugins
  it has or that it does not answer; the address is only shown for your own sources.
- The question before adding a source of your own names it and is shorter.
- The Quick Access menu shows a plugin's name next to its icon, an orange dot for an update and a yellow sign when its panel fails.
- Plugins in the settings: the large button is there only when there is an update, "Reinstall" moved into the menu "…". The order, own or
  alphabetical, is chosen above the list instead of in the general settings.
- Moving a plugin with a gamepad: "Move" in its menu or the button shown at the bottom, then up and down; A puts it down, B takes it back.
- A plugin whose panel fails when it is opened stays on; its panel says so, with a button to try again and one to turn it off. Before, the loader turned such a plugin off.
- A plugin is updated from the source that has its newest version, and from the one it was installed from when several have it. Only files
  of the same author count.
- Installing from a ZIP file or an address works without developer mode. The warning is in the install window.
- The store shows plugins of different authors with the same name separately, each with its GitHub repository, and a plugin with two names once.
- When a source lists a plugin whose release has no file, the next source with the same plugin is used. Before, such a plugin could not be
  installed or updated.
- When a Steam update breaks one loader feature (toasts, the Quick Access tab, routes), only that feature stops
  and the log says what was not found; the loader and plugins keep running.
- Developer settings: the text fields sit below their buttons, as in Decky Loader 4.0.
- With React DevTools enabled, startup no longer shows a notice and waits 5 seconds.
- Decky's store counts only installs of plugins found in that store; it no longer hears of plugins from other sources.
- The loader and its plugins use half the memory: 325 MiB with 18 plugins on a Legion Go 2, 640 MiB with Decky Loader. Plugins still
  run in their own processes; the code they share is in memory once.
- The loader starts faster: with 18 plugins on a Legion Go 2 it is ready after 0.4 s, Decky Loader after 1.9 s.
- Updates of DeckyReloaded are small: 4 MB instead of 29, except when its Python changes too.
- DeckyReloaded brings its own Python, in `/opt/decky-reloaded`. Going back to Decky Loader removes it.
- A CPU with AVX2 and ADX is needed (Intel since Broadwell, AMD since Zen). The installer says so before it changes anything.
- There are no more builds for Windows and macOS; DeckyReloaded never had an installer for them.
- Turning a plugin back on no longer waits a second first.
- The first call to a plugin after its backend starts no longer waits 2 seconds (about 0.05 s on a Legion Go 2).
- Events a plugin's backend sends right after its start reach its panel; before, those of the first 2 seconds were lost.

### 🐛 Fixed

- Security: a link the user put in `~/homebrew/data`, `settings` or `logs` could make DeckyReloaded create a folder anywhere
  and hand it to the user; where updates of a plugin may come from, and a backup waiting to be restored, could be changed
  by any program of the user's; plugins' sockets had guessable names; plugins without root kept root's groups. See
  `docs/security.md`.
- Plugins read `DECKY_VERSION` as `v3.3.1`, the Decky Loader whose plugins DeckyReloaded runs. They read DeckyReloaded's own
  1.x before, which looked like a very old Decky to plugins that check it.
- A plugin's backend starts in `~/homebrew/services`, as on Decky Loader, so files it names without a folder land where they did.
  DeckyReloaded makes that folder when no Decky Loader was installed before; plugins such as Decky DoT DNS lost their settings there.
- An update of DeckyReloaded is refused when the release holds another version than its number says. The signature alone
  would let an older signed release pass as a newer one.
- "Turn all on" and going back to a plugin's previous version leave plugins on the block list off. Turn one on by itself
  to use it anyway.
- A restore that fails halfway through a plugin's settings puts that plugin's settings from before back.
- The screen after Steam crashed several times in a row offers to go back to the stable version on the beta, instead of
  saying the version is the newest.
- The installer: an interrupted switch from Decky Loader brings Decky Loader back; `~/homebrew` as a mount point is
  refused before anything stops; the stable channel skips a beta published as a full release; installing an older version
  than the one in place says so and asks first; a GitHub token is no longer visible to other programs.
- The installation command in the README works without an admin password: the installer asks for one or offers the temporary one.
- A release holds `LICENSE`, `NOTICE` and the licenses of everything built into it.
- The install and update windows name a plugin's own repository once as its source, write a release's version as the plugin list
  does ("1.1.0", not "v1.1.0"), and start the warning about something another plugin also changes with a capital letter.
- "What's new" shows a release's text without its Markdown marks, and the message that there is no text once, not twice.
- An uninstall that leaves files behind names them in the panel's language and short enough for the notification.
- The screen after Steam crashed several times in a row is also in Polish.
- DeckyReloaded's logo in a notification has room around it and fits Steam's short notification.
- An install agreed to after the question had closed (the loader started again in between) says so, instead of a notification
  with no reason.
- After "Save report" with a controller, the field with the saved file is selected; nothing was.
- Decky Loader's store as a source loads: it refused the list to DeckyReloaded's version number.
- An install that fails after the user's yes says why in the panel's language, not in English.
- A plugin whose backend stopped no longer says to reload it while it restarts by itself.
- The screen after Steam crashed several times in a row is there again, and Steam restarts after it. It looked for Steam's window by an old
  name, so nothing happened.
- Sorting the store by downloads or date works for plugins that are in several sources. Only 12 of 1168 had a number before, because the
  source shown first often has none. Plugins no source knows a number or date for come last.
- A web page can no longer take over the loader by pointing its own name at the device (DNS rebinding). The loader only answers when it is
  asked by an address or as `localhost`.
- A ZIP with a second plugin in it is refused. The install window only told about one, and the other was installed without a question, also
  with root.
- A damaged settings file of the loader is kept as `loader.json.broken`. Before, the next change of a setting replaced it, and the plugin order,
  the hidden and the disabled plugins were gone.
- Safe mode also starts when only Steam's window crashes and not all of Steam's browser, and when many plugins are installed.
- A plugin that runs out of memory no longer takes down the loader and all other plugins with it.
- A plugin that is turned off while its panel loads stays off. One that fails while it is turned off, updated or uninstalled no longer stays
  in the menu.
- After an update or a restart of a plugin its open panel is the new one.
- The store offers the update, not "Installed", for a plugin older than all versions in the list, and after the install window was cancelled.
- A source that takes the question and never answers no longer holds up the store and the search for updates.
- The file picker says when a folder does not exist or cannot be opened. Before, the files of the last folder stayed. A slow or huge folder
  no longer holds up the plugins.
- A folder of the system that a link in `~/homebrew/data`, `settings` or `logs` leads to no longer becomes the user's, and files only root may
  read are not sent through such links.
- Switching from Decky Loader copies `~/homebrew` also when it, or a big folder in it, is a link, for example to an SD card. Before, both
  loaders used the same files. A switch that was interrupted is put right the next time.
- Going back after a failed update starts the loader also when the disk is full.
- Dates and times in the file picker, the notifications and the store are written as in the panel's language.
- The warning about a missing checksum also shows for plugins from a source, not only for some.
- "Reinstall" says why when it cannot: the source is not answering or no longer has that version.
- Names with `&`, `/` or an apostrophe no longer show as codes in the panel's texts.
- A DeckyReloaded update that fails halfway (lost connection, wrong checksum) changes nothing. Before, its two parts
  could end up in different versions.
- A failed DeckyReloaded update, or a failed search for one, shows the reason. Before, the progress bar stayed at 0%.
- Testing builds replace the whole loader, not only one of its two parts.
- The crash screen's button for remote debugging and SSH turns SSH on as well. Before, it only said so.
- Programs on the device can no longer read any file of the system, with root's rights, through the loader's addresses for
  plugin files.
- Plugins that restart the loader by the name of Decky Loader's service (`plugin_loader`) restart DeckyReloaded, instead of
  starting Decky Loader in its place. Going back to Decky Loader gives the name back.
- A failed plugin update (lost connection, wrong checksum, broken ZIP) keeps the installed version running. Before, the
  old version could already be gone.
- Updating a plugin keeps its place in the list and leaves it hidden, frozen or disabled if it was.
- Uninstalling a plugin also removes its empty settings, data and log folders.
- Error messages from the loader's backend are no longer empty in the panel.
- When a plugin's backend process ends unexpectedly, the loader no longer keeps a CPU core busy until it restarts,
  and calls from the plugin's panel fail at once with an error instead of never returning.
- A plugin that was turned off no longer comes back, with nothing in it working, when Steam's interface reloads.
- A backend that hangs while the service stops no longer keeps running in the background after the stop.
- After the backend crashes, its plugin processes are stopped too, so the restarted service does not run every plugin
  twice.

## [0.1.0] - 2026-12-09

### ✨ Added

**Loader**
- Runs Decky Loader plugins unchanged, from the usual `~/homebrew` folders.
- Built on Decky Loader 3.3.1 and works with the stable Steam client; Steam beta clients are not supported yet.

**Install**
- One-line installer and a desktop launcher. Without an admin password it offers a temporary one (`Decky!`) and
  removes it when it is done.
- Switching from Decky Loader keeps Decky's folder untouched as `~/homebrew-decky`; DeckyReloaded works on a copy.
- Going back to Decky Loader restores it as it was; DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded`.
- If DeckyReloaded does not start after installing, Decky Loader comes back by itself.

**Store**
- Plugin sources: DeckyReloaded's list, DeckyHub and Decky Extended by default, any other source (also in Decky
  store format) by URL.
- Plugin cards show the source, whether the author used AI, and a warning when a download has no checksum.
- DeckyHub releases are remembered for an hour, also across restarts, so GitHub's limit of 60 checks per hour is
  rarely reached; when it is, the store says when to try again.

**Usage**
- The settings show how much memory and disk space the loader takes with all plugins, and the plugin list the memory of each plugin with
  the programs it started. The Quick Access menu can show the number of plugins and their memory; this is off by default.

**Updates**
- A banner above the plugin list when a new DeckyReloaded version is out; automatic checks and the banner can be
  turned off.
- Loader updates are checked against their SHA-256 checksum before they are installed.

**Translations**
- Polish translation completed.

### 🔧 Changed
- **Store:** plugin sources replace the store channel setting; a custom store URL set before stays as a source.

### 🐛 Fixed
- Plugins could miss their `_unload` and be killed after 5 seconds when the loader stopped; they now stop cleanly.
- A failed download of the service file during an update no longer replaces the unit with an error page, which kept
  the loader from starting after the next reboot; nothing is replaced until every file is checked.
- The updated loader binary is no longer writable by every user (it runs as root).
- The updater settings page no longer breaks on a release without a date, and shows the date in the panel's language.
