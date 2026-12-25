# Deleting a plugin's data, and plugins that do not work

Builds on [installer.md](installer.md) ("Uninstalling"), [plugin-host.md](plugin-host.md) (crashed backends) and
[install-window.md](install-window.md) ("Information").

Decky keeps a plugin's folders in `settings`, `data` and `logs` when it is uninstalled and says nothing about it. On a Legion Go 2
three plugins held 187, 96 and 82 MB there. Of 1237 downloaded plugins (2026-12-11) about 99 delete something in their own
`_uninstall`; the others leave everything.

## Deleting the data

The uninstall window has a switch, off by default:

    Uninstall DeckyReshade?
    [ ] Also delete its settings, data and logs (187 MB)
        Off: they are kept for when you install it again.

- The size comes from the core when the window opens: `drl/plugin_data(name)` adds up the three folders, without following links. "Uninstall"
  does not wait for it; the switch appears with it, and without the switch the data is kept.
- A plugin with nothing in these folders has no switch.
- What stays in any case is said only with the switch on: `Files the plugin saved elsewhere stay.` The loader does
  not delete those: they are for the plugin's own `_uninstall`.
- Order in the core: stop the plugin with `_unload` and `_uninstall`, end its programs, remove its folder, then the three
  folders. A link is removed, never what it points to.
- When something cannot be deleted, the user hears of it: with the second argument the route answers with an error, and the panel shows a
  notification. Without it the route answers as in Decky. The notification names what is left, short (`data/X` in `~/homebrew`), in
  the panel's language; the core's English reason goes to the log.
- An update never asks and never deletes.
- "Uninstall" on the crash screen has no switch and keeps the data ([crash-screen.md](crash-screen.md)).

## Plugins that do not work

Only what the loader saw itself, no guessing and no list of broken plugins:

| What happened | When it is known | Line in the plugin list | Goes away |
|---|---|---|---|
| the panel's file does not load or throws while loading | at every start | `Does not work: its panel cannot be loaded` | when it loads: after an update, a reload or a restart |
| the panel loads and throws when it is opened | when the user opens it | `Its panel showed an error` | when it opens without one, or is loaded again |
| the backend crashed four times | at once | `Stopped after 4 crashes` | when it is reloaded or the loader restarts |

- The line is yellow with a warning sign, like the other warnings there.
- "Information" shows the line too and below it the error itself (at most 500 characters), so the user can send it to the author.
- When there is an update, the list already has its button. The line does not promise that an update helps.
- The loader does not turn such a plugin off: its backend may still do its work, and the user decides.
- The state lives in the panel's memory, so nothing is stored and nothing can become stale after a Steam update.
- A plugin that loads and then does the wrong thing (TabMaster, PlayTime in [full-compat-test.md](full-compat-test.md)) is not recognised.
- Why it does not work (this Steam or the plugin) is not known, so the text does not say it.

### In the panel itself

Steam's crash screen is made for the whole screen and is cut off in the Quick Access menu. In place of a plugin's panel that failed there is
a short text with "Try again" (draws the panel from the start) and "Turn the plugin off".

## Tests

- Core: sizes with a link and a missing folder; deletion with and without the argument; a folder that cannot be deleted; an update
  keeps everything.
- The contract test stays identical: the route without the second argument is unchanged.
