# Where plugins come from and where they update from

Part 1 of stage 1c. Status: built, tried on a Legion Go 2 on 2026-12-11.

Before, the panel merged the plugin lists by name, and the first list that had a name won. An update could come from another
list, or from another author, than the installed plugin did, and the plugin list in the settings showed the list that won,
not the one the plugin came from. The core writes where each plugin was installed from (`drl_plugin_origins`,
[installer.md](installer.md), "Where a plugin came from"); now the panel reads it.

## What the real lists look like

Checked 2026-12-10: DeckyReloaded (8 plugins), DeckyHub (1152), Decky Extended (356), and Decky's store (118) for comparison.

- No list has the same name or the same repository twice.
- DeckyHub and Decky Extended share 347 names. The newest version comes from the same repository for 267 and from an unknown one
  for 76 (Decky's CDN, the address has only a checksum).
- For 4 names the newest version comes from **another repository** than in DeckyHub: CSS Loader, PlayTime, PlayCount, DeckRoulette.
  Decky Extended continues other people's plugins under the same name: CSS Loader up to 2.1.3 is the original, 2.1.4 is from
  `beallio/SDH-CssLoader`.
- 6 of its entries change the repository between versions: these four, ProtonDB Badges and Game Theme Music.
- One plugin has two names: "SteamDB Button" and "steamdbDeckyButton".

What follows: the repository belongs to a **version**, not to an entry, and one list can hold versions of two authors under one
name. Comparing names, or whole entries, is not enough.

## Which plugin is it

The repository is read from the address the file is downloaded from
(`https://github.com/<owner>/<name>/releases/download/…`), never from what a list says about itself. DeckyHub has no
addresses until a release is looked up; there it is the entry's `repo`, the one the loader asks GitHub about. Upper and
lower case do not count.

Two versions with the same name are:

| Repositories | Result |
|---|---|
| the same | the same plugin |
| both known, different | different plugins |
| one unknown | the same plugin, as today |

The repository of an **installed** plugin comes from `artifact` in its origin. When that says nothing (Decky's CDN,
a file, a plugin taken over from Decky), it is the first one that the enabled lists give for that name, in the user's order. This
catches CSS Loader installed from Decky Extended while it was still Decky's file: DeckyHub, which comes first, names the original
repository. Without DeckyHub nothing does, and the update is an ordinary one; the window still says where it comes from.

A plugin under two names is recognised by its repository, but only if that repository has one entry in each of the two
lists. `shortcut:` two lists that each hold a different single plugin of one shared repository would be merged; none do today.

## The store

- One entry per plugin, from the first list that has it, as today. The name decides, then the repository (above).
- The entry's newest version decides which plugin it is, so the four names above show twice, each with its source and repository
  (`Source: Decky Extended · github.com/beallio/SDH-CssLoader`): the fork names `DeckThemes` as its author too.
- For an installed plugin the entry from its own update source is shown, so "Update" and "Reinstall" in the store do not change the
  source by accident.
- Another plugin with the name of an installed one has the button "Overwrite", and the window says what it replaces: both use
  the same folder and settings.

## A plugin's own source

Every installed plugin has one, for "Reinstall", for the store and for the question whether an update changes the origin. The order is
the owner's (2026-12-10): the list it was installed from, then the source the plugin names ([plugin-updates.md](plugin-updates.md)), then the other lists in the user's
order. Updates themselves come from the list with the newest version, see below.

1. The list it was installed from is enabled:
   - it loaded and has the plugin: this is the source;
   - **it did not load: no update this time.** The plugin list says which source did not answer. Nothing else is asked;
   - it loaded and no longer has the plugin: go on to 2.
2. No such list (a ZIP, a URL, taken over from Decky, or the user turned the list off): the first enabled list that has the plugin.
   One with the same name and another repository only counts when no other list has it.
   If a list before it did not load, there is no update this time either, because the answer could be different tomorrow.

The same holds when the installed plugin's repository has to come from a list (above) and one before it did not load.

A list that is gone for good therefore holds back updates until the user turns it off; the message names it.

If no list loads at all, the check fails as a whole, as today.

### A release without a file

DeckyHub lists plugins whose GitHub releases have no ZIP (Brightness Bar). Then the next list in the user's order that has the same
plugin and a file for it counts, for installing, updating and reinstalling, and becomes the plugin's source. Never an entry of
another author; a list that did not load ends the search.

### The newest version

Owner's decision, 2026-12-11: an update comes from whichever list has the newest version. When several have the same one, it comes from
the plugin's own source, or else from the first that has it. `newestUpdate` in `sources.ts`.

- Another list only counts when it has **surely the same author's** plugin: the same GitHub repository, or a file on Decky's CDN, which
  only has plugins of Decky's store. Without this, any list could take over every plugin with a higher number and a file of its own. On
  the CDN the author is the one the lists name first, so it never counts for a fork.
- A list that does not answer, GitHub's request limit, a release without a file or a tag that is no version: that list is left out, the
  others count. If it is the plugin's own source and no address says who wrote the installed plugin, there is no update, as above.
- A release whose file is the installed one is not offered again, when its tag has a higher number than the plugin in it.
- The list the update came from becomes the plugin's own source.
- Cost: one GitHub request per hour for every installed plugin that DeckyHub lists, also when it came from another list. GitHub allows 60.

### An update from somewhere else

An update **changes the origin** when its repository is known and different from the installed plugin's, or when the plugin
was installed from a file or an address outside GitHub and the update comes from a list.

Such an update is not hidden and not mixed with the others: it has no part in "Update all" and in the number of updates, and the
confirmation says from where to where. After the user's yes, the new origin is written and the next updates are ordinary.

An older version of the same repository in the same list is not searched for: when the list moved to another author, it
offers that author's version or nothing.

## What the user sees

| Where | What |
|---|---|
| Plugin list | `Source: DeckyHub`, `Source: ZIP file`, `Source: github.com/owner/name`; nothing when unknown. Only when the updates come from another place: `· updates from DeckyHub` |
| Plugin list, the source did not load | `DeckyHub is not answering, updates were not checked` |
| Plugin list, an update that changes the origin | `Version 2.1.4 from another author: beallio/SDH-CssLoader`, over a ZIP `Version 2.1.4 from the source DeckyHub`; button `Show` instead of `Update to` |
| Every install window | `Source: …` and `Downloaded from: github.com/owner/name`, or the host when it is not GitHub |
| The same, when the origin changes | `The author changes` (over a ZIP `The source changes`), `Installed: DeckThemes/SDH-CssLoader`, `New version: beallio/SDH-CssLoader` |
| The same, without a checksum | `· No checksum` |

That warning never showed for plugins from a list: both windows compared the checksum with `'False'`, but a list without one gives an
empty string.

"Reinstall" did nothing, without a word, when the source no longer had the installed version. Now a notification says so.

Texts and looks are the owner's decision. The new look of these screens comes with parts 2 and 5; part 1 only adds lines to the
windows that exist.

## Where the code goes

The lists stay in the panel, as decided in [installer.md](installer.md).

| File | Change |
|---|---|
| `frontend/src/sources/sources.ts` | pure functions: repository of a version, same plugin or not, merging, `updateSource` with the answer `found`, `unavailable` or `none`, `newestUpdate`, `storeEntries` |
| `frontend/src/store.tsx` | reads `drl_plugin_origins` with `getSetting`; `checkForPluginUpdates` uses `updateSource` and marks an update that changes the origin |
| `plugin_list/index.tsx`, `PluginListLabel.tsx`, `Store.tsx`, `PluginCard.tsx`, `PluginFacts.tsx` in the two install windows | the lines above; all four places that call `findSourcePlugin` go through `updateSource` |
| `crates/drl-core/src/installer.rs` | writes the origins |
| `backend/decky_loader/locales` | new texts, English and Polish |

Since part 2 the windows get both from `drl/check_install` instead ([install-window.md](install-window.md)).

Nothing changes in `loader.json`: `artifact` and `source` are enough. Plugins call the same routes as before.

This protects from mix-ups, not from plugins: a plugin shares the panel with the loader and can ask for any install. The
user's yes stays the only gate until the permissions of part 2.

## A GitHub repository as a source

Owner's decision, 2026-12-12: besides the address of a list, the user can add a GitHub repository
(`https://github.com/owner/name`; a trailing `/`, `.git` or `/releases/…` is dropped). It is a list with one plugin: its
name and `publish` (description, image, tags) come from `plugin.json` on the default branch, the author is the
repository's owner whatever the file says, and the files are those of its releases, found as for DeckyHub (`repoSourcePlugin`,
`sourceUrl` in `sources.ts`). Without a `plugin.json` with a name the source shows as not answering. Adding it gives the
same warning as any source of the user's own (`WarnThirdParty`), and everything above holds for it as for a list.

## Not in this part

- Choosing another source for one plugin by hand. Turning a list off or moving it does it for all.
- GitHub's attestations: checking one means checking a signature chain (Sigstore), a large dependency, and asking
  GitHub whether one exists proves nothing.
- Following a repository that is renamed after the plugin was installed: the next update asks once, as for another author. One that
  DeckyHub lists under an old name (4 of 1108) is recognised, from the address of its last release.
- The plugin's own update source: part 3, [plugin-updates.md](plugin-updates.md).

## Tests

In `frontend/tests/sources.test.ts`, with entries cut from the real lists:

- CSS Loader from Decky's CDN by way of Decky Extended, with DeckyHub, without it, and with DeckyHub failing: an update that
  changes the origin, an ordinary one, none;
- CSS Loader taken over from Decky: DeckyHub's version is ordinary;
- PlayTime from `beallio`: the next `beallio` version is ordinary;
- the same name from two repositories: two entries, no update across; an unknown repository: one entry;
- SteamDB Button: one entry;
- the source failed, turned off, no longer has the plugin; a list before the found one failed;
- installed from a file, then found in a list;
- the newest version wins, the own source when equal; a list cannot push its own file, a fork or a CDN file over another author's plugin;
- a release without a file: the same plugin from the next list, never a fork, nothing past a list that did not load;
- a setting of the wrong type counts as no origin.

On the Legion: the plugin list with the real 19 plugins, one list made unreachable, an update of a harmless plugin,
CSS Loader's window without confirming it.

## Decided by the owner

- 2026-12-11: updates come from the list with the newest version; of equal ones from the plugin's own source or the first that has it.
- 2026-12-11, after the test on the device: the repository in the store when two entries have one name; the next list when a
  release has no file.
- 2026-12-10: an update from another author is shown separately and left out of "Update all"; the same goes for one over a ZIP.
- 2026-12-11: a source that does not answer holds back its plugins' updates and is named in the list; forks of one name are
  separate entries in the store; no attestations in 1c; the texts above.
