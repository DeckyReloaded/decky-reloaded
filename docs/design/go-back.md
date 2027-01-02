# Going back to the previous version of a plugin

An update can break a plugin. The user can put back the version it had before the last update, with its settings from
then, from the plugin's menu (Back to x.y) or from the crash screen when the plugin broke Steam's interface
(More options → Plugin → Back to x.y).

## What is kept

- One version per plugin: the files of the version an update replaced, and a copy of its folder in `settings`. Its
  `data` is not kept: it can be large, and a plugin's data usually survives updates both ways.
- Kept only when the update changes the version; a reinstall of the same version keeps what was kept before it.
- In `.drl-previous/<folder>/` next to the plugins folder (installed: `/home/.decky-reloaded/.drl-previous`, before the
  installer moved the plugins `~/homebrew/.drl-previous`): `plugin/` (the files), `settings/` (the copy) and `kept.json` (name, folder,
  version, the version that replaced it, and the origin record from `drl_plugin_origins`). The folder is on the same
  file system as the plugins, so keeping and putting back are a move, not a copy; it is outside `plugins` because some
  plugins read that folder.
- The folder above may belong to the user (a loader without the installer), so only folders that root owns (mode 0700) count. A folder of the user's or a link
  in its place is removed and made again. The settings are copied without following links (a link is copied as a link), each file opened below the
  plugin's settings folder, with owners and modes as they were, at most 50 MB; when the copy fails, going back keeps the
  settings of now, and the panel says so before it goes back.
- Uninstalling removes what was kept. The next update replaces it.

## Going back

`drl/go_back [name]` waits in the plugin's queue like an install. It stops the plugin (the host runs `_uninstall` as for
an update), swaps the kept files into place in one step, puts the kept settings in place of the present ones, restores
the origin record (or removes it, when there was none), and loads the plugin again. A turned-off plugin stays off. If
the files cannot be moved, nothing
changes and the plugin of now is loaded again. When `settings` is on another drive, the kept settings are copied there first:
if they do not fit, those of now stay.

The version it went back from goes into `skippedUpdates` in `loader.json` (`{name: version}`). The panel's update check
does not offer that version; a newer one is offered as usual, and installing anything clears the entry. Nothing is kept
after going back: going back twice is not possible.

`drl/previous_versions` gives `{name: version}` of every plugin with a kept version; the plugin list and the crash
screen read it.
