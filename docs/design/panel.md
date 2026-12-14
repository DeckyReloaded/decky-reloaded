# The refreshed panel

Part 5 of stage 1c. Status: design agreed (decided 2026-12-11), all three pieces built. The crash screen is part 6, in the same style.

A refresh, not a revolution (decided 2026-12-09): the places and habits from Decky stay, and everything is built from Steam's own controls and
colors. Nothing a user can do today goes away.

## What is wrong today

Looked at on a Legion Go 2 with 19 plugins, 2026-12-11:

| Screen | What |
|---|---|
| Quick Access menu | the icon is at the left end of a button and the name at the right |
| Settings, General | updates, channel, sources, installing from a file, notifications and the rest on one long page; every source shows its full address |
| Settings, Plugins | the largest button of every row is "Reinstall", which is hardly ever needed; an update looks the same |
| Moving plugins | behind a button hint in English ("Reorder"); alphabetical sorting is on another page |
| Store | two plugins fit on the screen; the picture is cut off, and none of the 1143 plugins in DeckyHub has one; sorting and searching take a third of the screen |
| Store, About | describes testing Decky's store |

## Quick Access menu

- Rows: icon, name at the left, what is going on at the right: an orange dot for an update, a yellow sign for a panel with an error.
- The header, the order, hidden plugins, the update banner and the safe mode box stay.
- Optional line below the header, off by default: `Plugins: 19 · Memory: 331 MB`. Read every 5 s and only while the menu is open.

## Settings

| Page | What is on it |
|---|---|
| General | DeckyReloaded: version, updates, channel; notifications; usage; developer mode |
| Plugins | the list, see below |
| Sources (new) | the lists with their order; add a list; install from a ZIP or an address |
| Developer, Testing | unchanged, only with developer mode |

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

- First line name and version, second line where updates come from and the memory, then warnings as today (parts 1 to 4).
- The button is there only when there is something to do: an update, or one from somewhere else. "Reinstall" moves into the menu `...`.
- `Order`: `My own` or `Alphabetical` (decided 2026-12-10). The switch in General goes away; the setting stays the same one.
- Moving: the menu gets `Move`. The row is then held: up and down move it, A puts it down, B takes it back. The hint says that at the bottom
  of the screen. Decky's button for the same (X on an Xbox layout) stays, with a translated
  text.
- Moving while `Alphabetical` is on asks nothing: the menu has no `Move` then.
- The order is saved when the plugin is put down, as the list of all installed plugins once each. Decky's own lists have some twice and miss
  others.

### Usage

`drl/memory`: `{"total": …, "plugins": {name: …}}` (`memory.rs`), and `drl/disk`: a number. Both in bytes.

- Memory is the share of every process (PSS), so what they have in common counts once. A plugin's number includes the programs it started, also those with a process
  group of their own. What somebody else started is not counted, such as a service a plugin installed. On the
  Legion: 331 MB altogether, 79 ms to read all 23 processes from a shell script.
- Disk: the loader with its Python, the plugins, and their settings, data and logs; on the Legion 771 MB. Read once when the page opens, links not
  followed.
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
- CPU per plugin and disk space per plugin (decided 2026-12-10: not wanted).

## Order of work

Each piece is shown on the Legion before its commit:

1. a. Quick Access menu, Plugins page with order and moving.
2. b. Usage, General and Sources.
3. c. Store.

## Rules for all of it

- Plugins find things in the panel: `deckyState`, the routes `/decky/settings/…` and `/decky/store`, the listener names and the
  objects in `plugins` stay as they are. The new page gets the route `/decky/settings/sources`.
- Every row can be reached with the D-pad, the last one too. Text in English and Polish.
- The full compatibility test of the end of stage 1c covers the panels of plugins.

## When a Steam update changes what the panel relies on

A missing piece of Steam is logged in Steam's console and costs only what needs it (`src/utils/steam-guards.ts`, tests in
`tests/steam-guards.test.ts`). With Steam as expected nothing differs from before.

- Start: without `App.BFinishedInitBeforeLogin`/`BFinishedInitStageOne` the panel goes on after 30 s, when they never say
  done after 5 min. Without Steam's JSX runtime `SP_JSX` is built on `React.createElement`. No answer at `/auth/token`,
  no React, or a `@decky/ui` that throws while it loads: the panel stops with the reason in the console. Once started it
  calls `drl/panel_ready` (core: [steam.md](steam.md)); without that the core logs it.
- Plugins load even when `findSP` does not find Steam's window within 120 s. Steam's window is restarted only when the
  window found before really closed, not when `findSP` merely stops finding it.
- Without `Route` no pages are added to Steam's router (an undefined one would crash all of Steam's interface); without the
  second route list the first is still handled. Without the Quick Access tabs array the menu stays Steam's own.
- Toasts: a failing patch of Steam's toast renderer, or no `NotificationStore`, costs only toasts. A failing toast after
  a plugin was turned off no longer leaves Steam's view empty. `lookups.json` cannot add ways for `toast-classes`
  (a pair of class tables, not one found thing).

## Decisions (2026-12-11)

1. "Reinstall" goes into the menu `...`.
2. Sources and installing from a file get a page of their own.
3. The store gets low rows, with the details and the choice of a version after opening a plugin.
4. The store gets a filter by category.
