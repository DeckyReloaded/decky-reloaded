// Plugin sources: list formats, merging and DeckyHub release selection.
// Pure code (no Steam, no backend) so it can be tested with plain Node.
// Everything read from a source is untrusted: only typed, validated fields are kept.

import { compare, validate } from 'compare-versions';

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
  only?: boolean; // a release where several files fit is left out, instead of taking the first
  stable?: boolean; // no prerelease, also when there is nothing else
}

// owner/name of an update source that is a repository; the core writes those always in this way.
export function repoOfSource(url: string | null | undefined): string | undefined {
  return url?.match(/^https:\/\/github\.com\/([\w.-]+\/[\w.-]+)$/)?.[1];
}

export interface SourcePlugin extends StorePlugin {
  source: string;
  aliases: string[];
  root: boolean;
  ai?: AiUse;
  hub?: HubAsset;
  hubRepo?: string; // the repository's name now, when its last release said so; the list may know an older one
  downloads?: number;
  updated?: string;
  category?: string; // only DeckyHub has them
}

export type SourceFormat = 'decky-store' | 'decky-reloaded-list' | 'deckyhub';

export interface SourceEntry {
  url: string;
  enabled: boolean;
  builtin?: boolean;
  legacy?: boolean;
}

export const DECKYHUB_URL = 'https://raw.githubusercontent.com/mazillka/deckyhub-registry/main/registry/apps.json';
// The releases of DeckyHub's plugins as GitHub's API answers them, without the notes; DeckyHub builds it every hour.
export const DECKYHUB_RELEASES_URL =
  'https://raw.githubusercontent.com/mazillka/deckyhub-registry/release-index/releases-lite.json';
export const DECKY_EXTENDED_URL = 'https://decky-extended-plugins.beallio.com/plugins.json';
export const DECKY_STORE_URL = 'https://plugins.deckbrew.xyz/plugins';

export const DEFAULT_SOURCES: { url: string; name: string; enabled: boolean }[] = [
  { url: DECKYHUB_URL, name: 'DeckyHub', enabled: true },
  { url: DECKY_EXTENDED_URL, name: 'Decky Extended', enabled: true },
  { url: DECKY_STORE_URL, name: 'Decky Loader', enabled: false },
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

// Display name of a source: built-in name, the repository a plugin names, or the host of its URL.
export function sourceLabel(url: string): string {
  const builtin = DEFAULT_SOURCES.find((s) => s.url === url);
  if (builtin) return builtin.name;
  const repo = repoOfSource(url);
  if (repo) return `github.com/${repo}`;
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
  for (const def of DEFAULT_SOURCES) if (!has(def.url)) list.push({ url: def.url, enabled: def.enabled });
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
  if (data.format === 'decky-reloaded-list' && data.version === 1 && Array.isArray(data.plugins))
    return 'decky-reloaded-list';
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
    category: str(app.category) || undefined,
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

// owner/name of the GitHub repository a file is downloaded from. Only the address counts, not what a list says.
export function repoOfUrl(value: unknown): string | undefined {
  if (!isHttpUrl(value)) return undefined;
  const url = new URL(value); // also resolves `..`
  if (url.host !== 'github.com') return undefined;
  return url.pathname.match(/^\/([\w.-]+\/[\w.-]+)\/releases\/(?:latest\/)?download\//)?.[1];
}

// github.com/owner/name or the host of an address; nothing for a file on the device.
export function placeOfArtifact(artifact: string): string | undefined {
  const repo = repoOfUrl(artifact);
  if (repo) return `github.com/${repo}`;
  return isHttpUrl(artifact) ? new URL(artifact).host : undefined;
}

// A list can hold versions of two authors under one name, so the newest version decides.
export function pluginRepo(plugin: SourcePlugin): string | undefined {
  return plugin.hubRepo ?? plugin.hub?.repo ?? repoOfUrl(plugin.versions[0]?.artifact);
}

// An unknown repository differs from none.
export function reposDiffer(a: string | undefined, b: string | undefined): boolean {
  return !!a && !!b && a.toLowerCase() !== b.toLowerCase();
}

// Lists in the user's source order; a plugin already listed by an earlier source is skipped.
// `preferred`: entries that win over the order.
export function mergePlugins(lists: SourcePlugin[][], preferred: SourcePlugin[] = []): SourcePlugin[] {
  // A repository with several plugins in one list does not say which of them a plugin is.
  const shared = new Set<string>();
  for (const list of lists) {
    const inList = new Set<string>();
    for (const plugin of list) {
      const repo = pluginRepo(plugin)?.toLowerCase();
      if (repo) (inList.has(repo) ? shared : inList).add(repo);
    }
  }
  const byName = new Map<string, SourcePlugin[]>();
  const repos = new Set<string>();
  const merged: SourcePlugin[] = [];
  for (const plugin of [...preferred, ...lists.flat()]) {
    const repo = pluginRepo(plugin)?.toLowerCase();
    const names = keys(plugin);
    if (names.some((name) => byName.get(name)?.some((other) => !reposDiffer(repo, pluginRepo(other))))) continue;
    // shortcut: two lists with one plugin each of a shared repository count as the same plugin, compare file names when one does
    if (repo && !shared.has(repo) && repos.has(repo)) continue;
    for (const name of names) byName.set(name, [...(byName.get(name) ?? []), plugin]);
    if (repo) repos.add(repo);
    merged.push(plugin);
  }
  return merged;
}

// The entry of one list for an installed plugin: by name, or by its repository when the name is not there or another author's.
export function findSourcePlugin(
  plugins: SourcePlugin[],
  installedName: string,
  repo?: string,
): SourcePlugin | undefined {
  const key = nameKey(installedName);
  const named = plugins.find((p) => keys(p).includes(key));
  if (!repo || (named && !reposDiffer(repo, pluginRepo(named)))) return named;
  const sameRepo = plugins.filter((p) => pluginRepo(p)?.toLowerCase() === repo.toLowerCase());
  return sameRepo.length === 1 ? sameRepo[0] : named;
}

// What the core remembers of an installed plugin (`drl_plugin_origins` in loader.json).
export interface PluginOrigin {
  artifact: string;
  source: string; // URL of the list, '' for a ZIP or URL
  sha256?: string; // of the installed file
}

export function pluginOrigin(origins: unknown, name: string): PluginOrigin | undefined {
  const origin = isObject(origins) ? origins[name] : undefined;
  if (!isObject(origin) || !str(origin.artifact)) return undefined;
  const hash = sha256(origin.sha256);
  return { artifact: str(origin.artifact), source: str(origin.source), ...(hash && { sha256: hash }) };
}

// An enabled source in the user's order; `plugins` is null when it did not load.
export interface SourceList {
  url: string;
  plugins: SourcePlugin[] | null;
  own?: boolean; // only for one plugin, which names it itself: docs/design/plugin-updates.md
}

export type UpdateSource =
  // `moved`: the update comes from somewhere else than the installed plugin; `repo`: where that one is from, if known
  | { state: 'found'; plugin: SourcePlugin; repo?: string; moved: boolean }
  | { state: 'unavailable'; source: string }
  | { state: 'none' };

// The one source an installed plugin is updated from: docs/design/sources.md.
export function updateSource(name: string, origin: PluginOrigin | undefined, lists: SourceList[]): UpdateSource {
  const known = repoOfUrl(origin?.artifact);
  const own = lists.find((list) => list.url === origin?.source);
  if (own && !own.plugins) return { state: 'unavailable', source: own.url };

  let plugin = own?.plugins ? findSourcePlugin(own.plugins, name, known) : undefined;
  if (!plugin) {
    let otherAuthor: SourcePlugin | undefined;
    for (const list of lists) {
      if (!list.plugins) return { state: 'unavailable', source: list.url };
      const found = findSourcePlugin(list.plugins, name, known);
      if (!found) continue;
      if (list.own || !reposDiffer(known, pluginRepo(found))) {
        plugin = found;
        break;
      }
      otherAuthor ??= found;
    }
    plugin ??= otherAuthor;
  }
  if (!plugin) return { state: 'none' };

  let repo = known;
  if (!repo && pluginRepo(plugin)) {
    const result = installedRepo(name, origin, lists);
    if (result.state === 'unavailable') return result;
    repo = result.repo;
  }
  const fromFile = !!origin && !origin.source && !known;
  const named = lists.some((list) => list.own && list.plugins?.includes(plugin));
  return { state: 'found', plugin, repo, moved: !named && (fromFile || reposDiffer(repo, pluginRepo(plugin))) };
}

// Where an installed plugin is from; without an address that says so, the first list that knows a plugin of its name does.
export function installedRepo(
  name: string,
  origin: PluginOrigin | undefined,
  lists: SourceList[],
): { state: 'found'; repo?: string } | { state: 'unavailable'; source: string } {
  const known = repoOfUrl(origin?.artifact);
  if (known) return { state: 'found', repo: known };
  for (const list of lists) {
    if (!list.plugins) return { state: 'unavailable', source: list.url };
    const found = findSourcePlugin(list.plugins, name);
    const repo = found && pluginRepo(found);
    if (repo) return { state: 'found', repo };
  }
  return { state: 'found' };
}

export interface Release {
  plugin: SourcePlugin; // the entry the version is from
  version: StorePluginVersion;
}

// The newest version with a file. DeckyHub lists plugins whose GitHub releases have none; the next list with the same
// plugin then counts, never one with another author's. A list that did not load ends the search.
export async function firstRelease(
  plugin: SourcePlugin,
  lists: SourceList[],
  name: string,
  newest: (plugin: SourcePlugin) => Promise<StorePluginVersion | null>,
): Promise<Release | null> {
  const version = await newest(plugin);
  if (version) return { plugin, version };
  const repo = pluginRepo(plugin);
  for (const list of lists) {
    if (!list.plugins) return null;
    if (list.url === plugin.source) continue;
    const other = findSourcePlugin(list.plugins, name, repo);
    if (!other || reposDiffer(repo, pluginRepo(other))) continue;
    const version = await newest(other);
    if (version) return { plugin: other, version };
  }
  return null;
}

export interface Update extends Release {
  repo?: string; // where the installed plugin is from, if known
  moved: boolean; // as in UpdateSource
}

// The newest update of an installed plugin: docs/design/sources.md, "The newest version". Of equal versions the one from the
// plugin's own source counts, then the first in the user's order.
export async function newestUpdate(
  installed: { name: string; version?: string },
  origin: PluginOrigin | undefined,
  lists: SourceList[],
  newest: (plugin: SourcePlugin) => Promise<StorePluginVersion | null>,
  changed?: SourceList, // the source the plugin names now, without the user's yes
): Promise<Update | null> {
  const { name } = installed;
  const named = (plugin: SourcePlugin) => lists.some((list) => list.own && list.plugins?.includes(plugin));
  const base = updateSource(name, origin, lists);
  if (base.state === 'none' && !changed) return null;
  const from = installedRepo(name, origin, lists);
  const repo = from.state === 'found' ? from.repo : undefined;
  // Without knowing who wrote the installed plugin, another list could not be told from a fork
  if (base.state === 'unavailable' && !repo && !lists.some((list) => list.own)) return null;

  // Decky's CDN has the plugins of Decky's store: those of the author whom the lists name first
  const listed = installedRepo(name, undefined, lists);
  const onDeckysCdn = listed.state === 'found' && !reposDiffer(repo, listed.repo);
  const sameAuthor = (plugin: SourcePlugin) => {
    if (named(plugin)) return true;
    const other = pluginRepo(plugin);
    return other ? !!repo && !reposDiffer(repo, other) : onDeckysCdn && plugin.versions[0]?.artifact === null;
  };

  const own = base.state === 'found' ? base.plugin : undefined;
  const otherAuthor = !!own && !named(own) && reposDiffer(repo, pluginRepo(own));
  const entries = own && !otherAuthor ? [own] : [];
  for (const list of lists) {
    const plugin = list.plugins ? findSourcePlugin(list.plugins, name, repo) : undefined;
    if (plugin && plugin !== own && sameAuthor(plugin)) entries.push(plugin);
  }

  const current = installed.version || '0.0.0';
  if (!validate(current)) return null;
  const best = async (candidates: SourcePlugin[]) => {
    let found: Release | null = null;
    for (const plugin of candidates) {
      let version: StorePluginVersion | null;
      try {
        version = await newest(plugin);
      } catch (error) {
        console.warn(`Could not check ${name} for updates in ${plugin.source}`, error);
        continue;
      }
      if (!version || version.name === installed.version || isInstalledFile(version, origin)) continue;
      const number = versionFromTag(version.name);
      const least: string = found ? versionFromTag(found.version.name) : current;
      if (validate(number) && compare(number, least, '>')) found = { plugin, version };
    }
    return found;
  };
  const update = await best(entries);
  if (update) {
    const fromFile = !!origin && !origin.source && !repoOfUrl(origin.artifact);
    return { ...update, repo, moved: fromFile && !named(update.plugin) };
  }
  const others = [...(own && otherAuthor ? [own] : []), ...(changed?.plugins ?? [])];
  const other = await best(others);
  return other && { ...other, repo, moved: true };
}

/** An address as the user writes it: `example.org/list.json` or `mypc:8000/x.zip` is one too, a single word is not. */
export function httpsUrl(value: string): string {
  const url = value.trim();
  return /^[a-z][a-z\d+.-]*:\/\//i.test(url) || !/^[^.:/]+[.:/]/.test(url) ? url : `https://${url}`;
}

// A GitHub repository as the user writes or copies it (`/`, `.git`, `/releases` at the end) in the form the sources keep.
export function sourceUrl(value: string): string {
  const url = httpsUrl(value);
  const repo = url.match(/^https?:\/\/(?:www\.)?github\.com\/([\w.-]+)\/([\w.-]+?)(?:\.git)?(?:[/?#].*)?$/i);
  return repo ? `https://github.com/${repo[1]}/${repo[2]}` : url;
}

// A repository the user added as a source: one plugin, named in its plugin.json, by the repository's owner, with the
// files of its releases.
export function repoSourcePlugin(pluginJson: unknown, repo: string, source: string): SourcePlugin {
  const name = isObject(pluginJson) ? str(pluginJson.name).trim() : '';
  if (!name) throw new Error(`${repo} has no plugin.json with a name`);
  const publish = isObject(pluginJson) && isObject(pluginJson.publish) ? pluginJson.publish : {};
  return {
    ...repoPlugin(name, repo, source),
    description: str(publish.description),
    image_url: isHttpUrl(publish.image) ? publish.image : '',
    tags: strings(publish.tags),
  };
}

// A repository that a plugin names for its updates, as an entry of a list.
export function repoPlugin(name: string, repo: string, source: string): SourcePlugin {
  return {
    id: name,
    name,
    versions: [],
    author: repo.split('/')[0],
    description: '',
    tags: [],
    image_url: '',
    source,
    aliases: [],
    root: false,
    hub: { repo, tagInclude: '', include: ['.zip'], exclude: [], only: true },
  };
}

// What an update wants that the installed version did not, or a new plugin that gets root.
export interface More {
  root: boolean;
  updates?: string; // another address for its updates
}

interface Wants {
  root: boolean;
  updates?: string | null;
}

// The address a plugin names for its updates, unless that is where it comes from anyway.
export function updatesElsewhere(
  updates: string | null | undefined,
  artifact: string | undefined,
  source: string | null | undefined,
): string | undefined {
  if (!updates || updates === source) return undefined;
  const repo = repoOfSource(updates);
  return repo && repo.toLowerCase() === repoOfUrl(artifact)?.toLowerCase() ? undefined : updates;
}

export function wantsMore(
  plugin: Wants & { artifact: string; source: string | null; installed: Wants | null },
): More | null {
  const { installed } = plugin;
  const elsewhere = updatesElsewhere(plugin.updates, plugin.artifact, plugin.source);
  const more: More = {
    root: plugin.root && !installed?.root,
    updates: installed && elsewhere !== installed.updates ? elsewhere : undefined,
  };
  return more.root || more.updates ? more : null;
}

// A release can have a higher number than the plugin in it; without this it would be offered again and again.
function isInstalledFile(version: StorePluginVersion, origin: PluginOrigin | undefined): boolean {
  if (!origin) return false;
  // an address can stay the same for every version
  if (version.hash && origin.sha256) return version.hash === origin.sha256;
  return version.artifact ? version.artifact === origin.artifact : origin.artifact.includes(version.hash);
}

export interface StoreEntry {
  plugin: SourcePlugin;
  repo?: string; // set when another entry has the same name: who writes it, whatever the list says
  installed?: string; // name of the installed plugin it is, or whose place it would take
  otherAuthor: boolean; // it would take the place of another author's plugin
  // its own, or from another list with the same plugin
  category?: string;
  downloads?: number;
  updated?: string;
}

// What a list says about a plugin, from whichever list says it: DeckyHub has no downloads, most others no categories.
function fromAnyList<K extends 'category' | 'downloads' | 'updated'>(
  lists: SourcePlugin[][],
  field: K,
): (plugin: SourcePlugin) => SourcePlugin[K] {
  const byName = new Map<string, SourcePlugin>();
  const byRepo = new Map<string, SourcePlugin>();
  for (const plugin of lists.flat()) {
    if (plugin[field] === undefined) continue;
    const repo = pluginRepo(plugin)?.toLowerCase();
    if (repo && !byRepo.has(repo)) byRepo.set(repo, plugin);
    for (const name of keys(plugin)) if (!byName.has(name)) byName.set(name, plugin);
  }
  return (plugin) => {
    if (plugin[field] !== undefined) return plugin[field];
    const repo = pluginRepo(plugin);
    const named = byName.get(nameKey(plugin.name));
    if (named && !reposDiffer(repo, pluginRepo(named))) return named[field];
    return repo ? byRepo.get(repo.toLowerCase())?.[field] : undefined;
  };
}

// The store: one entry per plugin, for an installed one from the source it is updated from.
// `updates`: the source of the update that was found for an installed plugin
export function storeEntries(
  lists: SourceList[],
  installed: string[],
  origins: unknown,
  updates?: Map<string, { source?: string }> | null,
): StoreEntry[] {
  const own = new Map<SourcePlugin, string>();
  for (const name of installed) {
    const source = updateSource(name, pluginOrigin(origins, name), lists);
    const newer = lists.find((list) => list.url === updates?.get(name)?.source)?.plugins;
    const plugin = newer && findSourcePlugin(newer, name, source.state === 'found' ? source.repo : undefined);
    if (plugin) own.set(plugin, name);
    else if (source.state === 'found' && !source.moved) own.set(source.plugin, name);
  }
  const loaded = lists.map((list) => list.plugins ?? []);
  const category = fromAnyList(loaded, 'category');
  const downloads = fromAnyList(loaded, 'downloads');
  const updated = fromAnyList(loaded, 'updated');
  const merged = mergePlugins(loaded, [...own.keys()]);
  const times = new Map<string, number>();
  for (const plugin of merged) for (const key of new Set(keys(plugin))) times.set(key, (times.get(key) ?? 0) + 1);
  return merged.map((plugin) => {
    const repo = keys(plugin).some((key) => times.get(key)! > 1) ? pluginRepo(plugin) : undefined;
    const ownName = own.get(plugin);
    const entry = { plugin, repo, category: category(plugin), downloads: downloads(plugin), updated: updated(plugin) };
    if (ownName) return { ...entry, installed: ownName, otherAuthor: false };
    const name = installed.find((n) => findSourcePlugin([plugin], n));
    if (!name) return { ...entry, otherAuthor: false };
    const from = installedRepo(name, pluginOrigin(origins, name), lists);
    const current = from.state === 'found' ? from.repo : undefined;
    return { ...entry, installed: name, otherAuthor: reposDiffer(current, pluginRepo(plugin)) };
  });
}

const byName = new Intl.Collator(undefined, { sensitivity: 'base' }).compare; // many times faster than localeCompare

// Plugins whose number or date no list knows go last in both directions.
export function sortEntries(entries: StoreEntry[], by: string | null, direction: string | null): StoreEntry[] {
  if (!by) return entries;
  const sign = direction === 'desc' ? -1 : 1;
  const value = ({ downloads, updated }: StoreEntry) =>
    (by === 'downloads' ? downloads : Date.parse(updated ?? '') || undefined) ?? sign * Infinity;
  return [...entries].sort((a, b) => {
    if (by === 'name') return sign * byName(a.plugin.name, b.plugin.name);
    const [x, y] = [value(a), value(b)];
    return x === y ? byName(a.plugin.name, b.plugin.name) : sign * (x < y ? -1 : 1);
  });
}

// "v1.2.3", "plugin-v1.2.3" -> "1.2.3"
export function versionFromTag(tag: string): string {
  return tag.match(/\d+(?:\.\d+)+(?:-[0-9A-Za-z.-]+)?/)?.[0] ?? tag;
}

// What installing `chosen` means, as the names of `InstallType`. `versions`: the list's, the newest first; none chosen: the
// newest release is only looked up on install. `update`: the newest version for the installed plugin.
export function installKind(
  installed: string | undefined,
  versions: string[],
  chosen: string | undefined,
  update: string | undefined,
): 'INSTALL' | 'REINSTALL' | 'UPDATE' | 'DOWNGRADE' {
  if (installed === undefined) return 'INSTALL';
  if (chosen === undefined) return update ? 'UPDATE' : 'REINSTALL';
  const [version, current] = [chosen, installed].map(versionFromTag);
  if (version === current) return 'REINSTALL';
  if (update && versionFromTag(update) === version) return 'UPDATE';
  // the installed one may be older than all the list has
  const newer =
    validate(version) && validate(current)
      ? compare(version, current, '>')
      : versions.indexOf(chosen) < versions.findIndex((v) => versionFromTag(v) === current);
  return newer ? 'UPDATE' : 'DOWNGRADE';
}

// Picks the release and ZIP of a DeckyHub app from a GitHub /releases response.
export function selectHubRelease(releases: unknown, hub: HubAsset): StorePluginVersion | null {
  const candidates: { version: StorePluginVersion; prerelease: boolean; date: number }[] = [];
  for (const r of Array.isArray(releases) ? releases : []) {
    if (!isObject(r) || r.draft === true || !str(r.tag_name)) continue;
    if (hub.stable && r.prerelease === true) continue;
    if (hub.tagInclude && !str(r.tag_name).includes(hub.tagInclude)) continue;
    const assets = (Array.isArray(r.assets) ? r.assets : []).filter((a: unknown) => {
      if (!isObject(a) || !isHttpUrl(a.browser_download_url)) return false;
      const name = str(a.name).toLowerCase();
      return (
        hub.include.every((s) => name.includes(s.toLowerCase())) &&
        !hub.exclude.some((s) => name.includes(s.toLowerCase()))
      );
    }) as Record<string, unknown>[];
    const asset = assets[0];
    if (!asset || (hub.only && assets.length > 1)) continue;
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

export const RELEASE_INDEX_MAX_AGE_MS = 24 * 60 * 60 * 1000;

// What DeckyHub's index says about a repository's releases. `undefined`: nothing, so GitHub has to be asked; that also
// holds for an index that is no longer updated.
export function indexedReleases(index: unknown, repo: string, now: number): unknown[] | undefined {
  if (!isObject(index) || !isObject(index.releases)) return undefined;
  if (!(now - Date.parse(str(index.generatedAt)) < RELEASE_INDEX_MAX_AGE_MS)) return undefined;
  const releases = index.releases[repo.toLowerCase()];
  return Array.isArray(releases) ? releases : undefined;
}

// DeckyHub releases that its index does not have come from the GitHub API, which allows 60 unauthenticated requests per
// hour per IP. Results are kept across loader restarts; a stale one is revalidated with its ETag and used when the limit
// is hit.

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
  /** GitHub's answer about the releases of a repository; 304 when they are still those of `etag`. */
  releases: (repo: string, etag: string | null) => Promise<Response>;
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

// A repository renamed on GitHub: the list says the old name, the files come from the new one.
export function nameHubRepos(plugins: SourcePlugin[], storage: ReleaseDeps['storage']): void {
  const releases = load(storage);
  for (const plugin of plugins) {
    if (plugin.hub) plugin.hubRepo = repoOfUrl(releases[JSON.stringify(plugin.hub)]?.version?.artifact);
  }
}

export async function fetchHubRelease(hub: HubAsset, deps: ReleaseDeps): Promise<StorePluginVersion | null> {
  const key = JSON.stringify(hub);
  const cached = load(deps.storage)[key];
  if (cached && deps.now() - cached.time < RELEASE_FRESH_MS) return cached.version;

  const response = await deps.releases(hub.repo, cached?.etag ?? null);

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

export interface ReleaseNote {
  version: string;
  title: string;
  text: string; // the author's text, its Markdown marks taken out (plainNote)
}

// GitHub's release text is Markdown; the window shows plain text, so the marks go and their text stays.
export function plainNote(markdown: string): string {
  // code blocks keep their text as written, only their ``` lines go
  return markdown
    .replace(/\r\n?/g, '\n')
    .split(/^[ \t]*```.*$/m)
    .map((part, i) => (i % 2 ? part.replace(/^\n|\n$/g, '') : plainMarks(part)))
    .join('')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function plainMarks(text: string): string {
  return text
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<(https?:\/\/[^>\s]+)>/g, '$1')
    .replace(/<\/?[A-Za-z][^>\n]*>/g, '')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/^[ \t]*#{1,6}[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$/gm, '$1')
    .replace(/^[ \t]*(?:[-*_][ \t]*){3,}$/gm, '')
    .replace(/^([ \t]*)[-*+][ \t]+/gm, '$1• ')
    .replace(/\*\*(?=\S)(.+?)(?<=\S)\*\*/g, '$1')
    .replace(/`([^`\n]+)`/g, '$1');
}

export const MAX_NOTES = 10;
const MAX_NOTE_CHARS = 20_000;

// What changed, from GitHub's answer about a repository's releases: the releases after `from` up to `to`, the newest
// first; without `from`, only the release of `to`. GitHub's answer is untrusted: only strings are kept, and cut.
export function releaseNotes(releases: unknown, to: string, from?: string | null): ReleaseNote[] {
  if (!Array.isArray(releases)) return [];
  const last = versionFromTag(to);
  const first = from ? versionFromTag(from) : null;
  if (!validate(last) || (first && !validate(first))) return [];
  const notes = new Map<string, ReleaseNote>();
  for (const release of releases) {
    if (!release || typeof release !== 'object' || release.draft === true || typeof release.tag_name !== 'string')
      continue;
    const version = versionFromTag(release.tag_name);
    if (!validate(version) || notes.has(version) || compare(version, last, '>')) continue;
    if (first ? !compare(version, first, '>') : !compare(version, last, '=')) continue;
    const title = typeof release.name === 'string' && release.name.trim() ? release.name.trim() : release.tag_name;
    const text = typeof release.body === 'string' ? plainNote(release.body.slice(0, MAX_NOTE_CHARS)) : '';
    notes.set(version, { version, title: title.slice(0, 200), text });
  }
  return [...notes.values()].sort((a, b) => (compare(a.version, b.version, '>') ? -1 : 1)).slice(0, MAX_NOTES);
}
