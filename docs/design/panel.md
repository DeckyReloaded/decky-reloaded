# The refreshed panel

The places and habits from Decky stay, and everything is built from Steam's own controls and colors (decided 2026-12-09). The
crash screen is in [crash-screen.md](crash-screen.md).

## Quick Access menu

- Rows: icon, name at the left, what is going on at the right: an orange dot for an update, a yellow sign for a panel with an error.
- The header, the order, hidden plugins, the update banner and the safe mode box stay.
- Optional line below the header, off by default: `Plugins: 19 · Memory: 331 MB`. Read every 5 s and only while the menu is open.

## Settings

| Page | What is on it |
|---|---|
| General | DeckyReloaded: version, updates, channel; notifications; usage; backup; developer mode; about, with the problem report |
| Plugins | the list, see below |
| Sources (new) | the lists with their order; add a list; the connection to GitHub; install from a ZIP or an address |
| Developer | only with developer mode |

- A source shows its name and a short state (`1143 plugins`, `Not answering`). The address is only shown for the user's own lists. A list that is turned off shows no
  state: it is not read.
- `Usage` in General: memory and disk space of the loader with all plugins, and the switch for the line in the Quick Access menu.

### Plugins

    Plugins                          [Update 2]
    Order: [ My own v ]

    DeckyEQ  1.2.0                   [ Update to 1.3.0 ]  [...]
    DeckyReloaded · 53 MB
    EmuCloud  0.1.7                                       [...]
    9 MB

- First line name and version, second line where updates come from and the memory, then warnings.
- The button is there only when there is something to do: an update, or one from somewhere else. "Reinstall" moves into the menu `...`.
- `Order`: `My own` or `Alphabetical` (decided 2026-12-10). The switch in General goes away; the setting stays the same one.
- Moving: the menu gets `Move`. The row is then held: up and down move it, A puts it down, B takes it back. By touch, a tap on
  the button of another row puts the held plugin in its place. The hint says that at the bottom
  of the screen. Decky's button for the same (X on an Xbox layout) stays, with a translated
  text.
- Moving while `Alphabetical` is on asks nothing: the menu has no `Move` then.
- The order is saved when the plugin is put down, as the list of all installed plugins once each. Decky's own lists have some twice and miss
  others.

### Update notices

An update of DeckyReloaded, or a set of plugin updates, is announced once, also over restarts (`announcedLoaderUpdate` and
`announcedPluginUpdates` in the settings), and only when no game runs and the lock screen is gone
(`utils/update-notices.ts`). A Steam that does not say whether a game runs counts as no game. The banner and the dots stay until
the update is installed, also when the panel is loaded again. 30 s after its start the panel asks once itself, because the core's
word may have come before it. With `updateAutoCheck` off it does not.

### Usage

`drl/memory`: `{"total": …, "plugins": {name: …}, "cpu": {name: …}}` (`memory.rs`), and `drl/disk`: a number. Memory and disk
are in bytes; `cpu` is the CPU time used so far in ticks of 1/100 s.

- Memory is the share of every process (PSS), so what they have in common counts once. A plugin's number includes the programs it started, also those with a process
  group of their own. What somebody else started is not counted, such as a service a plugin installed. On the
  Legion: 331 MB altogether, 79 ms to read all 23 processes from a shell script.
- Disk: the loader with its Python, the plugins, and their settings, data and logs; on the Legion 771 MB. Read once when the page opens, links not
  followed.
- CPU: the list of plugins shows each one's percent of one core since the read before, so from the second read on.
  It counts the same processes as the memory does.
- Memory is read every 5 s while the page, the list of plugins or the line is on the screen, never otherwise.

## Store

- One line at the top: search and sorting next to each other.
- A card is a row: picture or a tile with the first letter, name, author and source, one or two lines of description, the button at the right. Six
  fit on the screen instead of two.
- The row opens the details in a window: full description, version to choose, source, repository, tags. Choosing a version moves there. A window
  and not a page, so that going back leaves the search, the filter and the place in the list as they were.
- The button says what it does: `Install`, `Update to 1.3.0`, `Installed`.
- A filter by category (DeckyHub has 8). A plugin from another list gets the category DeckyHub has for the same plugin, else it counts as `Other`.
- Downloads and the date of the last update for sorting come from whichever list has them, like the category: DeckyHub has
  neither. On 2026-12-11 that is 356 of 1168 plugins, all from Decky Extended; the others come last in both directions.
- `About` says what the sources are, that nobody checks the files of most of them, and that a plugin gets in through DeckyHub or Decky Extended
  (DeckyReloaded keeps no list of its own; sources by default: DeckyHub, Decky Extended, Decky's store turned off).
- 40 rows are drawn at first and more before their end comes into sight, so typing in the search does not stutter with 1168 plugins.
- The class names of the old cards (`deckyStoreCard…`) stay on the parts that are still there: themes use them.

## Not in this part

- Stars, reviews and pictures fetched from GitHub.
- Disk space per plugin (decided 2026-12-10: not wanted). CPU per plugin was decided against then too, and asked for
  on 2027-01-01.

## Rules for all of it

- Plugins find things in the panel: `deckyState`, the routes `/decky/settings/…` and `/decky/store`, the listener names and the
  objects in `plugins` stay as they are. The new page gets the route `/decky/settings/sources`.
- Every row can be reached with the D-pad, the last one too. Every text in all languages
  (`frontend/tests/locales.test.ts`).

## When a Steam update changes what the panel relies on

A missing piece of Steam is logged in Steam's console and costs only what needs it (`src/utils/steam-guards.ts`, tests in
`tests/steam-guards.test.ts`). With Steam as expected nothing differs from before.

- Start: without `App.BFinishedInitBeforeLogin`/`BFinishedInitStageOne` the panel goes on after 30 s, when they never say
  done after 5 min. Without Steam's JSX runtime `SP_JSX` is built on `React.createElement`. No answer at `/auth/token`,
  a Steam client with the old webpack interface, no React, or a `@decky/ui` that throws while it loads: the panel stops
  with the reason in the console. Once started it calls `drl/panel_ready` with whether Steam's Quick Access menu was found;
  without that call, or without the menu, the core says so in Game Mode and looks for a newer version ([steam.md](steam.md),
  "When the panel does not work").
- Plugins load even when `findSP` does not find Steam's window within 120 s. Steam's window is restarted only when the
  window found before really closed, not when `findSP` merely stops finding it.
- Without `Route` no pages are added to Steam's router (an undefined one would crash all of Steam's interface); without the
  second route list the first is still handled. Without the Quick Access tabs array the menu stays Steam's own.
- Toasts: a failing patch of Steam's toast renderer, or no `NotificationStore`, costs only toasts. A failing toast after
  a plugin was turned off no longer leaves Steam's view empty.
