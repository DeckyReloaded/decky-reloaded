# The crash screen

Shown in place of the part of Steam that failed: a full screen with the details and every action Decky's has (decided 2026-12-11),
next to the short text in the Quick Access menu (`PanelCrashed.tsx`), not instead of it.

## When it is seen

A plugin that crashes Steam's interface is retried once and then turned off (`crash-guard.ts`), so the screen is left for:

| Cause | Main action |
|---|---|
| Steam itself, no plugin runs | Try again |
| Steam itself, or a plugin that changed Steam's own parts and leaves no trace in the error | Try again; "Turn off all plugins" is next to it |
| DeckyReloaded | Try again |
| a plugin that was turned off, and it did not help | Restart Steam |
| a plugin that could not be turned off | Turn the plugin off |

## The screen

From the top:

1. What happened, in one sentence: `Steam's interface stopped working`, and the cause: `Probably because of the plugin X.` / `X is already
   turned off, but the error is still there.` / `The cause is probably Steam itself, not a plugin.` (with
   plugins running: `… but it can also be a plugin.`)
2. The main action as the one blue button, and next to it `Try again` or `Restart Steam`, whichever is not the main one.
3. `More options`, closed: every other action of Decky's screen.

   | Action | Asks |
   |---|---|
   | Restart DeckyReloaded | |
   | Back to version Y of X, when one is kept; Uninstall X (its data stays) | both |
   | Turn off all plugins | yes |
   | Update all plugins, without the install window: an update that wants root or another update address, or replaces another plugin, is named and left | yes |
   | Check for updates, with the channel (a press goes to the next one); when the channel's newest is older (Beta to Stable), "Go back to …" | |
   | Turn off DeckyReloaded until the device restarts | yes |
   | Remote debugging and SSH until the device restarts | yes |

4. `Error details`, closed: version, reference, the error and the component stack.

"Asks" means the button turns red and says `Press again` for 5 s. No window: windows are Steam's, which just failed.

While something runs, the buttons are replaced by what is being done (`Turning off X…`, `Restarting Steam…`). When it fails, the buttons come
back with the reason. A call the loader does not answer within 20 s counts as failed (60 s for uninstalling and looking for updates,
120 s for going back to a plugin's version before).

## How it is built

- Plain HTML and CSS in Steam's colors. No `@decky/ui`, no part of Steam, no plugin: those may be what failed.
- Texts in the panel's languages through `i18next`, which is the loader's own, with English when a text cannot be read.
- Touch and mouse work as in any page. Gamepad: `FocusNavController.SetCatchAllGamepadInput`, an object Steam offers to everyone (found on the Legion
  2026-12-11). Only up, down, left, right and A are taken, so B, the Steam button and the Quick Access button still lead out when only one page
  failed. A failure around all pages has no way back, there `Try again` leads out. Without that object touch still works.
- It also fits a narrow place, such as the Quick Access menu: buttons go below each other.
- The actions themselves stay: `updater/*`, `utilities/disable_plugin`, `utilities/uninstall_plugin`, `utilities/set_all_plugins_disabled`,
  `utilities/start_ssh`, `utilities/allow_remote_debugging`.
- The report to Valve stays off for errors that are not Steam's.

## Saving a report

`Save report` in the details writes the version, the reference, the error, SteamOS and the names and versions of the plugins to
`~/homebrew/logs/crash-<time>.txt` and shows the path (`drl/save_report`, `report.rs`). Nothing is sent anywhere. The last 5 are kept.

## What it does not do

- The screen of the crash loop (`fallback.ts`), shown when Steam does not start: it has no choices to offer. It only gets the same look.
  It cannot load translations, so its two sentences are in the file, in English and Polish, by Steam's language.
- Sending reports.

## Tests

- Which cause and main action belong to which error: `frontend/tests`.
- On the Legion (2026-12-11), with errors put into Steam's boundaries and a virtual gamepad: every cause, leaving with B and `Try again`,
  turning off a plugin with Steam's restart, the loader's restart, a failed update check, the report, 290 px of width.
  Not pressed to the end: uninstalling, all plugins off, loader off, SSH, an update.

## Decisions (2026-12-11)

1. One main action, the rest behind `More options`.
2. `Save report` writes a file.
3. A second press for uninstalling, turning off all plugins, turning off the loader, and SSH.
