# What the user sees before a plugin is installed

Part 2 of stage 1c. Status: built and tried on a Legion Go 2 on 2026-12-11.
Part 1 is [sources.md](sources.md); how an install works is in [installer.md](installer.md).

Before, the window asked "install X?" before anyone had seen the file. What it knew came from a list, or from the file's name.
Whether the plugin runs as root, fits the device or is a plugin at all only showed afterwards.

## What real plugins look like

From the downloaded plugins of the full test and the plugin survey (about 1200):

- 27% run as root.
- Nobody declares what a plugin uses: no `plugin.json` has a field for permissions.
- 212 bring programs for x86 only, 10 for ARM only.
- 47 download more files while being installed (`remote_binary`), mostly from GitHub.
- Half of the ZIPs are under 0.4 MB, 9 of 10 under 10 MB, the largest is 205 MB. The largest unpacked one is 555 MB.
- The code of plugins without root also mentions `sudo`, `systemctl` or `/etc`. Guessing permissions from code would be wrong too
  often, so the loader does not.

## Looking into the file first

1. The request and the event that opens the window stay as they are in Decky.
2. The window opens at once and asks the core `drl/check_install(request_id)`. The core downloads the file into its `.drl-install-<n>`
   folder, checks the SHA-256 and the block list, and reads the ZIP **without unpacking it**: `plugin.json` and `package.json` (at most
   1 MB each), which files there are, and the first bytes of programs.
3. The window shows what was found, or why the file cannot be installed. "Install" works only after that.
4. After the yes the same file is unpacked and installed. Nothing is downloaded twice.

Nothing of the plugin runs or leaves that folder before the yes. Files from `remote_binary` are downloaded after it; the window says how
many and from where.

- `utilities/confirm_plugin_install` without a check before it works as today: the contract test does that, and 7 plugins (`ce-decky`,
  `codex-steamdeck`, `guided`, `ludo`, `master-keyboard`, `patchhub`, `steamu`) update themselves that way without the loader's window. Some find that
  window by its listener `addPluginInstallPrompt`, so its name and arguments stay. The block list therefore counts in the core, at
  the install itself, not only in the window. The root window cannot: a plugin that confirms its own update is not stopped by it.
- "Cancel" and a restart of the loader delete the waiting file. One that waited for an hour is not installed any more, and the next check
  deletes it.
- Several plugins are checked one after another. One that fails is marked and left out, the others can be installed.
- Decky's store hears of the install after the yes, not after the check.
- To use the rules that exist (`plugin_folder`, `installed::read`), the check writes a skeleton of the ZIP: the two JSON files, and
  empty files for `main.py` and `dist/index.js`.

`drl/plugin_info(name)` answers the same about an installed plugin, for `Information`, without what only a file has (`artifact`, `checksum`, `downloads`).

### Answer of `drl/check_install`

A list, one entry per plugin:

| Field | What |
|---|---|
| `name`, `version`, `author` | from the file, not from the list |
| `artifact`, `source` | as in part 1 |
| `installed` | `version`, `root`, `permissions` and `updates` (the address the user agreed to) of the plugin it replaces, or null |
| `same_folder` | `name` and `version` of what is in the folder this one unpacks into, when it is not an older version of the same plugin: the install replaces it. Read leniently, so a plugin that does not load is named too; either is null when it cannot be read. Null when the folder is missing or empty |
| `folder` | the folder it unpacks into |
| `root`, `backend` | the `root` flag; whether it has a `main.py` |
| `arch`, `fits`, `device` | of its programs; whether one of them runs on this device; the device's |
| `downloads` | number and hosts of `remote_binary` |
| `checksum` | `ok` or `missing`; a wrong one is an error |
| `permissions` | what it declares, or null |
| `updates` | the address it names for its updates ([plugin-updates.md](plugin-updates.md)), or null |
| `sha256` | of the file |
| `error` | `code`, `text` and, when blocked, `reason` by language, instead of all that; `name` and `version` are then what was asked for |

With the name from the file, part 1's gap closes: a ZIP also says which plugin it takes the place of.

### Errors

A code (`not_zip`, `not_plugin`, `packed_wrong`, `source_code`, `several_plugins`, `other_plugin`, `checksum`, `download`, `disk`,
`blocked`, `broken`), which the panel translates. Today's English sentences stay in the log. What can still fail after the yes (a
`remote_binary`, a full disk) shows in a notification, with the English sentence.

## What a plugin declares

Only a plugin with a backend in Rust ([rust-plugins.md](rust-plugins.md)): a Python plugin's `decky_reloaded` is not read, so its
window has the grey line about what it uses.

```json
"decky_reloaded": {
  "backend": {"x86_64": "bin/backend-x86_64", "aarch64": "bin/backend-aarch64"},
  "permissions": ["hardware", "network", "games"],
  "arch": ["x86_64"],
  "resources": ["tdp", "fan"],
  "min_version": "0.2.0",
  "cleanup": ["~/.config/my-plugin"]
}
```

| Permission | Meaning |
|---|---|
| `hardware` | changes the device: TDP, fan, lighting, controller firmware, embedded controller |
| `network` | talks to the internet |
| `games` | changes files or launch options of games |

- Optional, in `plugin.json`; Decky ignores it. Root stays the `root` flag, so there is one place for it.
- `arch` is only for plugins that get their programs later; otherwise the loader sees it in the files. The CPUs `backend` names
  count before both. No program for the device's CPU (`no_backend`) or a newer `decky_reloaded.protocol` than the loader's
  (`newer_loader`) is a refusal.
- Without it the plugin works as always and the window has one grey line about it.
- An unknown permission is shown as it is written, so an old loader does not hide a new one.
- In stage 1 this is information. Enforcing it, for plugins without root that declare it, comes after the public release.
- `resources`: what on the device it changes (`tdp`, `fan`, `brightness`, `rgb`, `launch_options`; others are shown as written).
  The window says `Changes: TDP, fan` and warns `TDP is also changed by <plugins>` for each one another installed plugin names
  (`shared`), leaving out the plugin it replaces in the same folder. Only a warning, never a refusal; a plugin that does not declare it gets none.
  A plugin that names any also has the permission `hardware`, so it need not say that twice.
- `min_version`: the oldest DeckyReloaded it is made for. An older one gets a warning (`needs`), never a refusal.
- `cleanup`: its files outside `~/homebrew`, deleted with its data ([uninstall-and-broken.md](uninstall-and-broken.md)).
- Every field but `backend` is optional.

## The window

One component for a new plugin, an update, a ZIP and several plugins. Lines appear only when they have something to say:

| Line | When |
|---|---|
| Source and address (part 1) | always |
| `Not from a source. Nobody has checked this file.` | a ZIP or URL |
| `· No checksum`, after the source | there is none |
| `Full access to the system (root)` | root |
| `Uses: hardware, network, games` | declared |
| `The author did not say what it uses` | not declared |
| `Made for x86_64, this device is aarch64. It will probably not work.` | no program fits |
| `Downloads 3 more files from github.com` | `remote_binary` |
| `The author changes`, `The source changes` (part 1) | it takes the place of another author's plugin, or of one from a ZIP |
| `Takes the place of CSS Loader 2.1.3 (DeckyHub)` | a ZIP or URL over an installed plugin |
| `Takes the place of another plugin, Brightness Bar 1.2.0, which uses the same folder.` | a plugin with another name that unpacks into an installed plugin's folder (Decky 3.3.1 fails halfway there, decky-loader#993); without a version `…another plugin, Brightness Bar, which…`, without a readable name `Takes the place of another plugin that uses the same folder.` |

**Root has its own window** after "Install": `<name> gets full access`, what that means in one sentence, `Install` and
`Cancel`, with the focus on `Cancel`. It opens when a plugin gets root **for the first time**: a new one, or an update that did not have
it before. An update of a plugin that has root already does not ask. For several plugins it is one window with their names.

**ZIP and URL** move from the developer settings to the general ones, below the plugin sources, without developer mode (decided so). The separate warning window goes away; its text is a line of the install window, and the five seconds of waiting, the
first time, are on its "Install" button.

**Installed plugins** have `Information` in their `…` menu: the same component without buttons. That is where plugins taken over from
Decky show their permissions; nothing asks about them.

## Block list

For harmful plugins only. A broken plugin does not belong there.

`blocked.json` on the `list` branch of `DeckyReloaded/plugin-list`, built from one small file per entry (the repository holds only this list):

```json
{
  "format": "decky-reloaded-blocked",
  "version": 1,
  "blocked": [
    {
      "repo": "owner/name",
      "reason": { "en": "Steals Steam logins.", "pl": "Wykrada logowanie do Steama." },
      "date": "2026-12-11"
    }
  ]
}
```

- An entry names a plugin by `repo`, by `sha256` of one file, or by `name` together with `author`. All fields given must match. A name
  alone is refused: it would also hit other people's plugins. An entry with a field the loader does not know is ignored, because that
  field may narrow it.
- Decky's own store serves files from another address than GitHub, so `repo` does not find plugins from there: such a plugin needs a
  second entry with `name` and `author`.
- The core reads it when all plugins are started, every 6 hours and before an install (unless it did in the last 10 minutes), and keeps
  the last good copy next to the program (`blocked.json`), where plugins without root cannot change it. Not reachable: the copy counts;
  no copy: nothing is blocked. An install waits at most 5 seconds for it.
- The file only names plugins and reasons, never code or addresses to open.
- **Before an install:** refused, with the reason.
- **Already installed:** turned off once, with a notification that says why. The user can turn it on again in the settings; the loader
  remembers that (`drl_blocked_plugins` in `loader.json`) and leaves it alone. Another entry about the same plugin turns it off again.
  The panel asks `drl/blocked_plugins` for what the user has not been told yet, at its start and at the event `drl/plugins_blocked`.
  `drl/plugin_info` has the reason in `blocked`. "Turn all on" skips those (a notification names them), and going back to a
  kept version checks it against the list like any install.
- To recognise installed plugins by their file, `drl_plugin_origins` also keeps the SHA-256 (`sha256`).
- No telemetry: the loader reads a public file and sends nothing about the plugins it has.

Who decides: I do. Until the repository is public it answers 404, which counts as not reachable.

## Where the code goes

| File | Change |
|---|---|
| `crates/drl-core/src/installer.rs` | download and check apart from unpacking; a waiting request keeps its folder |
| `crates/drl-core/src/inspect.rs` (new) | reading a ZIP without unpacking: skeleton, ELF architectures, declaration |
| `crates/drl-core/src/blocklist.rs` (new) | reading, keeping and matching the list; turning installed plugins off |
| `PluginFacts.tsx`, `useInstallCheck.ts`, `RootModal.tsx` (since part 3 `MoreModal.tsx`), `PluginInfoModal.tsx` | the lines above, in the two install windows and in `Information` |
| `settings/pages/general` | ZIP and URL |
| `plugin-list` (its own repository) | `blocked/`, `build.py`, `FORMAT.md` |

## Not in this part

- Asking again when an update declares more than before, and the plugin's own update source: part 3,
  [plugin-updates.md](plugin-updates.md). Root is the exception, it asks already here.
- Hardware conflicts: stage 2. Enforcing permissions: after the public release.
- Signing the block list: whoever could change it can only turn plugins off.

## Tests

- `inspect.rs`: each error code with a small ZIP; a file that claims a huge size; `plugin.json` over 1 MB; ELF for x86_64, i386 and
  aarch64, also cut short; a declaration of the wrong type.
- `installer.rs`: check then confirm reads the file once; cancel deletes it; confirm without a check; one of two fails.
- `blocklist.rs`: matching by each field, a name alone, a broken file keeps the last copy, turned off once.
- All downloaded plugins of the full test through the check, against unpacking them (`same_as_unpacking_on_real_plugins`): on
  2026-12-11 the same for all 1226, of which 43 cannot be installed. The slowest took 1.3 s.
- The contract test stays identical.
- On the Legion: a new root plugin, an update, "Update all", a ZIP that is source code, a URL, `Information`, time until the
  window is ready.

## Order of work

1. `inspect.rs` and `drl/check_install`; the window with its lines and errors.
2. The root window; `Information`.
3. ZIP and URL in the general settings.
4. The block list.

## Decided 2026-12-11

1. The root window also opens when an update gets root for the first time.
2. ZIP and URL: the warning is inside the install window, without a window of its own.
3. `The author did not say what it uses` is shown, though today that is every plugin.
4. A blocked plugin cannot be installed at all.
5. A blocked plugin that is installed is turned off once, with a notification.
