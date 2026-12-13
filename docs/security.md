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
| The Steam user (`deck`) and **every process it runs** (games, Wine/Proton, mods, plugins without `root`) | **Yes, as root-equivalent** | As in Decky Loader: the plugins live in the user's home (`~/homebrew/plugins`), and the user's processes are given the local token. DeckyReloaded does not try to keep a `deck` process from becoming root. |
| Plugins with the `root` flag, their authors and their update channels | Yes | They run as root by design. Installing one is the user's decision, shown in the install window. An update that adds `root` needs the window too: a plugin cannot confirm that for itself. |
| Plugins without `root` | Partly | They run as `deck`; see the first row. |
| Other local users and system services | No | The token, and every route that takes it, is answered only to root, the loader's own user and the Steam user (the owner of the connecting socket in `/proc/net/tcp`). |
| Web pages in Steam's browser | No | Replies are readable only by `https://steamloopback.host`; requests with a `Host` other than an address or `localhost` are refused (DNS rebinding). |
| The local network | No | The server listens on `127.0.0.1`; even with `SERVER_HOST` changed, only connections from this device get the token. Exceptions the user turns on: remote debugging (forwards Steam's debugger to the network) and React DevTools (plain HTTP). Both give the network control over the device, and the panel says so. |
| GitHub (`DeckyReloaded` organisation) | For data, not code | Loader releases are verified with an Ed25519 key kept offline. `lookups.json` and the block list are fetched over HTTPS without a signature and can only change which Steam objects the panel picks or turn plugins off. |
| Plugin sources (stores, lists, GitHub releases) | Only for what the user installs | The install window shows what a plugin asks for (root, downloads, cleanup paths, update source) before anything is unpacked. A plugin sent over plain `http://` from another host needs a SHA-256. |

## What the loader guarantees

- Loader updates are installed only when `SHA256SUMS` is signed with the built-in key and every file matches; the
  version inside the package must equal the release tag. Failed updates roll back.
- ZIP files never create links, keep no permission bits, cannot write outside the plugin's folder and unpack to at most
  100,000 files and 4 GiB.
- Files served over HTTP never leave the folder named in the URL, except through a link to a file everyone may read or
  the Steam user's own.
- Where updates of a plugin may come from (the origin the user agreed to) and a backup waiting for the next start are
  kept in `/var/lib/decky-reloaded`, which only root can change.
- The loader makes and hands to the user only folders in `~/homebrew` (not in `plugins`) or folders the user owns
  already; a link elsewhere is followed with the user's rights.
- The GitHub token is stored readable by root only and is never shown or logged.
- Backups are created readable by the user only (0600).
- Files a plugin asks to delete outside `~/homebrew` are deleted with the user's rights, only below `~/.config`,
  `~/.cache`, `~/.local/share` and `~/.local/state`.
- No telemetry: the loader only downloads (lists, releases, plugins); it never uploads data about the device or plugins.

## Known limits

- Any process of the Steam user can become root (first row): it can replace `~/homebrew/plugins`, which the loader
  trusts at its next start, or ask the loader for the token. Decky Loader has the same limits.
- A plugin's frontend can do anything the panel can, including installing plugins.
- Plugins with `root` start in `~/homebrew/services`, a folder of the user's, as in Decky Loader.

## Reporting a vulnerability

Report it privately through GitHub's "Report a vulnerability" on the repository, not in a public issue.
