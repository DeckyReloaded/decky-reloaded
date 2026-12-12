# What's new in a plugin

Decky Loader's update window shows only the new version's number. DeckyReloaded shows what changed (owner's decision,
2026-12-12):

- in the update window of one plugin, under its facts: the beginning of the notes, and "Full notes" for all of them in a
  window of their own when they are longer;
- in "Update all", a "What's new" button by each plugin, for that window;
- in a plugin's menu → Information: the notes of the installed version.

Nowhere else. With several versions skipped (1.0 → 1.3), the notes of each one after the installed version up to the new
one, the newest first, at most 10.

## Where the notes come from

The plugin lists have none: Decky's store gives a version's number, file and checksum. The notes are the text of the
plugin's releases on GitHub, through `drl/github_releases` (the core asks, with the user's GitHub connection when there is
one; the last 30 releases). The repository is the one of the new file when that is on GitHub, else the one the installed
plugin is from (`installedRepo`: its file, then the lists). A release counts for a version when its tag holds that version
(`v1.2.0`, `1.2.0`); drafts do not count.

When no repository is known (a plugin only on Decky's CDN and in no other list), the window says the source gives no
notes; when the release is there without text, or not there, it says the author published none.

## Untrusted text

The text is the author's: it is shown as plain text (no links, no pictures), only strings are kept, each
release's text is cut at 20,000 characters and its title at 200. Its Markdown marks are taken out and their text stays
(`plainNote`): headings, `**bold**`, inline code, links (their text), list marks as `•`; code blocks stay as written.

## Code

`releaseNotes` in `frontend/src/sources/sources.ts` (tests in `tests/sources.test.ts`), `getReleaseNotes` in
`frontend/src/store.tsx`, the windows in `frontend/src/components/modals/WhatsNew.tsx`. Long text scrolls in
`ScrollText` (the right stick does not scroll it: [report.md](report.md)).
