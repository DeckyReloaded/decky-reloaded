# An update that wants more, and a plugin's own update source

Part 3 of stage 1c. Status: built.
Builds on [sources.md](sources.md) (where an update comes from) and [install-window.md](install-window.md) (looking into the file first).

## What there is today

- An update that gets root for the first time asks in a window of its own. One that declares more permissions than before says nothing about it.
- A plugin in none of the user's lists never gets an update. On the Legion Go 2 used for testing that is 3 of 19.
- `repository` in `package.json` cannot stand in for a declaration. Of 1054 DeckyHub plugins looked at on 2026-12-11, 487 have none, and 77 of the
  other 567 (14%) name another repository than the plugin comes from: the template, or the plugin it was forked from.

## An update that wants more

The core compares the new file with the installed plugin. "More" is:

| Installed | New version | More? |
|---|---|---|
| no root | root | yes, as today |
| declares `network` | declares `network`, `hardware` | yes, `hardware` |
| declares something | declares nothing any more | no: a plain line says so (decided 2026-12-12) |
| declares nothing | declares something | no: the author only started to say it |
| an update source | another one (below) | yes |

- `installed` in the answer of `drl/check_install` also gets `permissions` and `updates`. The panel compares.
- The install window marks what is new with a yellow line: `New: hardware`. A plugin that no longer declares anything gets the plain line
  `The author no longer says what it uses`, with no question.
- After "Update", the question that root has today asks about all of it: one window, the focus on "Cancel".
- "Update all": one window names the plugins that want more. Its "Skip" leaves only those out; the others are updated. For this the core
  gets `drl/confirm_install(request_id, skip)`, next to Decky's route, which stays as it is.
- The install windows always answer with `drl/confirm_install`, so the core knows that the user was asked. Plugins that confirm their
  own update use Decky's route; they are not stopped by this, as with root, but agree to nothing.
- Like the declaration itself, this is information until permissions are enforced, after the public release.

## A plugin's own update source

```json
"decky_reloaded": {
  "updates": "https://github.com/owner/name"
}
```

Optional, in `plugin.json`, for any plugin: the one part of `decky_reloaded` a Python plugin may use, so its author needs
no updater of its own (the rest of the block is for plugins with a backend in Rust, [rust-plugins.md](rust-plugins.md)).
Decky ignores it. Two kinds of address:

| Address | What the loader reads |
|---|---|
| `https://github.com/owner/name` | the newest GitHub release that is no prerelease, and its ZIP. The SHA-256 comes from GitHub |
| `https://…/plugins.json` | a list in DeckyReloaded's format (`docs/source-format.md`); only the entry with this plugin's name counts |

- Only `https`. Anything else counts as not declared and is logged.
- **Several ZIPs in one release:** the loader does not guess. Such a plugin needs a list, which names the file. Of the plugins in DeckyHub
  5% (62 of 1143) need more than ".zip" to find theirs.
- The loader reads the field from the installed file. The plugin does not have to run for that.

### How it fits with the lists

The own source is one more list, which only exists for the plugin that names it. All rules of [sources.md](sources.md) stay:

- The newest version wins. Of equal ones: the list the plugin was installed from, then its own source, then the other lists (the order the
  owner set on 2026-12-10).
- It counts as the same author's, because the installed plugin itself names it. A list cannot do that for somebody else's plugin.
- Where it is the repository a list already asks about, there is one request and one update, not two.
- The block list, the checksum and the install window hold as for every other source.
- It does not answer: the lists count alone. Only a plugin installed from it shows `… is not answering`.
- A private repository answers 404 without a login. That comes with part 7 (signing in to GitHub).

### The user's yes

Whoever controls that address can offer the next version, so the user hears of it:

- The install window has the line `Updates also from: github.com/owner/name` when that is not where the file comes from. `Information` has it too.
- The yes is written to the plugin's origin (`updates` in `drl_plugin_origins`).
- An update that names another source wants more (above). Until the yes, the old source counts.
- A plugin that changes its own file does not change the yes: an update from an address that was not agreed to is shown separately and left
  out of "Update all", like another author's.
- Plugins taken over from Decky, or copied into the folder, have no origin. Their declaration counts without a question; every update shows its
  source in the window.

## What the user sees

| Where | What |
|---|---|
| Install window, new | `Updates also from: github.com/owner/name` |
| Install window, update | plain: `The author no longer says what it uses`; yellow: `New: hardware`, `Updates will come from another place: github.com/x/y (before: github.com/a/b)` |
| The question after "Update" | `<name> wants more than before`, with the list; with root as today `<name> gets full access`, and the rest below it |
| The same for several | `2 plugins want more than before`, each with its list; `Update`, `Skip these` |
| Plugin list | nothing new: `Updates: github.com/owner/name` already exists for an update source |

## Where the code goes

| File | Change |
|---|---|
| `inspect.rs` | `updates` in the facts, checked; the same for the installed plugin |
| `installer.rs` | `permissions` and `updates` in `installed`; `updates` in the origin; `drl/confirm_install`; `drl/update_sources`: the declared and the agreed one of every plugin |
| `sources.ts` | an address to a list with one plugin; `newestUpdate` with that list at its place; what an update wants more |
| `store.tsx` | reads them for the update check and for "Reinstall" |
| `MoreModal.tsx` (was `RootModal.tsx`) | the question about everything that is more |
| `docs/source-format.md` | says that a plugin can name a list of its own |

## Not in this part

- Choosing the update source by hand.
- Prereleases and channels of a plugin: stage 2.
- Silencing a plugin's built-in update check: the plugin's own code; a backend in Rust can tell from `DRL_FEATURES` that the loader checks ([detection.md](detection.md)).
- Using `package.json` as a guess (above).

## Tests

- Every row of the first table; root and more together; several plugins, some skipped.
- The own source newer, equal, older, not answering; the same repository as a list; two ZIPs; a list that also names other plugins.
- The source changes: before the yes, after it, changed by the plugin itself, without an origin.
- The contract test stays identical.
- On the Legion: a harmless plugin with a source of its own, an update that wants more, "Update all" with one skipped.

## Decided 2026-12-11

1. An update that wants more has the separate question, as root has; the yellow line alone is easily overlooked.
2. "Skip" leaves out only the plugins that want more; the others are updated.
3. A plugin that declared permissions and no longer does also asks. *Changed 2026-12-12: while permissions are only information, it is a
   plain line without a question; otherwise an author who once declares must keep declaring.*
4. The own source counts from the start, without turning it on; the install window shows it.
