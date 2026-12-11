# Connecting to GitHub

Part 7 of stage 1c. Status: built, decisions at the end (owner, 2026-12-11). The connection is optional (owner, 2026-12-09).

## Why

GitHub answers 60 questions an hour per address when nobody is signed in, and 5000 an hour per user when somebody is. The store asks one
question for each plugin of DeckyHub whose newest version it needs. The 60 are shared by everything in the house: other consoles, other
plugins that ask GitHub themselves, other programs. On the owner's Legion they run out just from restarting the loader a few times.

It does not help plugins that ask GitHub on their own: they do not get the connection.

## What the user sees

On the page "Sources", a section "GitHub":

- Not connected: one sentence about what it is for, and `Connect`.
- `Connect` opens a window: a QR code of `github.com/login/device`, the code of 8 characters, how long it is still valid, and "Waiting for
  your approval…". The user opens the page on a phone or a computer, signs in there and types the code. The window closes by itself.
- Connected: `Connected as X`, how many questions are left this hour, and `Disconnect`.

The store has `Connect GitHub` too, in the line with search and sorting, all the time and not only when the limit is reached (owner,
2026-12-11). It is gone once connected; `Disconnect` is on the page "Sources". The message about the limit points to it.

The password is never typed on the console, and DeckyReloaded never sees it.

## What the connection may do

Nothing beyond what everybody sees. GitHub's "device flow" is asked for no permissions at all, which means reading public information. It
cannot write, star, or see private repositories.

## Where the token is kept

- Only in the core, in `/var/lib/decky-reloaded/github.json`, owner root, mode 0600. The panel never gets it: it shares its page with the
  plugins. The panel gets the account's name and the number of questions left.
- It is sent only to `https://api.github.com`, also after a redirect, and never written to the log.
- A plugin with root can read every file of the system, this one too. Other programs on the device can become root through the loader's
  open token. They would get what is public anyway, the account's name, and the right to use up the 5000 questions.

## How it works

| Route | What |
|---|---|
| `drl/github` | the name, the questions left, or the code being waited for |
| `drl/github_connect` | asks GitHub for a code; the core then asks every 5 s (or as GitHub says) whether it was approved, for up to 15 min |
| `drl/github_cancel` | stops waiting |
| `drl/github_disconnect` | forgets the token and cancels it at GitHub |
| `drl/github_releases` (owner/name, ETag) | the releases of a repository, with the status and the limit |

The event `drl/github` tells the panel when something changed.

- The store's questions go through the last one, with or without a connection. The panel keeps its own memory of the answers, as today.
- The core's own questions (updates of the loader) use the token as well.
- GitHub refuses the token (401: revoked, or unused for a year): the core forgets it, asks again without it, and the page says "Not connected".
- The repository's name is checked before it becomes part of an address.
- A token that comes after the user closed the window is cancelled at GitHub at once.
- The QR code is always the same address, so it is a fixed drawing and needs no library.

## The application at GitHub

The organization `DeckyReloaded` has an OAuth App since 2026-12-11, with Device Flow on and tokens that do not expire. The result is a public number (client ID), which
is in the code. No secret is made or needed.

GitHub's rule from its documentation (read 2026-12-11): an application registered from **2027-01-05** on only gets tokens for 8 hours, which
have to be exchanged for new ones all the time. One registered before that gets a token that stays valid as long as it is used once a year.
This one was registered before that day. Another one, registered later, would also need the exchange in the core.

## Tests

- Against a server in the test that plays GitHub: approved, refused, expired, "slow down", 401 later, limit reached, a redirect to another
  host does not get the token, a wrong repository name.
- On the Legion: the whole way with the owner's approval on a phone, disconnecting, the store with and without it.

## Decisions (owner, 2026-12-11)

1. The section on the page "Sources" and the window with the code. The button is always there, not only after the limit is reached.
2. No field for a token of one's own: such a token often has wide permissions and has to be typed on the console.
3. `Disconnect` also cancels the token at GitHub (`POST /credentials/revoke`), which tells the user about it.
