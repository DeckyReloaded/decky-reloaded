# Going back to Decky Loader

In Desktop Mode, open **DeckyReloaded – rescue** (on the desktop or in the application menu) and press **Go back to
Decky Loader**. Or in a terminal:

```sh
curl -fsSLO https://github.com/DeckyReloaded/decky-reloaded/releases/download/v1.0.0-rc.1/decky-reloaded.sh && bash decky-reloaded.sh uninstall
```

- Decky Loader comes back exactly as it was before you installed DeckyReloaded: its plugins, settings and version.
- DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded`. Installing DeckyReloaded again brings them back.
- The installer lists the plugins Decky Loader does not have, or has in an older version, so you can install them there.

DeckyReloaded never changes Decky Loader's folder, and the two loaders never run at the same time.
