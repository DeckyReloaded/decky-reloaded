# Problem report from the settings

`Save report` in General → About writes one file for whoever looks into a problem. Nothing is sent anywhere. The crash screen's
shorter report is in [crash-screen.md](crash-screen.md); both are written by `report.rs`.

## What is in it

`~/homebrew/logs/report-<time>.txt`, the last 5 kept (apart from the crash screen's `crash-<time>.txt`):

1. From the panel (`drl/save_full_report`, the time and this text): the DeckyReloaded version and branch, Steam's version and
   build date, the kernel, BIOS, CPU, GPU and its driver (`SteamClient.System.GetSystemInfo`). Not the host name.
2. From the core, as in the crash report: the system from `/etc/os-release`, each plugin's name, version and whether it is off.
3. The loader's log since it started: `journalctl _SYSTEMD_INVOCATION_ID=$INVOCATION_ID`, the newest 2000 lines. The plugins'
   backends write there too. Without systemd only a note.
4. For each folder in `~/homebrew/logs`: the newest `.log` file, its last 300 lines and at most 32 KiB.

GitHub tokens (`ghp_…`, `github_pat_…`) and anything sent as `Bearer …` in the logs become `[hidden]`. Plugins can write anything
else in their logs, so the panel asks to look through the file before passing it on.

## Safety

The core runs as root and `~/homebrew/logs` is the user's:

- a folder that is a link is skipped, and so is a log that is a link (`O_NOFOLLOW`);
- once open, the file must still be below `logs` (`/proc/self/fd`), in case a folder became a link in the meantime;
- a FIFO in place of a log is opened without waiting (`O_NONBLOCK`) and skipped;
- the report is created new (`create_new`), never over a file or link that is there.

## Tests

`report.rs`: what is kept, the end of each plugin's log, hidden tokens, links and FIFOs (Linux).
