# Releases: beta and stable

DeckyReloaded has two channels, chosen in Settings → General → Update channel:

- **Stable** gets only releases that went through the beta first.
- **Beta** gets every new version early, for people who want to try it and report problems.

Switching from Beta to Stable offers to go back to the newest stable release when it is older than the installed beta;
nothing goes back without asking.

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
