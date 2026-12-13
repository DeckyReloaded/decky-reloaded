# How the project is run

DeckyReloaded is maintained by Rayek ([@Rayekkk](https://github.com/Rayekkk)), who decides what goes in and makes the
releases. More maintainers are welcome, especially for the Rust core and security: if you want to help, say so in
GitHub Discussions.

## Promises that do not change

- **Everything that works on Decky Loader works on DeckyReloaded:** plugins, their settings, folders and APIs. A change
  that breaks this is a bug.
- **Going back to Decky Loader is always possible** and leaves Decky Loader as it was.
- **No telemetry.** DeckyReloaded sends nothing about you or your device anywhere.
- **No central store.** DeckyReloaded keeps no plugin list of its own; you choose the sources.

## Decisions

Proposals and questions go to GitHub Discussions; bugs and concrete feature requests to issues. A change visible to
users is decided by the maintainer before it is merged. The plan, decisions and their reasons are written down in the
pull requests and in [CHANGELOG.md](CHANGELOG.md).

## Pull requests

- One topic per pull request, with tests for what changed (see [README](README.md#development)).
- Test it on a real handheld when it touches the panel, the installer or the plugin host, and say on which.
- Code is GPL-2.0 (the panel library LGPL-2.1); by opening a pull request you agree to that license for your change.
- Using AI tools is fine. You are responsible for what you submit and for having tested it.

## Releases

How a version gets from beta to stable: [docs/releases.md](docs/releases.md).

## Conduct

Be kind and assume good intent. The maintainers may remove comments and block people who harass others.
