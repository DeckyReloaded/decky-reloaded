# FAQ

**Do my Decky Loader plugins work?**
Yes, without changes. Every plugin of the plugin lists is checked against unchanged Decky Loader before 1.0.0-pre.1 and
every stable release; what differs, and why, is in
[known differences](https://github.com/DeckyReloaded/decky-reloaded/blob/main/docs/compat/known-differences.md). If a
plugin works on Decky Loader and not here, please open an issue.

**Can I go back to Decky Loader?**
Yes, at any time, and Decky Loader comes back as it was: [Going back to Decky Loader](Going-back-to-Decky-Loader.md).

**Can I run both at once?**
No. Only one loader can run; installing one stops the other.

**Why is Decky Loader's store off?**
DeckyHub and Decky Extended carry most plugins. You can turn Decky Loader's store on in Settings → Sources.

**Why does `~/homebrew/plugins` lead to `/home/.decky-reloaded/plugins`?**
Plugins can run as root. Their files are kept where only root can change them, so another program running as your user
cannot swap a plugin's code for its own. For plugins nothing changes.

**A plugin I turned off came back on in Decky Loader after an update. Why not here?**
DeckyReloaded keeps your choice: a plugin you turned off stays off after an update.

**Does DeckyReloaded collect data?**
No. It sends nothing about you or your device. It goes online only to fetch plugin lists, plugins and
their release notes, its own updates, fixes for new Steam versions and the block list of harmful plugins. One exception:
when you install or update a plugin from Decky Loader's store, that store's download counter is told the plugin's name
and version, as Decky Loader does.

**Was it made with AI?**
Yes, most of the code was written by AI. See the
[AI disclosure](https://github.com/DeckyReloaded/decky-reloaded#ai-disclosure).
