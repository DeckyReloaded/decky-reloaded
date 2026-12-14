# Installer, updates and network in the core

Step 5 of [plugin-host.md](plugin-host.md).
Status: pieces a (`net.rs`, `requests.rs`), b (`installer.rs`), c (`updater.rs`) and d
(`system.rs`, `legacy.rs`) are done.

## What moves

In this order, each piece its own commit with the contract test identical to Decky:

| Piece | Routes | Needs |
|---|---|---|
| a. network | `/fetch`, `utilities/http_request` | HTTPS client |
| b. installer | `utilities/install_plugin`, `install_plugins`, `confirm_plugin_install`, `cancel_plugin_install`, `uninstall_plugin` | a, ZIP, owners and modes |
| c. loader updates | `updater/*` | a |
| d. the rest | remote debugging and `sshd` units, `restart_webhelper`, `close_cef_socket`, `_call_legacy_utility`, `POST /methods/*` | a |

Step 6: everything that needs CDP (`execute_in_tab`, CSS, `get_tab_id`, React DevTools), auth, the frontend's files.
The plugin lists stay where they are read today, in the panel (`frontend/src/sources/`).

## HTTPS client

`hyper` (already used) over `rustls` with the `graviola` crypto provider and the Mozilla roots (`webpki-roots`), like
aiohttp with `certifi` today.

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

`/fetch` stays a proxy without changes to the body: headers as in CONTRACT.md §3.5, the reply is streamed and not
decompressed. Its `auth` token is the one the host sends in its `hello`.
`utilities/http_request` knows the options of aiohttp listed in [python-host.md](python-host.md), "What moved to
the core", and refuses the rest.

The contract test covers both routes with a local server that answers with what it got (`tests/compat/network.py`,
recorded on unmodified Decky). Three differences do not count: Decky also offers `zstd` to servers, writes JSON bodies
with spaces, and lists more headers as readable on its own error page.

## Installing

Events, progress numbers and the order of steps are Decky's (CONTRACT.md §1.5). What differs is when the old version
goes away:

1. Download the ZIP straight into `plugins/.drl-install-<n>/plugin.zip`, or copy the file there, counting its SHA-256 on
   the way, and check it. The ZIP is never in memory whole; unpacking reads it from there too. A file the install window
   looked into is taken from the window's own stage.
2. Unpack into `plugins/.drl-install-<n>/new` and find the plugin by name. The folder has no `plugin.json` of its own,
   so neither the file watcher nor a start takes it for a plugin.
3. Download `remote_binary` files into it, check their SHA-256 (progress 78, so the panel says what takes long), then set
   modes and owners.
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
`X-Decky-Version`: the store answers 426 to DeckyReloaded's 0.x.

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
a file the `artifact` too; without an entry before, a file writes none. The user's own file or address has the version `dev`.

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
| A testing build replaces only `PluginLoader`, the core stays old | everything comes from the same build, or nothing is replaced |
| A failed update is not in the log | logged, and answered with an error as now |

Unchanged: the check every 6 hours (first after 30 s, off with `updateAutoCheck`), the SELinux label, `KEEP_SYSTEMD_SERVICE`,
mode 755, the restart without waiting for it.

Channels (decided 2026-12-11): the setting `branch` is 0 Stable or 1 Beta (Decky's Prerelease: releases marked as
such or with `-rc` or `-pre` in the tag). Versions are `1.0.0` and `1.0.0-rc.N` (the release workflow takes no other
form); the loader reports the tag as its version. In a channel the core and the installer take the highest version, not
the last published, so a fix for an older version released after a newer beta never takes beta users back. Decky's 2, testing builds of pull requests, is not offered before the public start: the
panel has no testing page, and the core turns 2 into 0 at the next check. Its routes stay, as the contract has them. After
a switch from Beta to Stable the newest stable release can be older than the installed beta: the answer says `older`, the
settings offer to go back to it, and the banner, the notification and the crash screen do not call it an update.

### Signed releases

A release has `SHA256SUMS` (every file of the release, as `sha256sum` writes it) and `SHA256SUMS.sig`, a raw Ed25519
signature of that file. The private key is mine, kept offline and never in CI; its public half is
`dist/release-key.pem`, built into the core (`signature.rs`) and written into `decky-reloaded.sh` (a test checks they
are the same). The Release workflow only makes a draft with `SHA256SUMS`; `scripts/sign-release.sh` checks that it lists
exactly the release's files with GitHub's checksums, signs it, uploads the signature and publishes the release.

The core's updater and the installer refuse a release without the signature or with another key, and then take each
file's checksum from the signed `SHA256SUMS` only. Builds of pull requests cannot be signed, so a release build of the
core refuses them (tests still install them). A local `--file` install is the user's own choice and is not checked. Not
covered: the first installer script, fetched with `curl` from GitHub, and the key: a new key needs a new installer. A
newer installer that an older one takes in its place is checked like any file of a release (below).

`SHA256SUMS` names no version, so an old signed build could be offered under a newer tag. Both check after unpacking that
the version the build was packed as (`backend/decky_loader-<version>.dist-info/METADATA`, written by `scripts/pack.sh`)
is the release's tag, and refuse it otherwise. The core skips this only for builds of pull requests (`PR-<n>`).

A release holds `LICENSE`, `NOTICE` and `THIRD-PARTY.txt` (every crate and panel package built in, with its license
text; `scripts/third-party.py` writes it, `check-rust.sh` fails when it is out of date). The Python archive keeps CPython's
and its packages' own license files.

### Update test

`scripts/update-test.sh` (CI: `update-test.yml`, on a runner thrown away afterwards) installs an older version with its
own installer and lets its own updater take a newer one from a stand-in for GitHub (`DRL_GITHUB_TEST_URL`), through the
panel's routes: it must see the release, check its signature, replace itself, and the new version must answer and stay.
Real releases are signed only with my offline key, so the old version is built from its own commit with a
test key in `dist/release-key.pem`; everything else is that version's code. Two cases: from `v1.0.0-rc.1` (from when it
is released) to this commit, and from this commit as `1.0.0-rc.1` to the same commit as `1.0.0` (a stable release is the
last beta with another number).

### The installer script

Besides `install`, `uninstall` and `status`, `dist/decky-reloaded.sh` has (tests: `tests/installer`):

- It is downloaded and then run (`bash decky-reloaded.sh install`), not piped into `sudo bash`: it asks for sudo itself,
  which is what lets it offer the temporary password, and it needs its own file for that.
- The stable channel takes no release whose tag is a candidate (`-rc.N`, `-preN`), even one not marked as a prerelease;
  the Release workflow refuses both mix-ups. Without `--version`, when the newest of the channel is older than the
  installed version (a beta, then stable), it says it goes back and asks first. While there is no stable release at all,
  `install` takes the newest beta and says that it is a test version.
- The first copy of Decky Loader's `~/homebrew` leaves out `branch` from `settings/loader.json`: Decky's channel is about
  Decky's releases, so the core picks the channel from the version it runs (a beta: Beta), as it does without Decky.
- `~/homebrew` as a mount point is refused before anything stops: it cannot be moved aside for Decky Loader. Ctrl+C or a
  closed window while `~/homebrew` is copied brings Decky Loader back as it was.
- A `GITHUB_TOKEN` goes to `curl` on stdin, not among its arguments. It says which of these stopped it: no network,
  GitHub's limit on requests without a login (403 with `x-ratelimit-remaining: 0`, or 429; with the time from
  `x-ratelimit-reset`), or another HTTP error.
- Without a terminal (piped, or run by another program) it never goes back to an older version by itself: going back
  needs `--version TAG`.
- The Release workflow writes the release's tag into the published copy (`INSTALLER_RELEASE`). Before `install`,
  `uninstall` or `menu` changes anything, that copy looks for the release the command would use (the same channel
  rules; `--beta` counts). When that release is newer and has a `decky-reloaded.sh` in its signed `SHA256SUMS`, it is
  downloaded, checked, and run in place of this copy with the same arguments, with `DRL_INSTALLER_UPDATED=1` so it does
  not look again. With `--version` or `--file`, offline, or when anything about it fails, this copy goes on. A copy from
  the repository (no tag) never does this. So a link to the installer of an older release keeps working.

- `install --version TAG`: that release, also an older one to go back to by hand; its signature is checked as for the
  newest. The channel setting is not changed.
- `report`: the panel's report for when the panel or the loader does not start ([report.md](report.md)), without sudo; also
  in the menu of the desktop launcher.
- `uninstall` first lists the plugins that Decky Loader's parked folder does not have, or has in an older version (by
  name from `plugin.json`, version from `package.json`, `sort -V`). They stay in `~/homebrew-reloaded`; Decky Loader's
  folder is not changed. The plugin files are read as the user, never as root.
- `rollback`: switches to the version kept before, offline; `rescue`: what the shortcut "DeckyReloaded – rescue" runs.
  `install` writes that shortcut, `uninstall` removes it. All in [rescue.md](rescue.md).
- `install`, `rollback` and `uninstall` hold the lock `/var/lib/decky-reloaded/.slots.lock`, which the core's update
  and its watcher hold too, and refuse while the watcher runs ([rescue.md](rescue.md), "One change of the slots at a
  time").

### Going back by itself

The new version cannot be trusted to watch itself, so the old core does it from outside the service:
`systemd-run --unit=decky-reloaded-update /var/lib/decky-reloaded/app-a/drl-core --watch-update …` (or `app-b`).

1. It restarts the service and asks it for `/auth/token` once a second.
2. Ten answers in a row: the version works. The one before is kept as `previous` when it can switch back by itself
   (it has `decky-reloaded.sh`), else removed ([rescue.md](rescue.md), "Keeping the version before").
3. systemd gave up on the service, or there were no ten answers in a row within about 90 s: it stops the service, puts
   the link and the unit back, writes the version to `.update-failed` and starts the old one. An error on the way is logged, the
   start is tried all the same.
4. The panel asks `drl/failed_update` at its start. It answers with that version once, then removes the file.

Not noticed: a release that answers but has a broken panel, and one that does not start because the device was turned off
before the watching ended. Safe mode counts that one's starts again after 10 minutes. Without `systemd-run` the service is just restarted.

`dist/decky-reloaded.sh` does the same when it updates an installed DeckyReloaded: back to the version before, and to
Decky Loader only when that one does not start either.

`DRL_GITHUB_TEST_URL` in the service's environment points all of this at a test server instead of GitHub.

## The rest

- `system.rs`: remote debugging on and off, `restart_webhelper`, `close_cef_socket`, with the same programs as Decky
  (`systemctl`, `killall`, `lsof`, `gdb`). Only with systemd.
- `utilities/start_ssh` and `stop_ssh` start and stop `sshd` until the next boot. In Decky both start
  remote debugging instead (CONTRACT.md, Q12), so the crash screen's button promised SSH and did not turn it on (decided
  2026-12-10). The contract test leaves these two out.
- `legacy.rs`: the old utilities with named arguments, over WebSocket and `POST /methods/<name>`.

The contract test has all of it; stand-ins for the system's programs record what the loader asks of them.

## Done when

- The contract test is identical. It gets an install from a local HTTP server and `/fetch` with odd
  headers. Updates of the loader need a systemd and are in `crates/drl-core/tests/updates.rs` instead: a new version, one
  that does not start, wrong checksums, a testing build.
- The full test shows no new difference. It installs through `file://`, so the network is covered by the point above
  and on the Legion.
- Unit tests for the ZIP rules above against what Python's `zipfile` makes of the same files.
- On the Legion: install, update and uninstall from the panel (store, ZIP, URL, several at once, one with
  `remote_binary`), a disabled plugin updated, cover art through `/fetch`, a loader update to a test release.
