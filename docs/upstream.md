# Following Decky Loader

DeckyReloaded keeps every plugin that works on Decky Loader working, so changes in Decky Loader, `decky-frontend-lib`
(`@decky/ui`) and `@decky/api` are reviewed as they come.

- The watcher in `DeckyReloaded/steam-watch` (`upstream.py`, every 6 hours) opens an issue there when the default
  branch, a branch, a tag, an open pull request or an npm version changes.
- Each change is decided here: **take** (with our commit), **have** (DeckyReloaded already does it), **skip** (with the
  reason) or **watch** (an open pull request or branch to look at again when it lands). Code is taken from the
  `upstream` remote; numbers of lines in `docs/compat/CONTRACT.md` stay those of the base.
- Base: Decky Loader `main@374ac9b` (2026-12-04), `@decky/ui` 4.16.4 and 5.0.4.

## Vendored `@decky/ui`

The panel does not take `@decky/ui` from npm. It uses packed builds of the fork `DeckyReloaded/decky-frontend-lib`,
kept in `frontend/vendor/` and named in `frontend/package.json` as `file:vendor/…tgz`:

| Package | Fork branch | Upstream base | Used for |
|---|---|---|---|
| `@decky/ui` `4.16.4-drl.1` | `v4` | tag `v4.16.4` | stable Steam |
| `@decky/ui-esm` `5.0.4-drl.2` (package `@decky/ui`) | `main` | tag `v5.0.4` | beta Steam (ES modules) |

The fork changes only how the library survives a Steam update; exported names and types stay those of upstream:
lookups that ran at import time and threw on a missing Steam module give `undefined` with a console warning, and on
5.x the class tables fall back to the newest one when `CLSTAMP` is missing or older, and are repaired at runtime from
Steam's live class modules (`src/utils/classData/runtime.ts`). A hash is replaced only when it is in neither a live
class module nor the live style sheets, and only from a module that has most of the table's names; a hash that exists
live is never overwritten.

Rebuild after a change in the fork: raise the `-drl.N` suffix in the fork's `package.json`, then (`pnpm` 10, in
`decky-frontend-lib/`):

```sh
git checkout v4            # or main
npx -y pnpm@10 install --frozen-lockfile
npx -y pnpm@10 test        # jest, includes an import with no Steam modules
npx -y pnpm@10 run build
npx -y pnpm@10 pack --pack-destination ../decky-reloaded/frontend/vendor
```

Then remove the old tarball from `frontend/vendor/`, change the file name in `frontend/package.json` and run
`npx -y pnpm@10 install` in `frontend/` to refresh the lockfile. Each tarball keeps the library's `LICENSE`
(LGPL-2.1); `NOTICE` names the fork as its source.

To take an upstream fix: `git fetch upstream --tags` in the fork, then merge or cherry-pick the upstream commit into
`main` (5.x) or `v4` (4.16.x). For a new upstream version, rebase the fork's commits onto the new tag (for 5.x also
run `scripts/genClassMap.js`, which writes the same loader), set the version to `<upstream>-drl.1`, rebuild as above
and record the decision in the table below.

## Reviewed

| Date | Upstream | Decision | Why / ours |
|---|---|---|---|
| 2026-12-11 | `main` up to `374ac9b`, `decky-frontend-lib` `v5.0.4` | have | the base |
| 2026-12-14 | `decky-frontend-lib` `v4.16.5` (`appStore.m_mapApps` type only) | skip | types only; `v4` stays on `v4.16.4` |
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
