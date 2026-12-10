# Installer, updates and network in the core

Step 5 of [plugin-host.md](plugin-host.md). After it the backend has no code that installs, downloads or updates.
Status: piece a is done (`net.rs`, `requests.rs`); the rest is design, not in the code yet.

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
  in the backend. That way out ends with step 7, so it has to be decided before then.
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
2. Unpack into `plugins/.drl-install-<id>/` and find the plugin by name. The folder has no `plugin.json` of its own, so
   neither the file watcher nor a start takes it for a plugin. What a crash leaves behind is removed at the next start.
3. Download `remote_binary` files into it, check their SHA-256.
4. Only now remove the old version: its backend stops with `_unload` and `_uninstall`, as in Decky.
5. Move the new one in (same file system, so a rename), set owners and modes, load it.

In Decky steps 1 to 3 partly come after 4: a wrong checksum or a lost connection during an update leaves the user
without the plugin. A failure here leaves the old version installed and running.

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

`import_plugin` is then only sent by the file watcher and `plugin_removed` is gone. The core ignores the watcher's
messages about a plugin while it installs it, so the watcher no longer has to be switched off and on. (In Decky it
stays off after a failed install, and an update loads the new version twice.)

Installing and uninstalling run in the plugin's own queue (`manager.rs`), so a reload or disable waits for them.

## Loader updates

As today (`updater.py`): both files are downloaded and checked before anything is replaced, the core and the loader
binary together, then the service restarts. Testing builds (`download_testing_version`) have no published checksum;
that stays as it is and only shows in developer mode.

## Done when

- The contract test is identical with both fronts. It gets an install from a local HTTP server, an update, an update
  with a wrong checksum (the old version keeps working) and `/fetch` with odd headers.
- The full test shows no new difference. It installs through `file://`, so the network is covered by the point above
  and on the Legion.
- Unit tests for the ZIP rules above against what Python's `zipfile` makes of the same files.
- On the Legion: install, update and uninstall from the panel (store, ZIP, URL, several at once, one with
  `remote_binary`), a disabled plugin updated, cover art through `/fetch`, a loader update to a test release.
