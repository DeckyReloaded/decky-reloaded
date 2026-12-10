// Plugin sources: list formats, merging and DeckyHub release selection.
// Pure code (no Steam, no backend) so it can be tested with plain Node.
// Everything read from a source is untrusted: only typed, validated fields are kept.

export interface StorePluginVersion {
  name: string;
  hash: string;
  artifact: string | undefined | null;
  // URL of the list it was found in, remembered by the core with the installed plugin
  source?: string;
}

export interface StorePlugin {
  id: number | string;
  name: string;
  versions: StorePluginVersion[];
  author: string;
  description: string;
  tags: string[];
  image_url: string;
}

export type AiUse = 'yes' | 'no' | 'partly';

export interface HubAsset {
  repo: string;
  tagInclude: string;
  include: string[];
  exclude: string[];
}

export interface SourcePlugin extends StorePlugin {
  source: string;
  aliases: string[];
  root: boolean;
  ai?: AiUse;
  hub?: HubAsset;
  downloads?: number;
  updated?: string;
}

export type SourceFormat = 'decky-store' | 'decky-reloaded-list' | 'deckyhub';

export interface SourceEntry {
  url: string;
  enabled: boolean;
  builtin?: boolean;
  legacy?: boolean;
}

export const DECKY_RELOADED_LIST_URL = 'https://raw.githubusercontent.com/DeckyReloaded/plugin-list/list/plugins.json';
export const DECKYHUB_URL = 'https://raw.githubusercontent.com/mazillka/deckyhub-registry/main/registry/apps.json';
export const DECKY_EXTENDED_URL = 'https://decky-extended-plugins.beallio.com/plugins.json';

export const DEFAULT_SOURCES: { url: string; name: string }[] = [
  { url: DECKY_RELOADED_LIST_URL, name: 'DeckyReloaded' },
  { url: DECKYHUB_URL, name: 'DeckyHub' },
  { url: DECKY_EXTENDED_URL, name: 'Decky Extended' },
];

const LEGACY_CUSTOM_STORE = 2;

export function isHttpUrl(value: unknown): value is string {
  if (typeof value !== 'string') return false;
  try {
    const url = new URL(value);
    return url.protocol === 'https:' || url.protocol === 'http:';
  } catch {
    return false;
  }
}

function str(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === 'string') : [];
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function sha256(value: unknown): string {
  const hash = str(value).trim().toLowerCase();
  return /^[0-9a-f]{64}$/.test(hash) ? hash : '';
}

export function nameKey(name: string): string {
  return name.trim().toLowerCase();
}

// Display name of a source: built-in name or the host of its URL.
export function sourceLabel(url: string): string {
  const builtin = DEFAULT_SOURCES.find((s) => s.url === url);
  if (builtin) return builtin.name;
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

// Saved `sources` setting + legacy `store`/`store-url` settings -> ordered source list.
export function resolveSources(stored: unknown, legacyStore: unknown, legacyUrl: unknown): SourceEntry[] {
  const list: SourceEntry[] = [];
  const has = (url: string) => list.some((s) => s.url === url);
  for (const entry of Array.isArray(stored) ? stored : []) {
    if (!isObject(entry) || !isHttpUrl(entry.url) || has(entry.url)) continue;
    list.push({ url: entry.url, enabled: entry.enabled !== false });
  }
  for (const def of DEFAULT_SOURCES) if (!has(def.url)) list.push({ url: def.url, enabled: true });
  for (const s of list) if (DEFAULT_SOURCES.some((d) => d.url === s.url)) s.builtin = true;
  if (Number(legacyStore) === LEGACY_CUSTOM_STORE && isHttpUrl(legacyUrl) && !has(legacyUrl)) {
    list.push({ url: legacyUrl, enabled: true, legacy: true });
  }
  return list;
}

// What goes back into the `sources` setting (the legacy entry lives in `store-url`).
export function sourcesToSetting(list: SourceEntry[]): { url: string; enabled: boolean }[] {
  return list.filter((s) => !s.legacy).map(({ url, enabled }) => ({ url, enabled }));
}

export function detectFormat(data: unknown): SourceFormat | null {
  if (Array.isArray(data)) return 'decky-store';
  if (!isObject(data)) return null;
  if (data.format === 'decky-reloaded-list' && Array.isArray(data.plugins)) return 'decky-reloaded-list';
  if (data.schemaVersion !== undefined && Array.isArray(data.apps)) return 'deckyhub';
  return null;
}

function parseVersions(value: unknown): StorePluginVersion[] {
  const versions: StorePluginVersion[] = [];
  for (const v of Array.isArray(value) ? value : []) {
    if (!isObject(v) || !str(v.name)) continue;
    const hash = sha256(v.hash);
    const artifact = v.artifact;
    if (artifact === null || artifact === undefined) {
      // Decky store: the ZIP is on its CDN, addressed by the hash.
      if (hash) versions.push({ name: v.name as string, hash, artifact: null });
    } else if (isHttpUrl(artifact)) {
      versions.push({ name: v.name as string, hash, artifact });
    }
  }
  return versions;
}

function parseAi(value: unknown): AiUse | undefined {
  if (value === true) return 'yes';
  if (value === false) return 'no';
  const ai = str(value).toLowerCase();
  return ai === 'yes' || ai === 'no' || ai === 'partly' ? ai : undefined;
}

function parseStorePlugin(p: unknown, source: string): SourcePlugin | null {
  if (!isObject(p) || !str(p.name).trim()) return null;
  const tags = strings(p.tags);
  const plugin: SourcePlugin = {
    id: typeof p.id === 'number' || typeof p.id === 'string' ? p.id : str(p.name),
    name: str(p.name),
    versions: parseVersions(p.versions),
    author: str(p.author),
    description: str(p.description),
    tags,
    image_url: isHttpUrl(p.image_url) ? p.image_url : '',
    source,
    aliases: [],
    root: p.root === true || tags.includes('root'),
  };
  const ai = parseAi(p.ai);
  if (ai) plugin.ai = ai;
  if (typeof p.downloads === 'number') plugin.downloads = p.downloads;
  if (str(p.updated)) plugin.updated = str(p.updated);
  return plugin.versions.length > 0 ? plugin : null;
}

// owner/name; segments of only dots would change the API path.
const REPO_RE = /^(?!\.+\/)[\w.-]+\/(?!\.+$)[\w.-]+$/;

function parseHubApp(app: unknown, source: string): SourcePlugin | null {
  if (!isObject(app) || !str(app.name).trim() || !REPO_RE.test(str(app.repo))) return null;
  const repo = str(app.repo);
  const names = isObject(app.detect) ? strings(app.detect.names).filter((n) => n.trim()) : [];
  const asset = isObject(app.asset) ? app.asset : {};
  return {
    id: str(app.id) || str(app.name),
    // One detected name is the plugin.json name; with several the real one is only known from the ZIP.
    name: names.length === 1 ? names[0] : str(app.name),
    versions: [],
    author: repo.split('/')[0],
    description: str(app.description),
    tags: str(app.category) ? [str(app.category)] : [],
    image_url: '',
    source,
    aliases: names,
    root: false,
    hub: {
      repo,
      tagInclude: str(app.releaseTagInclude),
      include: strings(asset.include),
      exclude: strings(asset.exclude),
    },
  };
}

// Parses a downloaded source; throws when the content is not a known format.
export function parseSource(data: unknown, source: string): SourcePlugin[] {
  const format = detectFormat(data);
  let items: unknown[];
  let parse: (item: unknown, source: string) => SourcePlugin | null;
  if (format === 'decky-store') {
    items = data as unknown[];
    parse = parseStorePlugin;
  } else if (format === 'decky-reloaded-list') {
    items = (data as { plugins: unknown[] }).plugins;
    parse = parseStorePlugin;
  } else if (format === 'deckyhub') {
    items = (data as { apps: unknown[] }).apps;
    parse = parseHubApp;
  } else {
    throw new Error('Unknown plugin list format');
  }
  return items.map((item) => parse(item, source)).filter((p): p is SourcePlugin => p !== null);
}

function keys(plugin: SourcePlugin): string[] {
  return [plugin.name, ...plugin.aliases].map(nameKey);
}

// Lists in the user's source order; a plugin already listed by an earlier source is skipped.
export function mergePlugins(lists: SourcePlugin[][]): SourcePlugin[] {
  const seen = new Set<string>();
  const merged: SourcePlugin[] = [];
  for (const list of lists) {
    for (const plugin of list) {
      const k = keys(plugin);
      if (k.some((key) => seen.has(key))) continue;
      k.forEach((key) => seen.add(key));
      merged.push(plugin);
    }
  }
  return merged;
}

export function findSourcePlugin(plugins: SourcePlugin[], installedName: string): SourcePlugin | undefined {
  const key = nameKey(installedName);
  return plugins.find((p) => keys(p).includes(key));
}

export function sortPlugins(plugins: SourcePlugin[], by: string | null, direction: string | null): SourcePlugin[] {
  if (!by) return plugins;
  const num = (p: SourcePlugin) => (by === 'downloads' ? p.downloads ?? 0 : Date.parse(p.updated ?? '') || 0);
  const sign = direction === 'desc' ? -1 : 1;
  return [...plugins].sort(
    (a, b) =>
      sign * (by === 'name' ? a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }) : num(a) - num(b)),
  );
}

// "v1.2.3", "plugin-v1.2.3" -> "1.2.3"
export function versionFromTag(tag: string): string {
  return tag.match(/\d+(?:\.\d+)+(?:-[0-9A-Za-z.-]+)?/)?.[0] ?? tag;
}

// Picks the release and ZIP of a DeckyHub app from a GitHub /releases response.
export function selectHubRelease(releases: unknown, hub: HubAsset): StorePluginVersion | null {
  const candidates: { version: StorePluginVersion; prerelease: boolean; date: number }[] = [];
  for (const r of Array.isArray(releases) ? releases : []) {
    if (!isObject(r) || r.draft === true || !str(r.tag_name)) continue;
    if (hub.tagInclude && !str(r.tag_name).includes(hub.tagInclude)) continue;
    const asset = (Array.isArray(r.assets) ? r.assets : []).find((a: unknown) => {
      if (!isObject(a) || !isHttpUrl(a.browser_download_url)) return false;
      const name = str(a.name).toLowerCase();
      return (
        hub.include.every((s) => name.includes(s.toLowerCase())) &&
        !hub.exclude.some((s) => name.includes(s.toLowerCase()))
      );
    }) as Record<string, unknown> | undefined;
    if (!asset) continue;
    const digest = str(asset.digest);
    candidates.push({
      version: {
        name: str(r.tag_name),
        hash: digest.startsWith('sha256:') ? sha256(digest.slice(7)) : '',
        artifact: asset.browser_download_url as string,
      },
      prerelease: r.prerelease === true,
      date: Date.parse(str(r.published_at) || str(r.created_at)) || 0,
    });
  }
  candidates.sort((a, b) => Number(a.prerelease) - Number(b.prerelease) || b.date - a.date);
  return candidates[0]?.version ?? null;
}

// DeckyHub releases from the GitHub API, which allows 60 unauthenticated requests per hour per IP.
// Results are kept across loader restarts; a stale one is revalidated with its ETag and used when the limit is hit.

export const RELEASE_FRESH_MS = 60 * 60 * 1000;
export const RELEASE_STORAGE_KEY = 'drl-hub-releases';

interface CachedRelease {
  time: number;
  etag: string | null;
  version: StorePluginVersion | null;
}

export class GithubRateLimitError extends Error {
  readonly resetAt: Date | null;
  constructor(resetAt: Date | null) {
    super('GitHub API rate limit reached');
    this.resetAt = resetAt;
    this.name = 'GithubRateLimitError';
  }
}

export class ReleaseRequestError extends Error {
  readonly status: number;
  constructor(status: number) {
    super(`GitHub releases request failed (HTTP ${status})`);
    this.status = status;
    this.name = 'ReleaseRequestError';
  }
}

export interface ReleaseDeps {
  fetch: (url: string, init: { headers: Record<string, string> }) => Promise<Response>;
  storage: Pick<Storage, 'getItem' | 'setItem'>;
  now: () => number;
}

function load(storage: ReleaseDeps['storage']): Record<string, CachedRelease> {
  try {
    const data = JSON.parse(storage.getItem(RELEASE_STORAGE_KEY) ?? '{}');
    return data && typeof data === 'object' && !Array.isArray(data) ? data : {};
  } catch {
    return {};
  }
}

function save(storage: ReleaseDeps['storage'], key: string, entry: CachedRelease) {
  const all = load(storage);
  all[key] = entry;
  try {
    storage.setItem(RELEASE_STORAGE_KEY, JSON.stringify(all));
  } catch {
    // A full or unavailable storage only costs another request next time.
  }
}

function isRateLimited(response: Response): boolean {
  return response.status === 429 || (response.status === 403 && response.headers.get('x-ratelimit-remaining') === '0');
}

function resetTime(response: Response): Date | null {
  const reset = Number(response.headers.get('x-ratelimit-reset'));
  return reset > 0 ? new Date(reset * 1000) : null;
}

export async function fetchHubRelease(hub: HubAsset, deps: ReleaseDeps): Promise<StorePluginVersion | null> {
  const key = JSON.stringify(hub);
  const cached = load(deps.storage)[key];
  if (cached && deps.now() - cached.time < RELEASE_FRESH_MS) return cached.version;

  const headers: Record<string, string> = { Accept: 'application/vnd.github+json' };
  if (cached?.etag) headers['If-None-Match'] = cached.etag;
  const response = await deps.fetch(`https://api.github.com/repos/${hub.repo}/releases?per_page=30`, { headers });

  if (response.status === 304 && cached) {
    save(deps.storage, key, { ...cached, time: deps.now() });
    return cached.version;
  }
  if (isRateLimited(response)) {
    if (cached) return cached.version;
    throw new GithubRateLimitError(resetTime(response));
  }
  if (!response.ok) throw new ReleaseRequestError(response.status);
  const version = selectHubRelease(await response.json(), hub);
  save(deps.storage, key, { time: deps.now(), etag: response.headers.get('etag'), version });
  return version;
}
