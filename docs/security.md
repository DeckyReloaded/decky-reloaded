# Security model

What DeckyReloaded protects against, and what it does not. Plugins can run as root, so this is about who can make the
loader do that.

## What runs with which rights

- `drl-core` runs as **root** (systemd service `decky-reloaded.service`). It serves `127.0.0.1:1337`, installs and
  updates plugins, manages the plugins folder and starts the Python host.
- The Python host runs as root and forks one process per plugin. A plugin with the `root` flag keeps root; every other
  plugin (Python or Rust backend) switches to the Steam user (`deck`), without root's groups.
- Plugin frontends run inside Steam's own JavaScript context, with the same rights as the DeckyReloaded panel.

## Trust boundaries

| Who | Trusted? | Why |
|---|---|---|
| The Steam user (`deck`) and **every process it runs** (games, Wine/Proton, mods, plugins without `root`) | **Yes, as root-equivalent** | The user's processes are given the local token, as in Decky Loader, and a plugin's frontend can install plugins. Their files alone are not enough: the plugins live in `/home/.decky-reloaded/plugins`, which only root can change, and the loader never reads them through `~/homebrew`. |
| Plugins with the `root` flag, their authors and their update channels | Yes | They run as root by design. Installing one is the user's decision, shown in the install window. An update that adds `root` needs the window too: a plugin cannot confirm that for itself. |
| Plugins without `root` | Partly | They run as `deck`; see the first row. |
| Other local users and system services | No | The token, and every route that takes it, is answered only to root, the loader's own user and the Steam user (the user owning the connecting socket, found by its address and port in `/proc/net/tcp`). |
| Web pages in Steam's browser | No | Replies are readable only by `https://steamloopback.host`; requests with a `Host` other than an address or `localhost` are refused (DNS rebinding). |
| Web pages in the desktop browser | No | The rescue page (`/rescue`) takes a form only from itself: exact `Host` and `Origin`, `Sec-Fetch-Site: same-origin` when sent, no CORS, a CSP without scripts, no frames ([design/rescue.md](design/rescue.md)). Files from plugins' `assets` and `data` (also as `dist/assets/…`) are sent sandboxed, so a page saved there cannot use it. The shortcut opens the page only when root listens on the port. |
| The local network | No | The server listens on `127.0.0.1`; even with `SERVER_HOST` changed, only connections from this device get the token. Exceptions the user turns on: remote debugging (forwards Steam's debugger to the network) and React DevTools (plain HTTP). Both give the network control over the device, and the panel says so. |
| GitHub (`DeckyReloaded` organisation) | For data, not code | Loader releases are verified with an Ed25519 key kept offline. `lookups.json` is fetched over HTTPS without a signature and can only change which Steam objects the panel picks. |
| Plugin sources (stores, lists, GitHub releases) | Only for what the user installs | The install window shows what a plugin asks for (root, downloads, update source) before anything is unpacked. A plugin sent over plain `http://` from another host needs a SHA-256. |

## What the loader guarantees

- Installed, the plugins' files are in `/home/.decky-reloaded/plugins` (every folder on the way root's);
  `~/homebrew/plugins` is a link to it for plugins and people, and plugins are still told `~/homebrew/plugins/<folder>`
  (`DECKY_PLUGIN_DIR`). Going back to Decky Loader puts the files in `~/homebrew/plugins` again.
- Loader updates are installed only when `SHA256SUMS` is signed with the built-in key and every file matches; the
  version inside the package must equal the release tag. Failed updates roll back.
- The installer, which runs as root, checks a release the same way. Files it writes in the user's settings are written with
  the user's rights, so a link there leads it nowhere the user could not go.
- ZIP files never create links, keep no permission bits, cannot write outside the plugin's folder and unpack to at most
  100,000 files and 4 GiB; a download has the same 4 GiB at most. Every test run feeds the install
  window and the unpacking 2,000 damaged ZIPs (`damaged_zips_are_refused_not_followed` in `inspect.rs`).
- Files served over HTTP never leave the folder named in the URL, except through a link to a file everyone may read or
  the Steam user's own. Those from a plugin's `assets` and `data`, also asked for as `dist/assets/…`, come with
  `Content-Security-Policy: sandbox`.
- The version before is kept for the rescue page only after it ran, and only one change of the program's folders runs
  at a time (a lock shared by the core's update, its watcher and the installer).
- Where updates of a plugin may come from (the origin the user agreed to) and a backup waiting for the next start are
  kept in `/var/lib/decky-reloaded`, which only root can change.
- The loader makes and hands to the user only folders in `~/homebrew` (not in `plugins`) or folders the user owns
  already; a link elsewhere is followed with the user's rights. Plugins' `settings`, `data` and `logs` are read for a
  backup or a log, replaced and deleted only in such folders too, or on a drive where
  everybody may write.
- The GitHub token is stored readable by root only and is never shown or logged.
- Backups are created readable by the user only (0600).
- No telemetry: the loader only downloads (lists, releases, plugins); it never uploads data about the device or plugins.
  One exception: when you install or update a plugin found in Decky Loader's store, that store's download counter is told
  the plugin's name and version, as Decky Loader does.

## Known limits

- Any process of the Steam user can ask the loader for the token and with it install a plugin (first row). Decky Loader
  has the same limit. Unlike Decky Loader, changing files in `~/homebrew` is not enough: `~/homebrew/plugins` is only a
  link to the real folder.
- A plugin's frontend can do anything the panel can, including installing plugins.
- A page that runs scripts from the loader's own address passes the rescue page's checks. Only the panel's files and the
  plugins' `dist` folders outside `dist/assets` are served there unsandboxed, and both come from what the user installed.
- Plugins with `root` start in `~/homebrew/services`, a folder of the user's, as in Decky Loader.
- Without an administrator password the installer sets `Decky!` for as long as it runs, as Decky Loader's does;
  programs of the user could use it meanwhile. It stays if the device loses power during the install, until the installer
  runs again, and on an account that may not use `sudo`: `passwd` changes it there.

## Reporting a vulnerability

Report it privately through GitHub's "Report a vulnerability" on the repository, not in a public issue.
