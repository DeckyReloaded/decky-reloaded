# Deleting a plugin's data, and plugins that do not work

Part 4 of stage 1c. Status: built.
Builds on [installer.md](installer.md) ("Uninstalling"), [plugin-host.md](plugin-host.md) (crashed backends) and
[install-window.md](install-window.md) ("Information").

## What there is today

- Uninstalling keeps the plugin's folders in `settings`, `data` and `logs`, as Decky does, and says nothing about it. On the Legion Go 2 used for
  testing three plugins hold 187, 96 and 82 MB there; the settings are at most 11 KB each.
- The core can already delete them: `utilities/uninstall_plugin(name, remove_data)`. Nothing sets the second argument.
- Of 1237 downloaded plugins (2026-12-11), 785 name their settings or data folder in their code. About 99 delete something in their own
  `_uninstall`; the others leave everything.
- A plugin whose panel cannot be loaded has a warning icon in the Quick Access menu, a notification at that moment and the error in its
  place. The plugin list in the settings says nothing: it looks like every other plugin.
- A backend that crashed is already in the plugin list ("stopped after 4 crashes").

## Deleting the data

The uninstall window has a switch, off by default:

    Uninstall DeckyReshade?
    [ ] Also delete its settings, data and logs (187 MB)
        Off: they are kept for when you install it again.

- The size comes from the core when the window opens: `drl/plugin_data(name)` adds up the three folders, without following links. "Uninstall"
  does not wait for it; the switch appears with it, and without the switch the data is kept.
- A plugin with nothing in these folders has no switch.
- What stays in any case is said only with the switch on: `Files the plugin saved elsewhere stay.` The loader knows only those the
  plugin names in `decky_reloaded.cleanup` of its `plugin.json` (only a plugin with a backend in Rust): they count in the size, the switch says `It also deletes ~/.config/x.`,
  and they go with the data. MoonDeck, for example, keeps its settings in a folder of its own.
- Such a file is only taken in `~/.config`, `~/.cache`, `~/.local/share` or `~/.local/state`, at least one folder below, written as
  `~/…` without `.`, `..`, patterns or empty parts, and never in Steam's `~/.local/share/Steam`; anything else is left out with a line in the log. Game files and `/etc` are the
  plugin's own `_uninstall`. The core deletes them with the user's rights (`setpriv … rm -rf --one-file-system`), so a link on the way
  cannot make root delete what the user could not.
- They are outside the folders that switch between the loaders, so Decky Loader's copy of the same plugin, parked in `~/homebrew-decky`,
  uses them too. While such a copy is there, they are neither counted nor deleted, and the switch says `~/.config/x stays: Decky Loader
  has this plugin too and uses it.` (`in_decky` in `drl/plugin_info`).
- Order in the core, as built: stop the plugin with `_unload` and `_uninstall`, end its programs, remove its folder, then the three
  folders. A link is removed, never what it points to.
- When something cannot be deleted, the user hears of it: with the second argument the route answers with an error, and the panel shows a
  notification. Without it the route answers as in Decky. The notification names what is left, short (`data/X` in `~/homebrew`), in
  the panel's language; the core's English reason goes to the log.
- An update never asks and never deletes.
- "Uninstall" on the crash screen has no switch and keeps the data. That screen is part 6.

## Plugins that do not work

Only what the loader saw itself, no guessing and no list of broken plugins:

| What happened | When it is known | Line in the plugin list | Goes away |
|---|---|---|---|
| the panel's file does not load or throws while loading | at every start | `Does not work: its panel cannot be loaded` | when it loads: after an update, a reload or a restart |
| the panel loads and throws when it is opened | when the user opens it | `Its panel showed an error` | when it opens without one, or is loaded again |
| the backend crashed four times | as today | `Stopped after 4 crashes` | as today |

- The line is yellow with a warning sign, like the other warnings there.
- "Information" shows the line too and below it the error itself (at most 500 characters), so the user can send it to the author.
- When there is an update, the list already has its button. The line does not promise that an update helps.
- The loader does not turn such a plugin off: its backend may still do its work, and the user decides. Until now opening a panel that
  throws turned the plugin off after one retry, because the panel was the only plugin UI without a boundary of its own.
- The state lives in the panel's memory, so nothing is stored and nothing can become stale after a Steam update.
- A plugin that loads and then does the wrong thing (TabMaster, PlayTime in [full-compat-test.md](full-compat-test.md)) is not recognised.
- Why it does not work (this Steam or the plugin) is not known, so the text does not say it.

### In the panel itself

Steam's crash screen is made for the whole screen and is cut off in the Quick Access menu. In place of a plugin's panel that failed there is
a short text with "Try again" (draws the panel from the start) and "Turn the plugin off". The full crash screen is part 6.

## Where the code goes

| File | Change |
|---|---|
| `installer.rs` | `drl/plugin_data`; an error when the data could not be deleted |
| `PluginUninstallModal.tsx` | the switch and the size |
| `plugin-loader.tsx`, `DeckyState.tsx` | keep the error of a panel that did not load; the argument of `setUpdates` and the plugin objects stay as they are |
| `PanelCrashed.tsx` (new) | what is shown in place of a panel that failed |
| `PluginView.tsx`, `PluginBoundary.tsx`, `errorboundary-hook.tsx` | the opened panel has a boundary like all other plugin UI, which reports what it threw |
| `PluginListLabel.tsx`, `PluginInfoModal.tsx` | the line; the error |

## Not in this part

- Finding and deleting the data of plugins that were uninstalled earlier. There is none on the Legion.
- How much the loader takes altogether: part 5.

## Tests

- Core: sizes with a link and a missing folder; deletion with and without the argument; a folder that cannot be deleted; an update
  keeps everything.
- The contract test stays identical: the route without the second argument is unchanged.
- On the Legion, with a harmless plugin: with and without the switch; a panel that throws while loading, one that throws when opened, and
  an update that repairs it.

## Decided 2026-12-11

1. The size of the data is next to the switch, which is off by default.
2. `Does not work: its panel cannot be loaded`: only what is known for sure.
3. A panel that throws when it is opened is marked too, in milder words.
4. "Information" shows the error itself.
