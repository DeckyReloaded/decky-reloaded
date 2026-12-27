# Plugin list format, version 1

DeckyReloaded reads plugin lists in three formats: the Decky store API, the DeckyHub registry, and this one. DeckyReloaded itself
keeps no list of its own; this format is for anyone who hosts a list, and for a plugin that names where its updates come from, in
`plugin.json` (any plugin, Python or Rust): `"decky_reloaded": {"updates": "https://example.org/plugins.json"}`. Only the entry with the plugin's name counts then.

The format is open: any loader or tool may read it, and anyone may host a list in it.

## Top level

```json
{
  "format": "decky-reloaded-list",
  "version": 1,
  "generated": "2026-12-09T11:00:00Z",
  "plugins": [ ... ]
}
```

| Field | Type | Meaning |
|---|---|---|
| `format` | string | Always `decky-reloaded-list`. |
| `version` | number | Format version. A reader must refuse a version it does not know. New optional fields do not change the version. |
| `generated` | string | Build time, ISO 8601 UTC. |
| `plugins` | array | Plugin entries, sorted by name (case-insensitive), then by `id`. |

## Plugin entry

An entry is a superset of the `StorePlugin` object of the official Decky store API, so code that
reads that store can read this list. Readers must ignore fields they do not know.
An entry needs `name` and at least one version with `name` and `artifact`; DeckyReloaded leaves out an entry without them.

Fields shared with the Decky store:

| Field | Type | Meaning |
|---|---|---|
| `id` | number or string | Stable id, see below. |
| `name` | string | `name` from the plugin's `plugin.json`. |
| `author` | string | `author` from `plugin.json`. |
| `description` | string | Usually `publish.description` in `plugin.json`, else `""`. |
| `tags` | string[] | Usually `publish.tags` in `plugin.json`. Sorted, no duplicates. |
| `image_url` | string | Usually `publish.image` in `plugin.json`, else `""`. |
| `versions` | array | Newest first, at most 5. See below. |
| `downloads` | number | Optional. How often it was downloaded; the store sorts by it. |
| `updated` | string | Optional. When the newest version was published, ISO 8601 UTC; the store sorts by it. |

Extra fields:

| Field | Type | Meaning |
|---|---|---|
| `repo` | string | GitHub repository, `owner/name`. |
| `ai` | string | `yes`, `no` or `partly`: whether AI tools wrote a substantial part of the plugin, as stated by the author. Informative only. |
| `license` | string or null | SPDX id reported by GitHub for the repository, `null` if unknown. |
| `root` | bool | `true` if `flags` in `plugin.json` contains `root` (the plugin's backend runs as root). |
| `api_version` | number or null | `api_version` from `plugin.json`. |
| `arch` | string[] | CPU architectures of the ELF binaries in the newest ZIP (`x86_64`, `aarch64`, `x86`, `arm`, `riscv`, or `elf-0x..` for others). Empty means no bundled binaries, so any architecture. |

`root`, `api_version` and `arch` describe the newest version.

### Version entry

| Field | Type | Meaning |
|---|---|---|
| `name` | string | Plugin version. For the newest version: `version` from the ZIP's `package.json` (else from `plugin.json`); for older versions: the release tag without a leading `v`. |
| `hash` | string | SHA-256 of the ZIP, lowercase hex. Loaders must check it before installing. |
| `artifact` | string | Download URL of the ZIP (a GitHub release asset). |
| `created` | string | Release publish time, ISO 8601 UTC. |

### id

A number or a text, unique in the list and the same from one build to the next. A number must fit a JavaScript number (below
2^53).
