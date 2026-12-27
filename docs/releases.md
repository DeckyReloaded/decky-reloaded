# Releases: beta and stable

DeckyReloaded has two channels, chosen in Settings → General → Update channel:

- **Stable** gets only releases that went through the beta first.
- **Beta** gets every new version early, for people who want to try it and report problems.

Switching from Beta to Stable offers to go back to the newest stable release when it is older than the installed beta;
nothing goes back without asking.

Updates are installed when you say so. The one exception: when DeckyReloaded's panel does not work after a Steam update, it
says so in Game Mode and installs a newer release of your channel by itself once no game runs, each version once. The release is
checked and goes back by itself like any other. It never does this with automatic update checks turned off.

## What is tested when

Unchanged Decky Loader is always its newest stable release at the time of the test; the build says which one
(`DECKY_VERSION`).

- **On every change:** the contract test (`tests/compat`, small plugins made for it) compares DeckyReloaded with unchanged
  Decky Loader, before the commit (`scripts/dev/check.sh`) and in CI.
- **Before the first beta, 1.0.0-pre.1, and before every stable release:** the full compatibility test with every plugin of
  the plugin lists ([full-compat-test](design/full-compat-test.md)). What it found is in
  [known differences](compat/known-differences.md).

## When a beta becomes stable

A version is released as stable only when all of these hold:

1. The full compatibility test passes: every plugin of the plugin lists, sandboxed, behaves the same on DeckyReloaded as on
   unchanged Decky Loader ([full-compat-test](design/full-compat-test.md)). It ends with `IDENTICAL`: the differences made
   on purpose are listed, per plugin and field, in `tests/compat/known-differences.json`, and any other one fails it. The panels of the plugins
   also open on a device.
2. It was tested on an x86_64 handheld with SteamOS (Lenovo Legion Go 2) and an ARM64 handheld (AYN Odin 3 with Armada).
3. It was on the beta channel for several days.
4. No open report blocks it: a crash of Steam's interface, a plugin that works on Decky Loader but not here, lost settings,
   or a security problem.

Before the full test, `tests/compat/plugin_list.py` pins the plugins' newest releases, so it tests what people install.

## Version numbers

`MAJOR.MINOR.PATCH`; a beta is `MAJOR.MINOR.PATCH-pre.N`, and the stable release is the last beta with the `-pre.N`
removed, from the same code. The stable channel never takes a `-pre` release. Every release is signed
([installer](design/installer.md#signed-releases)). 1.x keeps everything Decky Loader plugins use.

## Making a release

The Release workflow builds a draft, only from `main` and only for a tag that does not exist yet; with `none` it only builds.
`scripts/sign-release.sh` then signs the draft offline and publishes it, and GitHub makes the tag at that moment. A spare key
covers the loss of the first one, not its theft ([installer](design/installer.md#signed-releases)).

When `crates/drl-plugin` changed since its last version on crates.io, raise the `version` in its `Cargo.toml` (and in
`Cargo.lock`) before the release, and run `cargo publish -p drl-plugin` from the released commit. crates.io never takes the
same version twice.

After a release, renew the [wiki](https://github.com/DeckyReloaded/decky-reloaded/wiki):
`python scripts/dev/wiki.py <clone of decky-reloaded.wiki.git>`, then commit and push that clone.

## Release notes

A release's notes are its section of [CHANGELOG.md](../CHANGELOG.md). Every beta of a version takes that version's
section: `1.0.0-pre.1`, `1.0.0-pre.2` and `1.0.0` all use `## [1.0.0]`. Its date (`YYYY-MM-DD` until then) is set on the
day of the release. A list "New in 1.0.0-pre.N" at its top says what changed since the beta before; these lists are
removed for the stable release.

## Until the first stable release

README.md, CHANGELOG.md, docs/wiki/Installation.md and docs/troubleshooting.md link the installer of `v1.0.0-pre.1`:
`releases/latest` finds only stable releases. Its `install` runs the installer of the newest release in place of itself
([installer](design/installer.md#the-installer-script)), so the link stays good for installing. Its other commands stay those of
`v1.0.0-pre.1`: for them, name the copy on the device, `/var/lib/decky-reloaded/app/decky-reloaded.sh`.

For 1.0.0, switch those links to `releases/latest/download/decky-reloaded.sh`; the Release workflow refuses a stable
release while any of them (CHANGELOG.md: the version's section) still links a beta's installer. It checks only the links. By
hand, also take out what is true only until then: "Status: public beta, a test version…" in README.md, "Until 1.0.0 every
release is a beta…" in README.md and docs/wiki/Installation.md, and this section. Do it on the day of the release:
`releases/latest` answers 404 until 1.0.0 is published.
