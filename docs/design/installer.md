# Installer, updates and network in the core

How the core reaches the network, installs plugins and updates itself, and what `dist/decky-reloaded.sh` does. The code:
`net.rs`, `requests.rs`, `installer.rs`, `updater.rs`, `system.rs`, `legacy.rs`. The plugin lists are read in the panel
(`frontend/src/sources/`).

## HTTPS client

`hyper` (already used) over `rustls` with the `graviola` crypto provider and the Mozilla roots (`webpki-roots`), like
aiohttp with `certifi`.

- Why not the usual providers: `ring` and `aws-lc-sys` contain code that is only under Apache-2.0, which cannot be
  combined with GPL-2.0. `graviola` is Apache-2.0, ISC or MIT-0 at choice. It also needs no C compiler, so the static
  builds for x86_64 and arm64 stay as they are. The roots add the licence CDLA-Permissive-2.0 to `deny.toml`.
- Its cost: a young library, and it needs `aes ssse3 avx avx2 adx bmi2 pclmulqdq` on x86_64 (Intel from 2014-2015, every
  AMD Zen) and `aes sha2 pmull neon` on arm64. Older CPUs are not supported (decided
  2026-12-10): the core says so and stops, the installer refuses them before changing anything.
- Tried 2026-12-10: GitHub (API, raw, release files), both plugin stores and their CDN, nightly.link, Steam,
  HowLongToBeat and SteamGridDB answer; expired, self-signed and wrong-host certificates are refused.
- A new connection per request, redirects followed (at most 10), cookies kept only between the redirects of one request:
  as aiohttp does here. Addresses are normalized like its `yarl`.
- TCP keepalive ends a request whose server is gone, for example after sleep. Otherwise it could wait for ever.

`/fetch` stays a proxy without changes to the body: headers as in CONTRACT.md §3.5, the reply is streamed and not
decompressed. Its `auth` token is the one the host sends in its `hello`. A server silent for 5 minutes within its answer ends it
with an error; the time the reader takes does not count, and a stream may last as long as it likes.
`utilities/http_request` knows the options of aiohttp listed in [python-host.md](python-host.md), "What moved to
the core", and refuses the rest.

The contract test covers both routes with a local server that answers with what it got (`tests/compat/network.py`,
recorded on unmodified Decky). Three differences do not count: Decky also offers `zstd` to servers, writes JSON bodies
with spaces, and lists more headers as readable on its own error page.

## Installing

Events, progress numbers and the order of steps are Decky's (CONTRACT.md §1.5). What differs is when the old version
goes away:

1. Download the ZIP straight into `plugins/.drl-install-<n>/plugin.zip`, or copy the file there, counting its SHA-256 on
   the way, and check it. The ZIP is never in memory whole, also when the server sends it
   compressed; unpacking reads it from there too. A file the install window
   looked into is taken from the window's own stage. A download may take as long as it needs, but fails after 60 s
   without any data or past 4 GiB.
2. Unpack into `plugins/.drl-install-<n>/new` and find the plugin by name. The folder has no `plugin.json` of its own,
   so neither the file watcher nor a start takes it for a plugin.
3. Download `remote_binary` files straight into it in the same way, check their SHA-256 (progress 78, so the panel says
   what takes long), then set modes and owners and flush it all to the disk (`syncfs`): after a power cut the renamed
   folder must not have empty files.
4. Only now stop the old version: its process runs `_unload` and `_uninstall`, as in Decky.
5. Swap the folders by renaming (same file system): the old one goes to `.drl-install-<n>/old`, and back if the new one
   cannot be moved in. Load the new one.

What a crash leaves behind is cleaned up at the next start, before the plugins are listed: an old version whose
replacement never arrived (it is still in `new`) is put back.

In Decky steps 1 to 3 partly come after 4: a wrong checksum or a lost connection during an update leaves the user
without the plugin. A failure here leaves the old version installed and running.

**Failures are answered.** In Decky a failed install only shows in the log and the window just closes. Here
`confirm_plugin_install` fails with `InstallError` and `<name>: <reason>` (one line per plugin that failed; the others
are installed), and the panel shows it in a notification. A wrong ZIP is told apart: not a ZIP or damaged, no plugin
in it, packed without a folder or one folder too deep, more than one plugin, the source code instead of the release.
The panel's own window gets each reason as a step code and says it in the user's language; Decky's route keeps the English text.

**The store's install counter** only hears of plugins found in Decky's store (`source` is its address; decided
2026-12-10). Decky reports every install from a URL, to the store chosen in the settings. Sent without
`X-Decky-Version`: the store answers 426 to any version below Decky Loader's 3.3, so to DeckyReloaded's own too.

ZIP files, from the 1138 plugins of the full test: only "stored" and "deflate" are used; 37 have more than one folder at
the top, but none has two plugins, so a ZIP with two is refused; some have names with a backslash, some have symbolic links. All as Python's `zipfile` does it: every top
folder is unpacked, a backslash is part of the name, a link becomes a small text file, `..` and absolute paths are
made harmless.

### Settings of a plugin

- **Update:** the plugin keeps its place in `pluginOrder` and stays hidden, frozen or disabled if it was (decided
  2026-12-10; Decky loses all four). A disabled plugin is updated and not started.
- **Uninstall:** all four are removed, as in Decky.

### Uninstalling

`utilities/uninstall_plugin(name, remove_data = false)`. The second argument is new:

- always: the plugin's processes, its folder, its entries in `loader.json`, and its folders in `settings`, `data` and
  `logs` when they are empty;
- with `remove_data`: these three folders with their content.

The plugin's folder is moved away in one step and then deleted; on a disk too full for that it is deleted in place.

With `remove_data` the route fails when something could not be deleted; without it, it answers as in Decky. The question is in the
uninstall window: [uninstall-and-broken.md](uninstall-and-broken.md). Files a plugin wrote elsewhere are only known to the plugin
(`_uninstall`).

### Where a plugin came from

Key `drl_plugin_origins`: `{name: {"artifact", "source", "version", "time", "sha256", "updates"}}`, written after an
install. It decides where updates may come from, so it is kept where only root can change it: `trusted.json` in
`/var/lib/decky-reloaded` (moved there once from `loader.json`; a loader run by hand without that folder keeps it in
`loader.json`). `utilities/settings/get` reads it from there, `utilities/settings/set` refuses it.
`source` is the list the panel found the plugin in, a new optional sixth argument of `install_plugin` and a field of
the requests in `install_plugins`; null for a ZIP or URL. The panel reads it to
keep a plugin with one source of updates: [sources.md](sources.md). Plugins installed earlier have no entry.

About 120 plugins update themselves through `install_plugin`, often from a file they downloaded first. That keeps the `source`, and for
a file the `artifact` too, with `"other_file": true`: `sha256` is then not of the file at that address, and a restored backup asks
for it without the checksum. Without an entry before, a file writes none. The user's own file or address has the version `dev`.

## Other operations

The file watcher stays on during an install: the new version is complete when it appears, and only plugins with the `debug`
flag are reloaded for a change. (Decky switches it off; it stays off after a failed install, and an update loads the new
version twice.)

Installing and uninstalling run in the plugin's own queue (`manager.rs`), so a reload or disable waits for them.

## Loader updates

In `updater.rs`. Routes, answers and events stay those of `updater.py`. What is in a release and where it goes:
[python-host.md](python-host.md), "Files". What is different:

| `updater.py` | In the core |
|---|---|
| The core is replaced before the loader is downloaded and checked: a lost connection in between leaves a new core with an old loader | everything is downloaded, checked and unpacked first, then put in use by changing one link |
| The old files are gone | they stay until the new version works. A version that does not start is replaced by the old one, and a notification says so (decided 2026-12-10; below) |
| The unit comes from the branch (`main`), so it can be newer than the release | it is in the release |
| Testing builds of pull requests can be installed | not offered: they cannot be signed. `get_testing_versions` answers `[]`, `download_testing_version` an `UpdateError` |
| A failed update is not in the log | logged, answered with an error as now, and told to the panel (`updater/update_failed`), whoever started it |

Unchanged: the check every 6 hours (first after 30 s, off with `updateAutoCheck`), the SELinux label, `KEEP_SYSTEMD_SERVICE` (read from our service
file only, not from the environment: Armada sets it there for Decky Loader),
mode 755, the restart without waiting for it.

Channels (decided 2026-12-11): the setting `branch` is 0 Stable or 1 Beta (Decky's Prerelease: releases marked as
such or with `-pre` in the tag). Versions are `1.0.0` and `1.0.0-pre.N` (the release workflow takes no other
form); the loader reports the tag as its version. In a channel the core and the installer take the highest version, not
the last published, so a fix for an older version released after a newer beta never takes beta users back. The core turns Decky's 2, testing
builds of pull requests, into 0 at the next check. After a switch of the channel nothing read for the other one is offered or
installed any more, also when GitHub does not answer then. After
a switch from Beta to Stable the newest stable release can be older than the installed beta: the answer says `older`, the
settings offer to go back to it, and the banner, the notification and the crash screen do not call it an update.

### Signed releases

A release has `SHA256SUMS` (every file of the release, as `sha256sum` writes it) and `SHA256SUMS.sig`, a raw Ed25519
signature of that file. The private key is mine, kept offline and never in CI; its public half is
`dist/release-key.pem`, built into the core (`signature.rs`) and written into `decky-reloaded.sh` (a test checks they
are the same). Both can hold several keys, one PEM block after another, and take a signature by any of them. The Release workflow only makes a draft with `SHA256SUMS`; `scripts/sign-release.sh` checks that it lists
exactly the release's files with GitHub's checksums, signs it, uploads the signature and publishes the release. GitHub makes the tag only then, at the commit the draft was
built from (`target_commitish`), so a build that fails leaves no tag. The workflow makes a draft only from `main` and
only for a tag that does not exist yet.

The core's updater and the installer refuse a release without the signature or with another key, and then take each
file's checksum from the signed `SHA256SUMS` only. A local `--file` install is the user's own choice and is not checked. Not
covered: the first installer script, fetched with `curl` from GitHub. A spare key covers the loss of the first one for
everybody who has a version with both; a key that no installed version has needs a new installer. It does not cover theft:
a stolen key stays valid until users have a version without it. A
newer installer that an older one takes in its place is checked like any file of a release (below).

`SHA256SUMS` names no version, so an old signed build could be offered under a newer tag. Both check after unpacking that
the version the build was packed as (`backend/decky_loader-<version>.dist-info/METADATA`, written by `scripts/pack.sh`)
is the release's tag, and refuse it otherwise. The installer checks the line `INSTALLER_RELEASE` of a newer installer in the
same way before it runs it.

A release holds `LICENSE`, `NOTICE` and `THIRD-PARTY.txt` (every crate and panel package built in, musl and Rust's standard library, with the license
text; `scripts/third-party.py` writes it, `check-rust.sh` fails when it is out of date). The Python archive keeps CPython's
and its packages' own license files.

### Update test

`scripts/update-test.sh` (CI: `update-test.yml`, on a runner thrown away afterwards) installs an older version with its
own installer and lets its own updater take a newer one from a stand-in for GitHub (`DRL_GITHUB_TEST_URL`), through the
panel's routes: it must see the release, check its signature, replace itself, and the new version must answer and stay.
Real releases are signed only with my offline key, so the old version is built from its own commit with a
test key in `dist/release-key.pem`; everything else is that version's code. Two cases: from `v1.0.0-pre.1`
to this commit, and from this commit as `1.0.0-pre.1` to the same commit as `1.0.0` (a stable release is the
last beta with another number).

### The installer script

What `dist/decky-reloaded.sh` does besides copying files (tests: `tests/installer`):

- It is downloaded and then run (`bash decky-reloaded.sh install`), not piped into `sudo bash`: it asks for root itself,
  which is what lets it offer the temporary password, and it needs its own file for that.
- One file is the whole installer: `scripts/pack.sh` puts the window ([installer-window.md](installer-window.md)) at its
  end, after the line `#WINDOW`, and the Release workflow publishes the copy from the package. So the window and the script
  are always of one version, under one checksum.
- The stable channel takes no release whose tag is a beta (`-pre.N`), even one not marked as a prerelease;
  the Release workflow refuses both mix-ups. `install` follows the channel chosen in the panel (`branch` in
  `settings/loader.json`), as the core does; while none is noted there, an installed beta makes it look at betas too. So after
  `install --beta` in the channel Stable, a later `install` takes no further betas. It never
  goes back to an older version by itself: when nothing newer is out, it says so, and with which command to go back
  (`--version TAG`). A beta that does not run is repaired with the newest beta, also in the channel Stable. While there is no
  stable release at all, `install` takes the newest beta and says that it is a test version.
- When the newest version is installed already and runs, `install` downloads nothing: it sets up the folders, the shortcuts and
  the service file and starts the loader again. The version before stays kept. When this fails, or is
  stopped while the loader is still stopping, the version in use is started again. If that one does not stay up, the version
  before is used, and only then Decky Loader. Stopped later, the next run or the next start of the device finishes it.
- The first copy of Decky Loader's `~/homebrew` leaves out `branch` from `settings/loader.json`: Decky's channel is about
  Decky's releases, so the core picks the channel from the version it runs (a beta: Beta), as it does without Decky.
- `~/homebrew`, or `plugins`, `settings`, `data` or `logs` in it, as a mount point is refused before anything stops: it cannot
  be moved aside for Decky Loader, and systemd mounts nothing over the link that `~/homebrew/plugins` becomes, which can stop
  the next boot. Links to a drive mounted elsewhere are fine. Ctrl+C or a
  closed window while `~/homebrew` is copied brings Decky Loader back as it was.
- A command that fails while no loader runs (a folder or `/etc` that cannot be written) ends like a version that does not
  start: the version before runs again, or else Decky Loader. A stop from outside does not wait for that, because the device
  may be turning off: the next run finishes.
- Root never writes to a path in the user's folder that may be a link: the channel in `loader.json` and `.drl-trusted.json`
  are written, and read back, with the user's rights.
- A download is given up when it stands still for a minute, not after a fixed time.
- A `GITHUB_TOKEN` goes to `curl` on stdin, not among its arguments. It says which of these stopped it: no network,
  GitHub's limit on requests without a login (403 with `x-ratelimit-remaining: 0`, or 429; with the time from
  `x-ratelimit-reset`), or another HTTP error.
- Over that limit it goes on without the list when it knows the release: the one from `--version`, or for a first install the one
  this copy comes from. The files come from the release's fixed addresses; the signature and the checksums are checked as always,
  only the size is not known. An installed DeckyReloaded is never told that way that there is nothing newer.
- `scripts/pack.sh` writes the release's tag into the packed copy (`INSTALLER_RELEASE`). Before `install`
  changes anything, that copy looks for the release the command would use (the same channel
  rules; `--beta` counts). When that release is newer and has a `decky-reloaded.sh` in its signed `SHA256SUMS`, it is
  downloaded, checked, and run in place of this copy with the same arguments, with `DRL_INSTALLER_UPDATED=1` so it does
  not look again. With `--version` or `--file`, offline, or when anything about it fails, this copy goes on. A copy from
  the repository (no tag) never does this. So a link to the installer of an older release keeps working. `uninstall` and
  `rollback` never look: they work the same without a network.
- `install --version TAG`: that release, also an older one to go back to by hand; its signature is checked as for the
  newest. The channel setting is not changed.
- `report`: the panel's report for when the panel or the loader does not start ([report.md](report.md)), without sudo; also
  in the installer's window and in its text menu.
- `uninstall` first lists the plugins that Decky Loader's parked folder does not have, or has in an older version (by
  name from `plugin.json`, version from `package.json`, `sort -V`). They stay in `~/homebrew-reloaded`; Decky Loader's
  folder is not changed. The plugin files are read as the user, never as root.
- `rollback`: switches to the version kept before, offline; `rescue`: what the shortcut "DeckyReloaded – rescue" runs;
  `window`: what the shortcut "DeckyReloaded" runs. `install` writes both shortcuts before it starts the loader,
  `uninstall` removes them. All in [rescue.md](rescue.md).
- `install` and `rollback` leave a service file with `Environment=KEEP_SYSTEMD_SERVICE=1` as it is.
- `rollback`, and `install --version` with an older version, note the version they leave in `.tried-for-steam`: the core does
  not put it in again by itself ([steam.md](steam.md), "When the panel does not work").
- What is unpacked or copied is flushed to the disk (`sync -f`) before anything leads there or `~/homebrew` is parked, as in
  the core.
- When a first install does not start, its version and the copy of `~/homebrew` it made are removed again. The copy, kept as
  `~/homebrew-reloaded`, would come back at the next install, older than what Decky Loader has by then.
- `decky-was-enabled` says whether Decky Loader comes back running. When it is missing though `~/homebrew` is
  DeckyReloaded's (SteamOS was installed again and kept `/home`), Decky Loader counts as in use if its parked folder has it.
  After an install that stopped before it took over, `uninstall` leaves Decky Loader on or off as it is.
- `install`, `rollback` and `uninstall` hold the lock `/var/lib/decky-reloaded/.slots.lock`, which the core's update
  and its watcher hold too, and refuse while the watcher runs ([rescue.md](rescue.md), "One change of the slots at a
  time").
- Remote debugging files it had to make for Steam are listed in `cef-made`. `uninstall` removes them when there is no
  Decky Loader, which needs them too.

#### Root

`install`, `uninstall` and `rollback` run as a service of the system, `decky-reloaded-work.service`: closing the terminal or
the window, logging out or killing the script does not stop them half way. Ctrl+C in the terminal does stop them.

1. The user's script hashes itself and asks for root with `sudo`, or with `pkexec` for the window. What root runs is a
   few lines passed as an argument (`ROOT_START`), not the file: they copy the script into `/run/decky-reloaded-work`,
   which only root can open, and go on only when the copy has that hash. The hash is taken after the script has
   replaced itself with a newer one. It does not protect from a program of the same user that changed the script before.
2. The copy starts the service with `systemd-run` and shows its output. The service has one name, so a second one is
   refused (`busy`).
3. Started as root already (`sudo bash …`, the rescue page, the update test) it does the work in place, without the service.

SteamOS has no password for its user, and `sudo` and `pkexec` refuse to work without one. After a yes the script sets
`Decky!`, as Decky Loader's installer does, and leaves the note `~/.decky-reloaded-password`. The service removes both
when it ends, however it ends (`ExecStopPost`); if it never started, the script does. After a power cut in between the
note is still there: the next run uses that password and removes it. A password the user has set since stays: before it
removes one, the script asks `su` whether it is still `Decky!`. `sudo` cannot tell, as its rules may ask for no password. An
account that may not use `sudo` keeps the temporary password, and the script says to change it with `passwd`.

#### Going back to Decky Loader

- Works without a network, and also when DeckyReloaded does not start or `app` leads nowhere: the shortcuts look for the
  script in `app`, `app-a`, `app-b` and `/home/.decky-reloaded`, where `install` leaves a copy.
- `install` saves Decky Loader's service file as `/home/.decky-reloaded/plugin_loader.service.decky`: a SteamOS update may
  empty `/etc`. An earlier version's copy in `/var/lib/decky-reloaded` is still found, and last the ones in Decky
  Loader's own folder.
- Before root is asked for, it looks whether Decky Loader can start again: its folder, `services/PluginLoader` and the
  service file. If not, it says what is missing and what to do, and asks. Without a terminal it needs `--anyway`.
- `~/homebrew-reloaded` from an earlier time never stops it: it gets the date added to its name.
- Decky Loader must answer on its port three times in a row before anything of DeckyReloaded is deleted. When it does not,
  the script says so and leaves the program where it was: `uninstall` tries again, `rollback` turns DeckyReloaded on
  again when it ran before, both without a network. `uninstall --anyway` removes DeckyReloaded all the same.
- Decky Loader installed later, over DeckyReloaded's folder, keeps that folder. `install`, or `rollback` without a network,
  turns DeckyReloaded on again.
- When the user deletes `~/homebrew`, the loader begins a new one. It is DeckyReloaded's while Decky Loader's waits in
  `~/homebrew-decky`, or while DeckyReloaded's service is there and no Decky Loader is: `install` and `uninstall` go on as usual.

#### Cut off half way

Every change is a rename or can be done again (a folder is renamed before it is deleted, so half of one never passes for
whole; the core does the same with old Pythons, and the next update removes a `.removed` that was left), and the notes that lead back (`decky-was-enabled`, the saved service
file) are written before the change and removed after it. So after a kill or a power cut at any point the same
command, run again, finishes, and `uninstall` always leads back. `tests/installer/test_switching.py` cuts `install`,
`uninstall`, `rollback` and an update off after each change, with and without a restart of the device, and compares Decky
Loader's folder with what it was: contents, owners, modes, times and links. It also lets each change fail: a loader must run
afterwards. `tests/installer/test_root.py` does it with systemd, `sudo` and a
user without a password, and kills each process in between; it changes the system, so it runs only on request.

The service of a run removes the temporary password also after its work has ended or was killed. The next run waits for that
before it sets its own.

### Going back by itself

The new version cannot be trusted to watch itself, so the old core does it from outside the service:
`systemd-run --unit=decky-reloaded-update /var/lib/decky-reloaded/app-a/drl-core --watch-update …` (or `app-b`).

Before the link changes, `previous` names the version in use, which did run, and `trial` marks the new one as not proven;
the end of the trial rewrites or removes the first and removes the second.

1. It restarts the service and asks it for `/auth/token` once a second.
2. Ten answers in a row with the same token: the version works. Each start of the loader makes a new token, so one that
   crashes and is back between two questions does not pass. The one before is kept as `previous` when it can switch back by itself
   (it has `decky-reloaded.sh`), else removed ([rescue.md](rescue.md), "Keeping the version before").
3. systemd gave up on the service, or there were no ten answers in a row within about 90 s: it stops the service, puts
   the link and the unit back, writes the version to `.update-failed` and starts the old one. An error on the way is logged, the
   start is tried all the same.
4. The panel asks `drl/failed_update` at its start. It answers with that version once, then removes the file.

A signed release is installed without asking only when the panel does not work with this Steam
([steam.md](steam.md), "When the panel does not work"); it has the same trial.

Not noticed by the watcher: a release that answers but has a broken panel, and one that does not start when the device was turned off
before the watching ended. For that one `previous` is there already, so the rescue shortcut and `rollback` switch back
offline, and safe mode counts its starts again after 10 minutes. Without `systemd-run` the service is just restarted.

`dist/decky-reloaded.sh` does the same when it updates an installed DeckyReloaded: back to the version before, and to
Decky Loader only when that one does not start either. When the version in use does not run and its `trial` was cut off, or it is
the one downloaded again, the script takes the one before as the version in use, so the new files never replace the only version
that works.

`DRL_GITHUB_TEST_URL` in the service's environment points all of this at a test server instead of GitHub.

## The rest

- `system.rs`: remote debugging on and off, `restart_webhelper`, `close_cef_socket`, with the same programs as Decky
  (`systemctl`, `killall`, `lsof`, `gdb`). Only with systemd.
- `utilities/start_ssh` and `stop_ssh` start and stop `sshd` until the next boot. In Decky both start
  remote debugging instead (CONTRACT.md, Q12), so the crash screen's button promised SSH and did not turn it on (decided
  2026-12-10). The contract test leaves these two out.
- `legacy.rs`: the old utilities with named arguments, over WebSocket and `POST /methods/<name>`.

The contract test has all of it; stand-ins for the system's programs record what the loader asks of them.
