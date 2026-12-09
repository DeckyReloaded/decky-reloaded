# Changelog

All notable changes to DeckyReloaded, newest first.

## [Unreleased]

## [0.1.0] - 2026-12-09

### ✨ Added

**Loader**
- Runs Decky Loader plugins unchanged, from the usual `~/homebrew` folders.
- Built on Decky Loader 3.3.1 and works with the stable Steam client; Steam beta clients are not supported yet.

**Install**
- One-line installer and a desktop launcher. Without an admin password it offers a temporary one (`Decky!`) and
  removes it when it is done.
- Switching from Decky Loader keeps Decky's folder untouched as `~/homebrew-decky`; DeckyReloaded works on a copy.
- Going back to Decky Loader restores it as it was; DeckyReloaded's plugins and settings wait in `~/homebrew-reloaded`.
- If DeckyReloaded does not start after installing, Decky Loader comes back by itself.

**Store**
- Plugin sources: DeckyReloaded's list and DeckyHub by default, any other source (also in Decky store format) by URL.
- Plugin cards show the source, whether the author used AI, and a warning when a download has no checksum.
- DeckyHub releases are remembered for an hour, also across restarts, so GitHub's limit of 60 checks per hour is
  rarely reached; when it is, the store says when to try again.

**Updates**
- A banner above the plugin list when a new DeckyReloaded version is out; automatic checks and the banner can be
  turned off.
- Loader updates are checked against their SHA-256 checksum before they are installed.

**Translations**
- Polish translation completed.

### 🔧 Changed
- **Store:** plugin sources replace the store channel setting; a custom store URL set before stays as a source.

### 🐛 Fixed
- Plugins could miss their `_unload` and be killed after 5 seconds when the loader stopped; they now stop cleanly.
