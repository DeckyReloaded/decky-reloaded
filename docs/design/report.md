# Problem report from the settings

`Save report` in General → About writes one file for whoever looks into a problem. Nothing is sent anywhere. The crash screen's
shorter report is in [crash-screen.md](crash-screen.md); both are written by `report.rs`.

## What is in it

`~/homebrew/logs/report-<time>.txt`, the last 5 kept (apart from the crash screen's `crash-<time>.txt`):

1. From the panel (`drl/save_full_report`, the time and this text): the DeckyReloaded version and branch, Steam's version and
   build date, the kernel, BIOS, CPU, GPU and its driver (`SteamClient.System.GetSystemInfo`). Not the host name.
   After it the core adds a line on Steam's window: whether the panel started and how often it did not ([steam.md](steam.md)).
2. From the core, as in the crash report: the system from `/etc/os-release`, each plugin's name, version and whether it is off.
3. The loader's log since it started: `journalctl _SYSTEMD_INVOCATION_ID=$INVOCATION_ID`, the newest 2000 lines. The plugins'
   backends write there too. Without systemd only a note.
4. For each folder in `~/homebrew/logs`: the newest `.log` file, its last 300 lines and at most 32 KiB.

GitHub tokens (`ghp_…`, `github_pat_…`) and anything sent as `Bearer …` in the logs become `[hidden]`. Plugins can write anything
else in their logs, so the panel asks to look through the file before passing it on.

## Without the panel

`decky-reloaded.sh report` writes the same kind of file when the panel or the loader does not start, as the user
(SteamOS lets `deck` read the journal): the installed version and Python, `status`, the system, kernel and CPU, the
plugins with their versions and which are off, the loader's journal of this boot (newest 2000 lines) and each plugin's
newest `.log` (300 lines, 32 KiB). Folders and logs that are links are skipped, the file is never written over another,
and the same tokens are hidden. Steam's version and the hardware's details only the panel has.

## One plugin's log

A plugin's menu → Information → Log (decided 2026-12-11) shows the end of the plugin's newest `.log` in
`~/homebrew/logs/<its folder>` (this start's file, or its own file when it keeps one): the same 300 lines / 32 KiB, with
the same tokens hidden. `drl/plugin_log(name)` answers `{file, text}`, or null when the plugin has no folder or no log.
It is in Steam's scroll panel; up and down on the d-pad or the left stick scroll it, and at its ends the focus moves to
the buttons. The right stick does not scroll it (shortcut: Steam does not take this panel for its own; look again with
the next change to scrolling panels). Copy puts the text, as shown, on
the clipboard. What a plugin prints rather than logs goes to the loader's journal without the plugin's name, so it is
not here.

## Safety

The core runs as root and `~/homebrew/logs` is the user's:

- `logs` itself may be a link to a folder of the user's, or to one on a drive where everybody may write, not to another one
  of root's;
- a folder in it that is a link is skipped, and so is a log that is a link (`O_NOFOLLOW`);
- once open, the file must still be below `logs` (`/proc/self/fd`), in case a folder became a link in the meantime;
- a FIFO in place of a log is opened without waiting (`O_NONBLOCK`) and skipped;
- the report is created new (`create_new`), never over a file or link that is there.

## Tests

`report.rs`: what is kept, the end of each plugin's log, one plugin's newest log, hidden tokens, links and FIFOs (Linux).
