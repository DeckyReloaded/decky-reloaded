# The installer's window

`dist/installer-window.py`: one window to install DeckyReloaded, update it and go back to Decky Loader. It asks and shows;
`decky-reloaded.sh` does all the work, as root, and stays usable alone in a terminal.

In a release the window is part of `decky-reloaded.sh`, after its line `#WINDOW` (`scripts/pack.sh`); in the repository it lies next
to it. `decky-reloaded.sh window` starts it. Two shortcuts do that:

- `decky-reloaded-installer.desktop`, a file of the release to download: it fetches the script of its own release into
  `$XDG_RUNTIME_DIR/decky-reloaded` and says so when there is no internet. The stable one names `releases/latest`, a beta's its tag.
- "DeckyReloaded" in the application menu (`io.github.deckyreloaded.installer.desktop`), written by `install`: it runs the
  script on the device, so it works offline ([rescue.md](rescue.md), "The desktop shortcuts").

Python's standard library and GTK 4 through PyGObject, both part of SteamOS. Where they are missing, there is no screen or the
window cannot be built, it ends with code 3. After any code but 0 the script shows its text menu, in a terminal it opens.

## Pages

| State | Page |
|---|---|
| DeckyReloaded is not there | Install, with one sentence about what happens to Decky Loader. Smaller: the beta |
| It is there and runs | Update, and just as large Go back to Decky Loader (Remove DeckyReloaded when Decky Loader was never there). Smaller: switch to the kept version, a problem report, the beta |
| It is there and does not run, or a switch was cut off half way (`drl=none`, `can_go_back=yes`, `decky` is `parked` or `stopped`) | The same, with going back first |
| No answer from `state` | Try again, or save a report |

The left side always shows both loaders: which runs, which is kept, which is being changed. Then come, where needed: what going
back, the beta or the other version means, no internet, the temporary password, the work, its result. A failure says what is
running now before it says why.

- Installing checks the connection before it asks for a password. Going back and switching the version never do.
- The script's word that it is done is not enough: the window asks `state` again. "Decky Loader is back" needs a Decky Loader that
  runs; installed but not running has a page of its own, anything else is a failure.
- When Decky Loader could not start again, the button to go back stays and leads to the reason and what to do. Going back all
  the same is possible from there.
- When Decky Loader does not start after going back, the page offers to try again or to use DeckyReloaded again. The first page
  offers **Use DeckyReloaded** too after a switch that did not finish, or when Decky Loader was installed over it: `rollback`
  turns on the version in use.
- Errors with a code the window knows are translated. The others are the script's own sentence, in English, and marked as such.
- A new page takes no click for half a second, so a double tap never agrees to the next question.
- A new language is one more entry in `TEXT`; texts it lacks are English. `test_window.py` keeps Polish complete.

## Between the window and the script

`decky-reloaded.sh state` prints `key=value` lines; unknown keys are ignored.

| Key | Values |
|---|---|
| `drl` | `none`, `running`, `stopped` |
| `decky` | `none`, `running`, `stopped`, `parked` (waits in `~/homebrew-decky`) |
| `drl_version`, `decky_version`, `kept_version` | a version, or left out |
| `can_go_back`, `why_not` | `yes` or `no`, and one sentence with what is in the way and what to do |

The window reads the script's text once and passes it to `bash -s state`, because going back removes the installed script
and the window still asks afterwards. So `state` must not use `$0`.

Actions: `install [--beta]`, `uninstall [--anyway]`, `rollback`, `report`, with this environment:

| Variable | Meaning |
|---|---|
| `DRL_WINDOW=1` | print `@step N/M`, never read from a terminal |
| `DRL_TEMP_PASSWORD=yes` | the user agreed to the temporary password. Without it the script never sets one |
| `DRL_WINDOW_LOG` | the file with the output |

| Action | Steps |
|---|---|
| `install` | 1 check the device and the release, 2 download, 3 copy plugins and settings, 4 start, 5 wait until it answers |
| `uninstall` | 1 stop, 2 put the folders back, 3 start Decky Loader or clean up |
| `rollback` | 1 stop, 2 switch, 3 wait until it answers |

Lines with another `M` are ignored, so the fallback to Decky Loader inside a failed install does not confuse the page.
A line `@error <code>` before `Error: ...` gives a translated sentence: `no-space`, `download`, `not-started`, `busy`.
Code 0 is done, anything else failed. 126 before the first step and without an `Error:` line is cancelled in the desktop's password
window, with nothing changed.

## The work outlives the window

The output goes to a file, not a pipe: a pipe would end the script at its next line once the window is gone. The file is in
`$XDG_RUNTIME_DIR/decky-reloaded`, in memory, so a full disk does not stop going back.

The script inherits a lock on that file. A window opened while it is held shows the running work instead of starting another.
The first line, `@kind`, says what the work is, for that window. `@exit N` as the last line is the result, also while a program the
script left behind still holds the lock; no such line means that the script was killed.

While it works, the window has no close button and holds off sleep and logging out. After two minutes without a new line it can be
closed, so a script that hangs never locks the user in.

The window cannot protect the script from a forced logout. The script does that by running its root part as a service of the system
([installer.md](installer.md), "Root").

## The temporary password

The user agrees here, the script sets it ([installer.md](installer.md), "Root"). A fixed, shown password and not a random one: if
the device loses power in between, the user still knows it.

The script removes it, never the window, which may be gone by then. With a password of the user's own, `pkexec` opens the
desktop's window for it; nothing here sees it.

## Look

The website's dark colours and SteamOS's blue; the logo is a PNG inside the file, because SVG needs a library that may be
missing. Text has a contrast of at least 4.5:1, buttons are at least 48 px high, the focus is a light blue ring. The only thing that
moves is GTK's spinner, which follows the system's setting for animations. Text sizes are in pt, so they follow the desktop's text
size. Every page fits a width of 854 px (1280x800 at 150 %) and scrolls when the screen is low.

## Tests

`tests/installer/test_window.py` has a fake script. The logic runs everywhere, the clicking through every page needs GTK 4 and
a screen, otherwise it is skipped. `DRL_SHOTS=<folder>` saves a picture of every page.
