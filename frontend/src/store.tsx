import { DisabledPlugin, InstallType, Plugin, installPlugin, installPlugins } from './plugin';
import {
  PluginOrigin,
  SourceEntry,
  SourceList,
  SourcePlugin,
  StorePluginVersion,
  fetchHubRelease,
  firstRelease,
  installedRepo,
  nameHubRepos,
  newestUpdate,
  parseSource,
  pluginOrigin,
  pluginRepo,
  repoOfUrl,
  reposDiffer,
  resolveSources,
  sourcesToSetting,
} from './sources/sources';
import { getSetting, setSetting } from './utils/settings';

export type { SourceEntry, SourcePlugin, StorePlugin, StorePluginVersion } from './sources/sources';
export { GithubRateLimitError } from './sources/sources';

export enum SortOptions {
  name = 'name',
  date = 'date',
  downloads = 'downloads',
}

export enum SortDirections {
  ascending = 'asc',
  descending = 'desc',
}

export interface PluginInstallRequest {
  plugin: string;
  selectedVer: StorePluginVersion;
  installType: InstallType;
}

// name: version
export type PluginUpdateMapping = Map<string, StorePluginVersion>;

// An update from somewhere else than the installed plugin; `author`: the repository, when it is another author's
export type OtherUpdateMapping = Map<string, StorePluginVersion & { author?: string }>;

export interface PluginUpdates {
  updates: PluginUpdateMapping;
  otherUpdates: OtherUpdateMapping;
}

export class StoreRequestError extends Error {
  constructor(public readonly status: number) {
    super(`Plugin store request failed (HTTP ${status})`);
    this.name = 'StoreRequestError';
  }
}

export interface SourceLoadResult {
  lists: SourceList[];
  errors: { source: SourceEntry; error: Error }[];
}

export async function getSources(): Promise<SourceEntry[]> {
  const [stored, store, storeURL] = await Promise.all([
    getSetting<unknown>('sources', null),
    getSetting<unknown>('store', null),
    getSetting<unknown>('store-url', null),
  ]);
  return resolveSources(stored, store, storeURL);
}

export async function saveSources(list: SourceEntry[]): Promise<void> {
  await setSetting('sources', sourcesToSetting(list));
}

const LIST_CACHE_MS = 5 * 60 * 1000;
const listCache = new Map<string, { time: number; list: Promise<SourcePlugin[]> }>();

async function fetchSource(source: SourceEntry, query: string, force: boolean) {
  // Static lists (*.json) are fetched as is; anything else is treated like the Decky store API.
  const deckyApi = !new URL(source.url).pathname.endsWith('.json');
  const url = deckyApi && query ? source.url + (source.url.includes('?') ? '&' : '?') + query : source.url;
  const cached = listCache.get(url);
  if (!force && cached && Date.now() - cached.time < LIST_CACHE_MS) return cached.list;
  const list = (async () => {
    const headers: Record<string, string> = {};
    if (deckyApi) headers['X-Decky-Version'] = (await window.DeckyPluginLoader.updateVersion()).current;
    const response = await fetch(url, { method: 'GET', headers });
    if (!response.ok) throw new StoreRequestError(response.status);
    const plugins = parseSource(await response.json(), source.url);
    nameHubRepos(plugins, localStorage);
    return plugins;
  })();
  listCache.set(url, { time: Date.now(), list });
  list.catch(() => listCache.delete(url));
  return list;
}

// All enabled sources in the user's order. A failing one has no plugins and adds an error.
export async function loadSources(
  sort_by: SortOptions | null = null,
  sort_direction: SortDirections | null = null,
  force = false,
): Promise<SourceLoadResult> {
  const query = new URLSearchParams();
  sort_by && query.set('sort_by', sort_by);
  sort_direction && query.set('sort_direction', sort_direction);
  const sources = (await getSources()).filter((s) => s.enabled);
  const results = await Promise.allSettled(sources.map((s) => fetchSource(s, String(query), force)));
  const errors: SourceLoadResult['errors'] = [];
  const lists = results.map((result, i) => {
    if (result.status === 'fulfilled') return { url: sources[i].url, plugins: result.value };
    errors.push({ source: sources[i], error: toError(result.reason) });
    return { url: sources[i].url, plugins: null };
  });
  return { lists, errors };
}

// Where the installed plugins came from, written by the core; read it with `pluginOrigin`.
export const getOrigins = () => getSetting<unknown>('drl_plugin_origins', null);

function toError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

// Requests in flight, so several cards asking at once share one GitHub request.
const releaseRequests = new Map<string, Promise<StorePluginVersion | null>>();

// Newest installable version of a plugin; DeckyHub entries are resolved from GitHub on demand.
export async function getLatestVersion(plugin: SourcePlugin): Promise<StorePluginVersion | null> {
  if (!plugin.hub) return plugin.versions[0] ?? null;
  const key = JSON.stringify(plugin.hub);
  let request = releaseRequests.get(key);
  if (!request) {
    request = fetchHubRelease(plugin.hub, {
      fetch: (url, init) => fetch(url, init),
      storage: localStorage,
      now: Date.now,
    });
    releaseRequests.set(key, request);
    request.finally(() => releaseRequests.delete(key)).catch(() => {});
  }
  const version = await request;
  nameHubRepos([plugin], localStorage);
  return version;
}

// `name`: the installed plugin's, when there is one
export const findRelease = (plugin: SourcePlugin, lists: SourceList[], name = plugin.name) =>
  firstRelease(plugin, lists, name, getLatestVersion);

// Name and version to send to the backend for a source plugin.
export function installTarget(
  plugin: SourcePlugin,
  version: StorePluginVersion,
  installedName?: string,
): { name: string; versionName: string } {
  if (installedName) return { name: installedName, versionName: version.name };
  // Several possible plugin.json names: version "dev" makes the backend take the name from the ZIP.
  if (plugin.hub && plugin.aliases.length > 1) return { name: plugin.name, versionName: 'dev' };
  return { name: plugin.name, versionName: version.name };
}

export async function installFromURL(url: string) {
  const splitURL = url.split('/');
  await installPlugin(url, splitURL[splitURL.length - 1].replace('.zip', ''));
}

export async function requestPluginInstall(
  plugin: string,
  selectedVer: StorePluginVersion,
  installType: InstallType,
  versionName = selectedVer.name,
) {
  const artifactUrl = selectedVer.artifact ?? pluginUrl(selectedVer.hash);
  await installPlugin(artifactUrl, plugin, versionName, selectedVer.hash, installType, selectedVer.source);
}

export async function requestMultiplePluginInstalls(requests: PluginInstallRequest[]) {
  await installPlugins(
    requests.map(({ plugin, installType, selectedVer }) => ({
      name: plugin,
      artifact: selectedVer.artifact ?? pluginUrl(selectedVer.hash),
      version: selectedVer.name,
      hash: selectedVer.hash,
      install_type: installType,
      source: selectedVer.source,
    })),
  );
}

export async function checkForPluginUpdates(plugins: (Plugin | DisabledPlugin)[]): Promise<PluginUpdates> {
  const [{ lists, errors }, origins] = await Promise.all([loadSources(), getOrigins()]);
  if (errors.length > 0 && lists.every((list) => !list.plugins?.length)) throw errors[0].error;
  const updates: PluginUpdateMapping = new Map();
  const otherUpdates: OtherUpdateMapping = new Map();
  for (let plugin of plugins) {
    const found = await newestUpdate(plugin, pluginOrigin(origins, plugin.name), lists, getLatestVersion);
    if (!found) continue;
    const { name, hash, artifact } = found.version;
    const update = { name, hash, artifact, source: found.plugin.source };
    if (found.moved) {
      const repo = pluginRepo(found.plugin);
      otherUpdates.set(plugin.name, { ...update, author: reposDiffer(found.repo, repo) ? repo : undefined });
    } else updates.set(plugin.name, update);
  }
  return { updates, otherUpdates };
}

// Why a plugin is on the list of harmful ones, by language
export type BlockReason = Record<string, string> | null;

// What the core finds in a plugin's files: docs/design/install-window.md
export interface PluginInfo {
  name: string;
  version: string | null;
  root: boolean;
  arch: string[];
  fits: boolean;
  device: string;
  permissions: string[] | null; // null: the author did not say
  blocked?: BlockReason; // only of an installed one: it is on the list of harmful plugins
}

export interface CheckedPlugin extends PluginInfo {
  artifact: string;
  source: string | null; // the list, null for a ZIP or URL
  checksum: 'ok' | 'missing';
  downloads: { count: number; hosts: string[] };
  installed: { version: string | null; root: boolean } | null; // the plugin it takes the place of
  installedFrom?: PluginOrigin;
  // Set when that one is from somewhere else: its repository, or the file it was installed from
  replaces?: { repo: string } | { artifact: string };
  error?: undefined;
}

export interface InstallProblem {
  code: string;
  text: string;
  reason: BlockReason; // with the code "blocked"
}

export interface RefusedPlugin {
  name: string;
  version: string;
  error: InstallProblem;
}

export type InstallCheck = CheckedPlugin | RefusedPlugin;

// What the install windows show: the files of a waiting request, downloaded and looked into. Null: nobody waits for it any more.
export async function checkInstall(requestId: string): Promise<InstallCheck[] | null> {
  const found = await DeckyBackend.call<[string], InstallCheck[] | null>('drl/check_install', requestId);
  return (
    found &&
    Promise.all(
      found.map(async (check) => {
        if (check.error || !check.installed) return check;
        try {
          return { ...check, ...(await whatItReplaces(check)) };
        } catch (e) {
          console.error(`Could not find out where ${check.name} comes from`, e);
          return check;
        }
      }),
    )
  );
}

// Where the installed plugin is from whose place `check` takes.
async function whatItReplaces(check: CheckedPlugin): Promise<Pick<CheckedPlugin, 'installedFrom' | 'replaces'>> {
  const origin = pluginOrigin(await getOrigins(), check.name);
  const known = repoOfUrl(origin?.artifact);
  if (check.source && origin && !origin.source && !known) {
    return { installedFrom: origin, replaces: { artifact: origin.artifact } };
  }
  const repo = repoOfUrl(check.artifact);
  let current = known;
  if (repo && !current) {
    const from = installedRepo(check.name, origin, (await loadSources()).lists);
    if (from.state === 'found') current = from.repo;
  }
  return { installedFrom: origin, replaces: current && reposDiffer(current, repo) ? { repo: current } : undefined };
}

function pluginUrl(hash: string) {
  return `https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/${hash}.zip`;
}
