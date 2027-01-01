# Pinned plugins

A plugin used often can have its own tab in the Quick Access menu, next to Decky's, and is then one step away.
Asked for in [decky-loader#887](https://github.com/SteamDeckHomebrew/decky-loader/issues/887).

## What the user sees

- Settings → Plugins → a plugin's menu: **Pin as its own tab**, or **Unpin tab**.
- The tab has the plugin's icon; in it are the plugin's title and panel. The plugin stays in Decky's list.
- At most 3: Steam's column of tabs is short. With 3 pinned, the others are not offered the pin.
- Tabs are in the order in which the plugins were pinned.
- A plugin that is turned off, held back by safe mode or without a panel has no tab. It gets it back when it runs again.
- Hidden from the list and pinned is allowed: the plugin is then only in its tab.
- Uninstalling a plugin unpins it.

## How

- `pinnedPlugins` in `loader.json`, a list of names, as `hiddenPlugins`. The core removes a name on uninstall.
- `src/utils/pinned.ts` picks the plugins that get a tab. The loader adds and removes the tabs when that list changes.
- A pinned tab draws the panel as Decky's tab does, with the same handling of a panel that fails.

## Limits

- Steam does not tell a tab that it is the one shown, only that the menu is open. A panel that is pinned and also open in
  Decky's tab is drawn twice, and may do its work twice while the menu is open.
- Not tried on a device: how Steam draws the extra tabs, and whether its column scrolls, must be seen there.
- The VR dashboard has no pinned tabs.
