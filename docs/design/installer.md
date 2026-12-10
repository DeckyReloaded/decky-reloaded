# Installer, updates and network in the core

Step 5 of [plugin-host.md](plugin-host.md).
Status: pieces a (`net.rs`, `requests.rs`), b (`installer.rs`), c (`updater.rs`) and d
(`system.rs`, `legacy.rs`) are done.

The backend keeps its installer (`browser.py`) as the way out for a CPU without the HTTPS client's instructions and
for addresses the core does not support (below). It behaves as in Decky. It goes with step 7.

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
  AMD Zen) and `aes sha2 pmull neon` on arm64. The core checks this at start; on an older CPU the network routes stay
  in the backend. That way out ends with step 7; from then on such CPUs are not supported (owner's decision, 2026-12-10)
  and the installer and the updater refuse them before changing anything.
- Tried 2026-12-10: GitHub (API, raw, release files), both plugin stores and their CDN, nightly.link, Steam,
  HowLongToBeat and SteamGridDB answer; expired, self-signed and wrong-host certificates are refused.
- A new connection per request, redirects followed (at most 10), cookies kept only between the redirects of one request:
  as aiohttp does here. Addresses are normalized like its `yarl`.

`/fetch` stays a proxy without changes to the body: headers as in CONTRACT.md §3.5, the reply is streamed and not
decompressed. Its `auth` token is the backend's until step 6; the backend sends it in its `hello`.
`utilities/http_request` is answered by the core for `headers`, a text as `data`, and `json`.

Still the backend's, to be solved before step 7: other aiohttp options (`params`, forms), `zstd` or `br` asked for by a
plugin, addresses with a password, an IPv6 address or a non-ASCII name, and `.local` names, which need the system's
resolver (mDNS) that a static binary does not have.

The contract test covers both routes with a local server that answers with what it got (`tests/compat/network.py`,
recorded on unmodified Decky). Three differences do not count: Decky also offers `zstd` to servers, writes JSON bodies
with spaces, and lists more headers as readable on its own error page.

## Installing

Events, progress numbers and the order of steps are Decky's (CONTRACT.md §1.5). What differs is when the old version
goes away:

1. Download or read the ZIP, check its SHA-256.
2. Unpack into `plugins/.drl-install-<n>/new` and find the plugin by name. The folder has no `plugin.json` of its own,
   so neither the file watcher nor a start takes it for a plugin.
3. Download `remote_binary` files into it, check their SHA-256 (progress 78, so the panel says what takes long), then set
   modes and owners.
4. Only now stop the old version: its backend runs `_unload` and `_uninstall`, as in Decky.
5. Swap the folders by renaming (same file system): the old one goes to `.drl-install-<n>/old`, and back if the new one
   cannot be moved in. Load the new one.

What a crash leaves behind is cleaned up at the next start, before the plugins are listed: an old version whose
replacement never arrived is put back.

In Decky steps 1 to 3 partly come after 4: a wrong checksum or a lost connection during an update leaves the user
without the plugin. A failure here leaves the old version installed and running.

**Failures are answered.** In Decky a failed install only shows in the log and the window just closes. Here
`confirm_plugin_install` fails with `InstallError` and `<name>: <reason>` (one line per plugin that failed; the others
are installed), and the panel shows it in a notification. A wrong ZIP is told apart: not a ZIP or damaged, no plugin
in it, packed without a folder or one folder too deep, more than one plugin, the source code instead of the release.
The reasons are in English. They come after the user's yes: checking the file before the question is for stage 1c.

**The store's install counter** only hears of plugins found in Decky's store (`source` is its address; owner's decision,
2026-12-10). Decky reports every install from a URL, to the store chosen in the settings. Sent without
`X-Decky-Version`: the store answers 426 to DeckyReloaded's 0.x.

ZIP files, from the 1138 plugins of the full test: only "stored" and "deflate" are used; 37 have more than one folder at
the top; some have names with a backslash, some have symbolic links. All as Python's `zipfile` does it: every top
folder is unpacked, a backslash is part of the name, a link becomes a small text file, `..` and absolute paths are
made harmless.

### Settings of a plugin

- **Update:** the plugin keeps its place in `pluginOrder` and stays hidden, frozen or disabled if it was (owner's
  decision, 2026-12-10; Decky loses all four). A disabled plugin is updated and not started.
- **Uninstall:** all four are removed, as in Decky.

### Uninstalling

`utilities/uninstall_plugin(name, remove_data = false)`. The second argument is new:

- always: the plugin's processes, its folder, its entries in `loader.json`, and its folders in `settings`, `data` and
  `logs` when they are empty;
- with `remove_data`: these three folders with their content.

Files a plugin wrote elsewhere are only known to the plugin (`_uninstall`). The question in the uninstall window comes
with the new panel (stage 1c); until then the argument is never set and nothing the user could miss is deleted.

### Where a plugin came from

`loader.json`, key `drl_plugin_origins`: `{name: {"artifact", "source", "version", "time"}}`, written after an install.
`source` is the list the panel found the plugin in, a new optional sixth argument of `install_plugin` and a field of
the requests in `install_plugins`; null for a ZIP or URL. Nothing reads it yet: one source of updates per plugin
(stage 1c) needs it. Plugins installed earlier have no entry.

## Channel

Added to protocol version 3:

| direction | type | fields | effect |
|---|---|---|---|
| backend → core | `hello` | `token` | the token of `X-Decky-Auth` and `/fetch` |
| core → backend | `remove_plugin` | `id`, `name` | stops the plugin with its `_uninstall` and forgets it |

`import_plugin` then only comes from the file watcher, unless the backend's installer is in use, which also sends
`plugin_removed`. The watcher stays on during an install: the new version is complete when it appears, and only plugins
with the `debug` flag are reloaded for a change. (Decky switches it off; it stays off after a failed install, and an
update loads the new version twice.)

Installing and uninstalling run in the plugin's own queue (`manager.rs`), so a reload or disable waits for them.

## Loader updates

In `updater.rs`. Routes, answers and events stay those of `updater.py`, which remains for a CPU without the HTTPS client
until step 7. What is different:

| `updater.py` | In the core |
|---|---|
| The core is replaced before the loader is downloaded and checked: a lost connection in between leaves a new core with an old loader | core, loader and unit are all downloaded and checked first, then replaced by renaming, one right after the other |
| The old files are gone | they stay as `.prev` until the next update. A version that does not start is replaced by the old one, and a notification says so (owner's decision, 2026-12-10; below) |
| `.loader.version` is written before the new loader is in place | written last |
| The unit comes from the branch (`main`), so it can be newer than the release | from the release's tag |
| A testing build replaces only `PluginLoader`, the core stays old | both come from the same build, or nothing is replaced |
| A failed update is not in the log | logged, and answered with an error as now |

Unchanged: the check every 6 hours (first after 30 s, off with `updateAutoCheck`), the release branches, the SELinux
label, `KEEP_SYSTEMD_SERVICE`, mode 755, the restart without waiting for it. Testing builds have no published checksum;
that stays as it is and only shows in developer mode.

### Going back by itself

The new version cannot be trusted to watch itself, so the old core does it from outside the service:
`systemd-run --unit=decky-reloaded-update /var/lib/decky-reloaded/drl-core.prev --watch-update …`.

1. It restarts the service and asks it for `/auth/token` once a second.
2. Ten answers in a row: the version works.
3. systemd gave up on the service, or there were no ten answers in a row within about 90 s: it stops the service, puts
   core, loader, unit and `.loader.version` back, writes the version to `.update-failed` and starts the old one.
4. The panel asks `drl/failed_update` at its start. It answers with that version once, then removes the file.

Not noticed: a release that answers but has a broken panel, and one that does not start because the device was turned off
before the watching ended. Without `systemd-run` the service is just restarted.

`dist/decky-reloaded.sh` does the same when it updates an installed DeckyReloaded: back to the version before, and to
Decky Loader only when that one does not start either.

`DRL_GITHUB_TEST_URL` in the service's environment points all of this at a test server instead of GitHub.

## The rest

- `system.rs`: remote debugging on and off, `restart_webhelper`, `close_cef_socket`, with the same programs as Decky
  (`systemctl`, `killall`, `lsof`, `gdb`). Without systemd they stay in the backend, which also knows OpenRC.
- `utilities/start_ssh` and `stop_ssh` start and stop `sshd` until the next boot, also in the backend. In Decky both start
  remote debugging instead (CONTRACT.md, Q12), so the crash screen's button promised SSH and did not turn it on (owner's
  decision, 2026-12-10). The contract test leaves these two out.
- `legacy.rs`: the old utilities with named arguments, over WebSocket and `POST /methods/<name>`. Those that run code in
  a tab, and calls Python refuses, go to the backend until step 6.
- Still in the backend: turning remote debugging on or off at the start (`cef_forward`), with the rest of the start in
  step 7.

The contract test has all of it; stand-ins for the system's programs record what the loader asks of them.

## Done when

- The contract test is identical with both fronts. It gets an install from a local HTTP server and `/fetch` with odd
  headers. Updates of the loader need a systemd and are in `crates/drl-core/tests/updates.rs` instead: a new version, one
  that does not start, wrong checksums, a testing build.
- The full test shows no new difference. It installs through `file://`, so the network is covered by the point above
  and on the Legion.
- Unit tests for the ZIP rules above against what Python's `zipfile` makes of the same files.
- On the Legion: install, update and uninstall from the panel (store, ZIP, URL, several at once, one with
  `remote_binary`), a disabled plugin updated, cover art through `/fetch`, a loader update to a test release.
