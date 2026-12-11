## What's this?

`steamfixes` contains fixes and workarounds for things Valve has broken that cause DeckyReloaded issues.

## Current fixes:

- `socket.ts`: the core closes Steam's debugging port when Steam starts to shut down, else the next Steam cannot open it.
