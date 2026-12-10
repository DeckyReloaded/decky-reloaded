# Installer, updates and network in the core

Step 5 of [plugin-host.md](plugin-host.md).
Status: pieces a (`net.rs`, `requests.rs`) and b (`installer.rs`) are done; c and d are design, not in the code yet.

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

Design, not in the code yet. Routes, answers and events stay those of `updater.py`; what the code of today does wrong:

| Today | In the core |
|---|---|
| The core is replaced before the loader is downloaded and checked: a lost connection in between leaves a new core with an old loader | core, loader and unit are all downloaded and checked first, then replaced by renaming, one right after the other |
| The old files are gone | they stay as `.prev` until the next update. When the new version fails to start several times in a row, the old one is put back and a notification says so (owner's decision, 2026-12-10) |
| `.loader.version` is written before the new loader is in place | written last |
| The unit comes from the branch (`main`), so it can be newer than the release | from the release's tag |
| A testing build replaces only `PluginLoader`, the core stays old | both come from the same build, or nothing is replaced |
| A failed update is not in the log | logged, and answered with an error as now |

Unchanged: the check every 6 hours (first after 30 s, off with `updateAutoCheck`), the release branches, the SELinux
label, `KEEP_SYSTEMD_SERVICE`, mode 755, the restart without waiting for it. Testing builds have no published checksum;
that stays as it is and only shows in developer mode.

## Done when

- The contract test is identical with both fronts. It gets an install from a local HTTP server, an update, an update
  with a wrong checksum (the old version keeps working) and `/fetch` with odd headers.
- The full test shows no new difference. It installs through `file://`, so the network is covered by the point above
  and on the Legion.
- Unit tests for the ZIP rules above against what Python's `zipfile` makes of the same files.
- On the Legion: install, update and uninstall from the panel (store, ZIP, URL, several at once, one with
  `remote_binary`), a disabled plugin updated, cover art through `/fetch`, a loader update to a test release.
