# Security

DeckyReloaded runs as root and installs and runs plugins written by other people, so security problems matter. Thank you
for reporting them.

## Reporting a vulnerability

Please report it privately: on this repository's **Security** tab, choose **Report a vulnerability**. Do not open a public
issue or discussion for it.

Say what can be done, by whom (another user on the device, a web page, a plugin, someone on the network) and how to
reproduce it. A first answer comes within a week. A confirmed problem is fixed in a release, and the report is published
with the fix, with credit if you want it.

## Supported versions

Only the newest stable release and the newest beta get security fixes. Updating is the fix: the panel offers it in
Settings → General, or run `bash decky-reloaded.sh install`.

## What is in scope

- The core and its routes on `127.0.0.1:1337`, the installer `decky-reloaded.sh`, updates of DeckyReloaded and of plugins,
  the install window, backups, and anything that lets a user or a plugin get more access than it was given.
- How DeckyReloaded treats data from the network (plugin lists, releases, the block list) and plugin ZIP files.

Plugins themselves are out of scope: report a problem in a plugin to its author. A plugin that asks for root can do
anything on the device; DeckyReloaded shows that before installing and cannot limit it afterwards.

The threat model, what DeckyReloaded protects against and what it does not: [docs/security.md](docs/security.md).
