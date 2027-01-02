# Changelog

All notable changes to DeckyReloaded, newest first.

## [1.0.0] - YYYY-MM-DD

The first public version, released first as the beta 1.0.0-pre.1. DeckyReloaded is a plugin loader for SteamOS handhelds
that runs Decky Loader plugins without changes, in Decky Loader's place. Decky Loader's own folder is kept untouched.

**Install** in Desktop Mode, in a terminal:
`curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-pre.1/decky-reloaded.sh && bash decky-reloaded.sh install`

On KDE Plasma (SteamOS) you can instead open `decky-reloaded-installer.desktop` from the release: a window does the same.

**Going back to Decky Loader:** **DeckyReloaded** in the application menu, or
`bash /var/lib/decky-reloaded/app/decky-reloaded.sh uninstall`. It needs no internet. Decky Loader comes back as it was; DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded`.

**Not yet released**

- Installing stops when another plugin loader starts with your session (`systemctl --user`), and DeckyReloaded's log names
  one it finds: two loaders could make Steam's interface crash until DeckyReloaded stopped.
- A plugin no longer treats a message cut off by a closed connection as a call, and a waiting call is no longer lost.

**New in 1.0.0-pre.3**

- The panel starts also when the network changes at that moment; before, it could stay away until Steam was restarted.
- A message says when Steam is too old for the panel, and the rescue page when another program uses Steam's port 8080.
- When Steam's interface crashes and plugins run, the crash screen offers to turn them all off. It also comes on Steam versions
  where it could not find Steam's error reports.
- An error in a plugin's Python code is in the log with its file and line. A result that cannot be sent is an error instead of a call
  that never ends.
- A download through the loader ends with an error when the server is silent for 5 minutes, instead of waiting for ever.
- The file picker opens the home folder when a plugin gives no start folder, and the right folder when it gives a file.
- With an encrypted home folder the plugins start once it is unlocked.
- A first install, or one with `--version`, also works when GitHub takes no more requests from your network.
- A toast that a plugin takes back also leaves the queue.
- Notifications show up to two lines instead of one that was cut off.
- A restored backup is confirmed when the panel is back, and a restore that fails says why.
- Connecting to GitHub again with **New code** works; before, the window closed.
- A failed check for updates says so, instead of "update failed".
- An address of a source or a file can be typed without `https://`.
- The crash screen and the rescue page say more clearly what a button does and what went wrong; without Decky Loader on the
  device, the rescue page speaks of removing DeckyReloaded.
- After a switch between the loaders that did not finish, the installer's window can turn DeckyReloaded on again. After going back
  it lists the plugins that Decky Loader does not have under **Details**.
- Arabic: versions, dates and paths inside a sentence are no longer drawn back to front.
- While a plugin is being moved in Settings → Plugins, a tap on another row puts it there.
- The panel is in Arabic and in Spanish of Latin America when Steam is, and its pages are laid out right in Arabic.
- Clearer texts in all languages.
- A plugin with an empty name no longer stops DeckyReloaded and all other plugins from starting.
- With an encrypted home folder, plugins that use the system's Python modules work once it is unlocked.
- Backups: plugins that update themselves from now on can be installed again after a restore, and those from a ZIP that is not on this
  device are listed to install by hand. One plugin with very large settings no longer pushes out the settings of others, a
  backup too large to restore is refused at once, and a full disk no longer leaves half a file.
- Going back to a plugin's older version also restores where its updates come from. With the settings on a full card it keeps the
  present ones instead of losing both.
- A plugin can be uninstalled when the disk is full, and when its folder was deleted or damaged by hand.
- Plugin downloads stop at 4 GiB, and a compressed one no longer fills the memory. Backups, logs, going back and
  uninstalling with data no longer follow a link to files of the system.
- The update button comes back after an update that failed, wherever it was started. The dot for an update stays when Steam's
  interface restarts.
- With **Check for updates automatically** off, the panel no longer looks for plugin updates at its start.
- A program of another user of the device can no longer slip a request to the loader by closing its connection at once, or by
  opening very many of them.
- A turned-off plugin stays in the list when it could not be uninstalled. A plugin's panel that loads too slowly shows an error.
- A plugin's own GitHub address for updates never offers a prerelease.
- Installer: "Update DeckyReloaded" follows the channel chosen in Settings. With nothing newer it repairs the installation and
  keeps the version you had before. A first install that did not start leaves nothing behind.
- A new version that starts but crashes every few seconds is replaced by the one before. Until now it could pass the check.
- Installer: installing the newest version again when it does not run no longer deletes the version you had before.
- Plugins start also when `data` or `logs` in `~/homebrew` is a link to a drive that is not there.
- Reports can be saved when `logs` is a link to another drive, and a new report stays when the clock went back.
- A plugin turned off or updated right after its start ends as it should, instead of being killed after 5 seconds.
- Installer: switching the version on a full disk no longer takes away the version that works.
- Installer: a drive mounted at a folder in `~/homebrew` is refused, because the next start of the device could fail. Mount it
  elsewhere and make the folder a link to it.
- Installer: without Decky Loader, DeckyReloaded can be repaired and removed after `~/homebrew` was deleted.

**New in 1.0.0-pre.2**

- Armada: an update of the system no longer changes DeckyReloaded's update channel or puts Decky Loader into its folder. On
  Armada, update from 1.0.0-pre.1 with the installer this one time (the command above); later updates work from the settings.
- The libraries that load the panel's translations are updated; the old versions had known security problems.

**Known limits**

- Tested on a Lenovo Legion Go 2 (SteamOS, x86_64) and an AYN Odin 3 (Armada, ARM64), not yet on a Steam Deck. The
  compatibility test with every plugin runs on x86_64; ARM64 is checked on the Odin 3 only.
- Bazzite and CachyOS Handheld: the installer is tested, Steam's interface not yet.
- On x86_64 a CPU with AVX2 and ADX is needed (Intel since Broadwell, AMD since Zen); the installer checks it first.
- What differs from Decky Loader, and why:
  [known differences](https://github.com/DeckyReloaded/decky-reloaded/blob/main/docs/compat/known-differences.md).

**Reporting a problem:** save a report (Settings → General → **Save report**, or `bash /var/lib/decky-reloaded/app/decky-reloaded.sh report`) and
attach it to an [issue](https://github.com/DeckyReloaded/decky-reloaded/issues). Questions go to
[Discussions](https://github.com/DeckyReloaded/decky-reloaded/discussions), security problems to a private report
([SECURITY.md](https://github.com/DeckyReloaded/decky-reloaded/blob/main/SECURITY.md)).

### ✨ Added

**Install and going back**
- The installer has a window: install, update, switch the version and go back to Decky Loader with a few clicks. The text menu
  stays for systems without GTK 4.
- "DeckyReloaded" in the application menu opens it. Going back to Decky Loader works without internet, also when DeckyReloaded
  does not start or its files are damaged.
- Before going back, the installer checks that Decky Loader can start again and tells you if it cannot. It also lists the
  plugins Decky Loader does not have, or has in an older version.
- Nothing of DeckyReloaded is deleted until Decky Loader really answers. If it does not start, you can try again, turn
  DeckyReloaded on again, or remove it all the same (`uninstall --anyway`).
- The version of DeckyReloaded you had before stays on the device after an update, so going back to it needs no network: on
  the rescue page, in the installer, or with `decky-reloaded.sh rollback`.
- After Decky Loader's installer ran over DeckyReloaded, **Use DeckyReloaded** in the installer's window ("Switch to version"
  in its menu in a terminal) turns DeckyReloaded on again with its plugins and settings, also without internet.
- A rescue page for when the panel does not show in Steam: "DeckyReloaded – rescue" (on the desktop and in the application
  menu) opens a page in the browser that turns plugins and safe mode on and off, updates DeckyReloaded, switches to the
  version before, goes back to Decky Loader and saves a report. Without a browser it shows the installer's menu.
- `install --version TAG` installs a chosen release, also an older one; `report` saves a problem report when the panel or the
  loader does not start.
- `status` tells when Decky Loader's installer (also `ujust setup-decky` on Bazzite) was run while DeckyReloaded was in use,
  and how to set it right.
- Installs on systems where `/opt` is read-only, such as Armada.

**When something goes wrong**
- When a Steam update stops DeckyReloaded's panel from working, a message in Game Mode says so. DeckyReloaded looks for a newer
  version at once and installs it by itself as soon as no game runs, once per version and never one you went back from. With
  automatic update checks turned off it only shows the message.
- When a new DeckyReloaded version does not start, the one before comes back by itself and a notification says so. The
  installer does the same.
- A plugin whose backend crashes starts again on its own after 2 s, then 10 s, then 30 s; after a fourth crash within 10
  minutes it stays stopped until it is reloaded. The plugin list says so.
- A plugin that crashes Steam's interface no longer leaves the crash screen up: the loader retries once, then turns that
  plugin off and says so.
- Safe mode: when Steam closes or freezes three times in a row, or the loader fails to start three times, it runs without
  plugins. The panel says which plugin was loading last and turns on all plugins, or all except that one, with one button.
- A Steam interface that a plugin froze is restarted after a minute.
- A broken plugin component, route patch or Quick Access tab patch fails on its own instead of taking the menu with it.
- What a plugin leaves running, such as a music player, ends when the plugin is disabled, uninstalled, reloaded or crashes.
  Programs it started apart on purpose stay.
- A notification when a plugin, with the programs it started, holds more than 1 GB of memory for 5 minutes or longer.
- The plugin list says when a plugin's panel cannot be loaded or showed an error; "Information" has the error, to send to the
  author.
- "Turn all off" and "Turn all on" in the plugin list, to look for the plugin behind a problem.
- Save report in General → About: versions, plugins and logs go into one file in `~/homebrew/logs`. Nothing is sent.
- A plugin's log in its menu: Information → Log, with tokens hidden, and a button to copy it.

**Installing plugins**
- The install window looks into the file before it asks: where it is from, whether it gets root, whether it fits the device's
  processor, what it downloads on top and which plugin it replaces, also one with another name in the same folder. A file that
  cannot be installed says why.
- A plugin that gets root for the first time has its own question, and so has an update that wants full access (root) or
  another address for updates. In "Update all" those plugins can be skipped, the others are updated.
- An update from another author than the installed plugin, or over one installed from a ZIP file, is shown separately and left
  out of "Update all"; the install window says who wrote the installed and the new version.
- The plugin list says where each plugin comes from: its source, a ZIP file or its GitHub repository.
- A GitHub repository can be added as a source of its own: one plugin, from its releases.
- An optional connection to GitHub, in the settings under "Sources" and in the store: 5000 questions about plugins in an hour
  instead of 60. DeckyReloaded can only read what is public, and the plugins never see the key.

**Your plugins and settings**
- Back to the previous version of a plugin: after an update the old version and its settings are kept, and the plugin's menu
  (and its crash screen) can put them back. The version gone back from is not offered again; a newer one is.
- What's new in a plugin: its update window shows the notes of its GitHub releases since the installed version.
- Backup and restore in General: DeckyReloaded's settings, the plugins with where they came from, and their settings in one
  file in `~/drl-backups`. Restoring installs the plugins that are missing. It names the plugins whose settings could not be
  saved.
- The uninstall window can also delete the plugin's settings, data and logs, and says how much that is. Off by default.

**The panel**
- Every text in all 23 languages, also the ones Decky Loader left in English or empty.
- Works on the stable and beta Steam clients, with the same `@decky/ui` 5 as Decky Loader. A Steam client from before its new
  interface (ES modules) is not supported.
- Fixes for Steam updates can arrive as data: the loader downloads extra ways to find Steam's parts (`lookups.json`) and uses
  them when its own way finds nothing. The file only says what to look for, never runs code.
- A DeckyReloaded button in the SteamVR dashboard bar.
- Restart DeckyReloaded on the Developer page, with a second press to confirm.

**For plugin authors**
- Plugins with a backend in Rust (`decky_reloaded.backend` in `plugin.json`, a program for each processor): DeckyReloaded runs
  the program without Python, supervised like any plugin; the same plugin runs on Decky Loader through a small `main.py`. Such a
  plugin can read DeckyReloaded's version and ask for a restart of its own backend. One with no program for the device's
  processor, or one that needs a newer DeckyReloaded, is refused in the install window.
- The `drl-plugin` library (MIT or Apache-2.0), an example plugin, `scripts/build-rust-plugin.sh` (both processors, no C
  compiler) and a guide in `docs/plugins/rust.md`.
- One optional field for any plugin: its own source of updates (`decky_reloaded.updates`), so DeckyReloaded finds and installs
  its updates without an updater in the plugin.
- Plugin API version 3 from Decky Loader 4.0: plugins can patch Quick Access tabs.

### 🔧 Changed

**Install and updates**
- Updates of DeckyReloaded are signed: the loader and the installer only take a release signed with my key, kept offline,
  and check every file against it. An old release offered under a newer version is refused.
- The update channels are Stable and Beta, and take the highest version, not the last published one. After a switch from Beta to
  Stable the settings offer to go back to the newest stable version. The Testing page for builds of pull requests is gone.
- The installer never goes back to an older version by itself: use `install --version TAG`. `install` follows the update
  channel chosen in Settings; while none is chosen, it looks for newer betas only when a beta is installed.
- The installer of a release first looks for a newer release and runs that release's installer instead, so an old download link
  keeps working. It tells apart no network, GitHub's limit on requests and other GitHub errors.
- Closing the terminal or the window, or logging out, no longer interrupts an install. After a power cut, run the same again and
  it finishes.
- When a step of an install or a version switch fails, the version before or Decky Loader runs again.
- An old `~/homebrew-reloaded` folder no longer blocks going back to Decky Loader: it is kept under a name with the date.
- The temporary password is removed also when the installer is closed or fails; after a power cut the next run removes it. A
  password you have set yourself since is never removed.
- An update of DeckyReloaded or of plugins is announced once instead of at every start, and not while a game is running.
- Updates of DeckyReloaded are small: about 4 MB instead of 29, except when its Python changes too.
- DeckyReloaded brings its own Python, in `/opt/decky-reloaded`. Going back to Decky Loader removes it.
- A CPU with AVX2 and ADX is needed (Intel since Broadwell, AMD since Zen). The installer says so before it changes anything.
- There are no more builds for Windows and macOS; DeckyReloaded never had an installer for them.

**Plugins**
- Plugins' files live in `/home/.decky-reloaded/plugins`, which only root can change; `~/homebrew/plugins` leads there, and
  plugins see the same paths as before. The installer moves them, and moves them back when going back to Decky Loader.
- A plugin is updated from the source that has its newest version, and from the one it was installed from when several have it.
  Only files of the same author count. When a release has no file, the next source with the same plugin is used.
- Default plugin sources are DeckyHub and Decky Extended; Decky Loader's store is on the list, turned off. DeckyReloaded keeps
  no plugin list of its own.
- When a plugin cannot be installed, a notification says why. Before, the window just closed.
- Large plugins install on slow connections too: a download fails only after a minute without any data. A plugin's ZIP is no
  longer held in memory.
- An installed plugin is fully written to the disk before it replaces the old one.
- A plugin's ZIP file unpacks to at most 100,000 files and 4 GiB. One downloaded over plain `http://` from another device needs
  its SHA-256.
- A plugin's update that wants root needs the install window: the plugin cannot confirm it for itself.
- A plugin whose panel fails when it is opened stays on; its panel says so, with a button to try again and one to turn it off.
- Decky's store counts only installs of plugins found in that store.

**The panel**
- A new crash screen: it says in one sentence what failed and why, with one main button that fits the cause; everything else is
  under "More options". It works with a gamepad, in all languages, and can save a report.
- The store fits six plugins on the screen instead of two, can be filtered by category, and opens a plugin in a window with its
  full description, repository, tags and the choice of a version. The button says "Update to …" or "Installed".
- The store shows plugins of different authors with the same name separately, each with its GitHub repository, and a plugin
  with two names once.
- "Sources" is a settings page of its own, with installing from a ZIP file or an address, also without developer mode. Each
  source says how many plugins it has or that it does not answer.
- The Quick Access menu shows a plugin's name next to its icon, an orange dot for an update and a yellow sign when its panel
  fails.
- Plugins in the settings: the large button is there only when there is an update, "Reinstall" moved into the menu "…". The
  order, own or alphabetical, is chosen above the list, and "Move" in a plugin's menu moves it with a gamepad.
- When a Steam update breaks one loader feature (toasts, the Quick Access tab, routes), only that feature stops.
- Remote CEF debugging and React DevTools say that anyone on the network can take over the device while they are on.
- DeckyReloaded's own logo in place of Decky Loader's, sentence case everywhere in English, and clearer wording.

**Speed and memory**
- The loader and its plugins use less memory and start faster on a Legion Go 2: about 145 MiB instead of 307 for the loader and
  7 plugins in Python, and 16 plugins loaded after 0.4 s instead of 1.6. Plugins still run in their own processes; the code
  they share is in memory once. The loader gives memory back after a plugin sends a very large message.
- Turning a plugin back on no longer waits a second first, and the first call to a plugin after its start no longer waits 2.
- Sorting the store by name is much faster.

### 🐛 Fixed

**Security**
- Programs on the device can no longer read any file of the system, with root's rights, through the loader's addresses for
  plugin files.
- A web page can no longer take over the loader by pointing its own name at the device (DNS rebinding).
- Only root, DeckyReloaded itself and the Steam user get the loader's token; other users, system services and the network get
  none, also with `SERVER_HOST` changed.
- A link in `~/homebrew/data`, `settings` or `logs` could make DeckyReloaded hand a folder of the system to the user, or send a
  file only root may read.
- The installer, which runs as root, no longer writes through links in the user's folder, and a GitHub token is no longer
  visible to other programs.
- Plugins' sockets had guessable names, and plugins without root kept root's groups.
- A ZIP with a second plugin in it is refused. The other one was installed without a question, also with root.
- Libraries of the panel with known security problems are updated.

**Install and updates**
- A DeckyReloaded update that fails halfway (lost connection, wrong checksum) changes nothing. Before, its two parts could end up
  in different versions. A failed update, or a failed search for one, shows the reason.
- The installation command in the README works without an admin password: the installer asks for one or offers the temporary one.
- `~/homebrew` as a mount point is refused before anything stops.
- Switching from Decky Loader copies `~/homebrew` also when it, or a big folder in it, is a link, for example to an SD card.
  Before, both loaders used the same files.
- Going back works after `~/homebrew` was deleted, and turns Decky Loader on again after SteamOS was installed again.
- The installer writes everything to the disk before it switches, so a power cut does not leave empty files.
- After a switch of the update channel, a version of the other channel is no longer offered when GitHub does not answer.
- On Armada, an update of the system no longer changes DeckyReloaded's update channel or puts Decky Loader into its folder, and
  an update from the settings also brings the new service file.
- A release holds `LICENSE`, `NOTICE` and the licenses of everything built into it.

**Plugins**
- Plugins read `DECKY_VERSION` as the newest stable Decky Loader that this release was compared with (`v4.0.0` when this was
  written), and get the same version when they ask in their panel. They read DeckyReloaded's own before, which looked like a
  very old Decky.
- A plugin's backend starts in `~/homebrew/services`, as on Decky Loader, so files it names without a folder land where they
  did; plugins such as Decky DoT DNS lost their settings there.
- Plugins that restart the loader by the name of Decky Loader's service (`plugin_loader`) restart DeckyReloaded, instead of
  starting Decky Loader in its place.
- A failed plugin update (lost connection, wrong checksum, broken ZIP) keeps the installed version running. Before, the old
  version could already be gone.
- Updating a plugin keeps its place in the list and leaves it hidden, frozen or disabled if it was. A newly installed one is
  last in the menu at once.
- Uninstalling a plugin also removes its empty settings, data and log folders.
- A plugin that was turned off no longer comes back when Steam's interface reloads or its panel is still loading.
- After an update or a restart of a plugin its open panel is the new one.
- Events a plugin's backend sends right after its start reach its panel; before, those of the first 2 seconds were lost.
- When a plugin's backend ends unexpectedly, the loader no longer keeps a CPU core busy, and calls from the plugin's panel fail
  at once with an error instead of never returning. Calling a loader function that does not exist gives an error with a text.
- A plugin that runs out of memory no longer takes down the loader and all other plugins with it.
- A plugin's old copy, still ending after the loader crashed or was killed, no longer runs next to the new one or undoes what
  that one set.
- A request made for a plugin ends when the server disappears in the middle of the reply, for example after sleep. Redirects
  whose address has another address in it work.

**The panel**
- A damaged settings file of the loader is kept as `loader.json.broken`. Before, the plugin order and the hidden and disabled
  plugins were gone.
- The screen after Steam crashed several times in a row is there again, and Steam restarts after it.
- The crash screen's button for remote debugging and SSH turns SSH on as well. Before, it only said so.
- Decky Loader's store as a source loads: it refused the list to DeckyReloaded's version number.
- A source that takes the question and never answers no longer holds up the store and the search for updates.
- A plugin list that keeps one download address for every version gets its updates.
- The store offers the update, not "Installed", for a plugin older than all versions in the list. Sorting by downloads or date
  works for plugins that are in several sources.
- "Reinstall" installs the version you have, not a newer one, and says why when it cannot.
- The warning about a missing checksum also shows for plugins from a source.
- The file picker says when a folder does not exist or cannot be opened, is not empty after "Show more" and a change of folder,
  and a slow or huge folder no longer holds up the plugins.
- DeckyReloaded's icons in the Quick Access menu no longer multiply when a plugin adds or removes a tab.
- Startup tries again when Steam reloads while the loader is reading its modules, and no longer waits 5 seconds with React
  DevTools on.
- Dates and times are written as in the panel's language, and names with `&`, `/` or an apostrophe no longer show as codes.
- Error messages from the loader's backend are no longer empty in the panel.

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
