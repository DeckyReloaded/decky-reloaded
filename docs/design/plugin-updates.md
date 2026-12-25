# An update that wants more, and a plugin's own update source

Builds on [sources.md](sources.md) (where an update comes from) and [install-window.md](install-window.md) (looking into the file first).

## An update that wants more

The core compares the new file with the installed plugin. "More" is:

- root, when the installed version does not have it;
- another source of updates (below) than the one the user agreed to.

What follows from it:

- The install window marks another source of updates with a yellow line.
- After "Update" one window asks about all of it, with the focus on "Cancel". A yellow line alone is easily overlooked.
- "Update all": one window names the plugins that want more. Its "Skip" leaves only those out; the others are updated
  (`drl/confirm_install(request_id, skip)`, next to Decky's route, which stays as it is).
- The install windows always answer with `drl/confirm_install`, so the core knows that the user was asked. Plugins that confirm their
  own update use Decky's route: that agrees to no other source, and an update that adds root is refused there.

## A plugin's own update source

```json
"decky_reloaded": {
  "updates": "https://github.com/owner/name"
}
```

Optional, in `plugin.json`, for any plugin: the one part of `decky_reloaded` a Python plugin may use, so its author needs
no updater of its own (`repository` in `package.json` cannot stand in for it: of 1054 DeckyHub plugins looked at on 2026-12-11,
487 have none and 77 name another repository than the plugin comes from).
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

- The newest version wins. Of equal ones: the list the plugin was installed from, then its own source, then the other lists
  (decided 2026-12-10).
- It counts as the same author's, because the installed plugin itself names it. A list cannot do that for somebody else's plugin.
- Where it is the repository a list already asks about, there is one request and one update, not two.
- The block list, the checksum and the install window hold as for every other source.
- It does not answer: the lists count alone. Only a plugin installed from it shows `… is not answering`.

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
| Install window, update | yellow: `Updates will come from another place: github.com/x/y (before: github.com/a/b)` |
| The question after "Update" | `<name> wants more than before`, with the list; with root `<name> gets full access`, and the rest below it |
| The same for several | `2 plugins want more than before`, each with its list; `Update`, `Skip these` |
| Plugin list | nothing new: `Updates: github.com/owner/name` already exists for an update source |

## What it does not do

- Choosing the update source by hand.
- Prereleases and channels of a plugin.
- Silencing a plugin's built-in update check: the plugin's own code; a backend in Rust can tell from `DRL_VERSION` that the
  loader checks ([detection.md](detection.md)).
- Using `package.json` as a guess (above).
