# Backup and restore

Settings → General → Backup. One file holds what is needed to set DeckyReloaded up again, on this device or another.

## What is in it

`~/drl-backups/drl-backup-<time>.json`, readable only by the user (0600):

- `settings`: the loader's settings (`loader.json`) without what belongs to this device or moment: `user_info.*` and
  the list of plugins still to install after a restore.
- `plugins`: each installed plugin with its folder, version and origin record (`drl_plugin_origins`: where it was
  installed from, with the file's SHA-256).
- `files`: each plugin's folder in `settings`, file by file, as text or in hex, with its mode. Links are not followed,
  and each file must still be below the folder once open. At most 50 MB in all. A plugin whose settings cannot be read or do
  not fit, or whose folder is hidden (a restore takes none), is left out by name: the panel says which (`skipped` in the answer of
  `drl/backup`).

Not in it: plugin `data` (it can be hundreds of MB), logs, the plugins' own files (they are installed again from where
they came from), and the GitHub token, which is kept outside `~/homebrew` and never in the loader's settings. Plugin
settings can hold passwords and tokens, so the panel says to keep the file private.

The backup is checked as for a restore before it is written, so one that could not be restored is never saved.

The folder is beside `~/homebrew`, not in it: the homebrew folders are swapped when the user moves between Decky Loader
and DeckyReloaded, and a backup must stay.

## Restoring

The user picks a backup from `~/drl-backups` or any `.json` file (an SD card, for example). The core checks it first:
the format number, and every folder and file name in `files` must be one plain part of a path (no `..`, no `/`, no
folder starting with `.`); hex must be whole bytes. The panel then shows its time and plugins, which of them are
missing here, and which of those it cannot install because their origin is not known or is a file
that is not on this device.

Agreeing writes the backup to `.drl-restore.json` in `/var/lib/decky-reloaded` (root's, 0600: the user cannot put one
there that is restored without asking) and restarts DeckyReloaded. At the next start, before any
plugin runs (a running plugin could save its settings over the restored ones while it stops):

1. The file is read and removed, so a backup that breaks something is tried once.
2. Each plugin folder in `files` replaces the one in `settings`. Every folder and file is made new, each opened from the
   one above without following a link, so a link the user puts in the way cannot lead root's writes elsewhere. They get
   the user as owner and the modes from the backup (0600 when none is given).
3. The loader's settings from the backup replace those here, key by key. Origin records of plugins installed here stay
   as they are, also when there is none: the files here are those, not the ones in the backup.
   A folder that cannot be written whole gets the old one back: half a plugin's settings is worse than none.
4. The plugins in the backup that are not installed go into `drl_restore_missing`, an empty list when there are none
   (nothing when a folder failed, so that the panel does not speak of success).

Once the panel is up, it clears `drl_restore_missing`, says in a notification that the backup is restored, and opens one
install window for those with a known origin, as "Update all" does; the notification lists the others, to install by hand. Their settings are already in place, so
they start with them.

A backup holds nothing the user could not do in the panel: the settings folders and `loader.json` are theirs, the
origins come back only for plugins that are not installed (and those go through the install window), and every install
still goes through the install window.
