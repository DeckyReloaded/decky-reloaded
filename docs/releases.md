# Releases: beta and stable

DeckyReloaded has two channels, chosen in Settings → General → Update channel:

- **Stable** gets only releases that went through the beta first.
- **Beta** gets every new version early, for people who want to try it and report problems.

Switching from Beta to Stable offers to go back to the newest stable release when it is older than the installed beta;
nothing goes back without asking.

## What is tested when

- **On every change:** the contract test (`tests/compat`, six small plugins) compares DeckyReloaded with unchanged Decky
  Loader in CI.
- **Before the first beta, 1.0.0-rc.1, and before every stable release:** the full compatibility test with every plugin of
  the plugin lists ([full-compat-test](design/full-compat-test.md)). What it found is in
  [known differences](compat/known-differences.md).

## When a beta becomes stable

A version is released as stable only when all of these hold:

1. The full compatibility test passes: every plugin of the plugin lists, sandboxed, behaves the same on DeckyReloaded as on
   unchanged Decky Loader ([full-compat-test](design/full-compat-test.md)), and the panels of the plugins open on a device.
2. It was tested on an x86_64 handheld with SteamOS (Lenovo Legion Go 2) and an ARM64 handheld (AYN Odin 3 with Armada).
3. It was on the beta channel for several days.
4. No open report blocks it: a crash of Steam's interface, a plugin that works on Decky Loader but not here, lost settings,
   or a security problem.

## Version numbers

`MAJOR.MINOR.PATCH`; a beta is `MAJOR.MINOR.PATCH-rc.N`, and the stable release is the last beta with the `-rc.N`
removed, from the same code. The stable channel never takes an `-rc` release. Every release is signed
([installer](design/installer.md#signed-releases)). 1.x keeps everything Decky Loader plugins use.

## Release notes

A release's notes are its section of [CHANGELOG.md](../CHANGELOG.md). Every beta of a version takes that version's
section: `1.0.0-rc.1`, `1.0.0-rc.2` and `1.0.0` all use `## [1.0.0]`. Its date (`YYYY-MM-DD` until then) is set on the
day of the release.

## Until the first stable release

README.md, CHANGELOG.md, docs/wiki/Installation.md, docs/wiki/Going-back-to-Decky-Loader.md and
docs/troubleshooting.md link the installer of `v1.0.0-rc.1`: `releases/latest` finds only stable releases. That
installer runs the installer of the newest release in place of itself ([installer](design/installer.md#the-installer-script)), so the link stays good. For
1.0.0, switch those links to `releases/latest/download/decky-reloaded.sh`; the Release workflow refuses a stable
release while any of them (CHANGELOG.md: the version's section) still links a beta's installer.
