# How the project is run

I maintain DeckyReloaded ([@Rayekkk](https://github.com/Rayekkk)): I decide what goes in and make the releases.

## Promises that do not change

- **Everything that works on Decky Loader works on DeckyReloaded:** plugins, their settings, folders and APIs. A change
  that breaks this is a bug.
- **Going back to Decky Loader is always possible** and leaves Decky Loader as it was.
- **No telemetry.** DeckyReloaded sends nothing about you or your device anywhere.
- **No central store.** DeckyReloaded keeps no plugin list of its own; you choose the sources.

## Decisions

Proposals and questions go to GitHub Discussions; bugs and concrete feature requests to issues. I decide on every
change visible to users before it is merged. Decisions and their reasons are written down in the
[design documents](docs/design/) and, for changes in Decky Loader, in [docs/upstream.md](docs/upstream.md); what changed is in
[CHANGELOG.md](CHANGELOG.md).

## Pull requests

- One topic per pull request, with tests for what changed (see [building and testing](docs/development.md)).
- Test it on a real handheld when it touches the panel, the installer or the plugin host, and say on which.
- Code is GPL-2.0, except `crates/drl-plugin` and `examples/rust-plugin` (MIT or Apache-2.0) and the panel library (LGPL-2.1);
  by opening a pull request you agree to the license of the part you change.
- Using AI tools is fine. You are responsible for what you submit and for having tested it.

## Releases

How a version gets from beta to stable: [docs/releases.md](docs/releases.md).

## Conduct

Be kind and assume good intent. I may remove comments and block people who harass others.
