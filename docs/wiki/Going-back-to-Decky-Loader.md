# Going back to Decky Loader

In Desktop Mode, open **DeckyReloaded** in the application menu and press **Go back to Decky Loader**. It needs no internet and
also works when DeckyReloaded does not start. Or in a terminal:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-pre.1/decky-reloaded.sh && bash decky-reloaded.sh uninstall
```

- Decky Loader comes back exactly as it was before you installed DeckyReloaded: its plugins, settings and version.
- DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded`. Installing DeckyReloaded again brings them back.
  An older folder of that name is kept too, with the date added to its name.
- The installer lists the plugins Decky Loader does not have, or has in an older version (in the window under **Details**), so
  you can install them there.
- Before anything changes, it checks that Decky Loader can start again and tells you if it cannot.
- DeckyReloaded is deleted only once Decky Loader answers. If it does not start, you can try again, use DeckyReloaded again, or
  remove DeckyReloaded all the same (`uninstall --anyway`).

More: [Troubleshooting](../troubleshooting.md).

DeckyReloaded never changes Decky Loader's folder, and the two loaders never run at the same time.
