# Following Decky Loader

DeckyReloaded keeps every plugin that works on Decky Loader working, so changes in Decky Loader, `decky-frontend-lib`
(`@decky/ui`) and `@decky/api` are reviewed as they come.

- The watcher in `DeckyReloaded/steam-watch` (`upstream.py`, every 6 hours) opens an issue there when the default
  branch, a branch, a tag, an open pull request or an npm version changes.
- Each change is decided here: **take** (with our commit), **have** (DeckyReloaded already does it), **skip** (with the
  reason) or **watch** (an open pull request or branch to look at again when it lands). Code is taken from the
  `upstream` remote; numbers of lines in `docs/compat/CONTRACT.md` stay those of the base.
- Base: Decky Loader `main@374ac9b` (2026-12-04), `@decky/ui` 4.16.x and 5.0.4.

## Reviewed

| Date | Upstream | Decision | Why / ours |
|---|---|---|---|
| 2026-12-11 | `main` up to `374ac9b`, `decky-frontend-lib` `v5.0.4` | have | the base |
| 2026-12-11 | `@decky/api` 1.2.0 (API version 3: `tabsHook`) | have | the loader gives version 3 and `tabsHook` since the base; plugins built with 1.2.0 work |
| 2026-12-11 | decky-loader#1016 SHA-256 of GitHub release files | have | sources take the SHA-256 GitHub publishes (`docs/design/plugin-updates.md`) |
| 2026-12-11 | decky-loader#987 stage plugin updates before replacing | have | the installer unpacks and checks first, the old version stays until the new one works |
| 2026-12-11 | decky-loader#986 installs wait for the download counter | have | the counter is sent in the background, nothing waits for it |
| 2026-12-11 | decky-loader#1003 check the plugin name in a local ZIP | watch | to check against our ZIP install before it lands |
| 2026-12-11 | decky-loader#1013 repeated custom store warnings | watch | our sources page differs; check when it lands |
| 2026-12-11 | decky-loader#977 freeze on manual install, #972 stall when a plugin's socket closes | watch | our core and host are other code; look for the same case in tests when they land |
| 2026-12-11 | decky-loader#951, #952 file picker with a blank start path | watch | the picker is in the core (`filepicker.rs`); test a blank path when they land |
| 2026-12-11 | decky-loader#955 systemd: wait for the GUI, kill leftovers | watch | our unit is our own; compare when it lands |
| 2026-12-11 | decky-loader#897 use the system proxy | watch | the core does not read proxy settings either; only if someone needs it |
| 2026-12-11 | decky-loader#1012 translations from Weblate | watch | texts of our own pages differ; take the ones for shared texts when it lands |
| 2026-12-11 | decky-loader#900, #889, #739, #703, #680 (live reload off, plugin test reports, uninstall in the store, announcements, localized store) | watch | features, not fixes; to decide if they land |
| 2026-12-11 | decky-frontend-lib#132, #122 (doc comments, patcher types) | watch | types only |
