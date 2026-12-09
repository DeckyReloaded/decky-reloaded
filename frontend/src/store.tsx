import { compare, validate } from 'compare-versions';

import { DisabledPlugin, InstallType, Plugin, installPlugin, installPlugins } from './plugin';
import {
  SourceEntry,
  SourcePlugin,
  StorePluginVersion,
  findSourcePlugin,
  mergePlugins,
  parseSource,
  resolveSources,
  selectHubRelease,
  sortPlugins,
  sourcesToSetting,
  versionFromTag,
} from './sources/sources';
import { getSetting, setSetting } from './utils/settings';

export type { SourceEntry, SourcePlugin, StorePlugin, StorePluginVersion } from './sources/sources';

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

export class StoreRequestError extends Error {
  constructor(public readonly status: number) {
    super(`Plugin store request failed (HTTP ${status})`);
    this.name = 'StoreRequestError';
  }
}

export interface SourceLoadResult {
  plugins: SourcePlugin[];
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
    return parseSource(await response.json(), source.url);
  })();
  listCache.set(url, { time: Date.now(), list });
  list.catch(() => listCache.delete(url));
  return list;
}

// Plugins of all enabled sources, merged in the user's order. A failing source only adds an error.
export async function loadSourcePlugins(
  sort_by: SortOptions | null = null,
  sort_direction: SortDirections | null = null,
  force = false,
): Promise<SourceLoadResult> {
  const query = new URLSearchParams();
  sort_by && query.set('sort_by', sort_by);
  sort_direction && query.set('sort_direction', sort_direction);
  const sources = (await getSources()).filter((s) => s.enabled);
  const results = await Promise.allSettled(sources.map((s) => fetchSource(s, String(query), force)));
  const lists: SourcePlugin[][] = [];
  const errors: SourceLoadResult['errors'] = [];
  results.forEach((result, i) => {
    if (result.status === 'fulfilled') lists.push(result.value);
    else errors.push({ source: sources[i], error: toError(result.reason) });
  });
  return { plugins: sortPlugins(mergePlugins(lists), sort_by, sort_direction), errors };
}

function toError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

// shortcut: per-session memory cache of GitHub releases (unauthenticated API allows 60 requests/hour).
const RELEASE_CACHE_MS = 60 * 60 * 1000;
const releaseCache = new Map<string, { time: number; version: Promise<StorePluginVersion | null> }>();

// Newest installable version of a plugin; DeckyHub entries are resolved from GitHub on demand.
export async function getLatestVersion(plugin: SourcePlugin): Promise<StorePluginVersion | null> {
  if (!plugin.hub) return plugin.versions[0] ?? null;
  const hub = plugin.hub;
  const key = JSON.stringify(hub);
  const cached = releaseCache.get(key);
  if (cached && Date.now() - cached.time < RELEASE_CACHE_MS) return cached.version;
  const version = (async () => {
    const response = await fetch(`https://api.github.com/repos/${hub.repo}/releases?per_page=30`, {
      headers: { Accept: 'application/vnd.github+json' },
    });
    if (!response.ok) throw new StoreRequestError(response.status);
    return selectHubRelease(await response.json(), hub);
  })();
  releaseCache.set(key, { time: Date.now(), version });
  version.catch(() => releaseCache.delete(key));
  return version;
}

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
  await installPlugin(artifactUrl, plugin, versionName, selectedVer.hash, installType);
}

export async function requestMultiplePluginInstalls(requests: PluginInstallRequest[]) {
  await installPlugins(
    requests.map(({ plugin, installType, selectedVer }) => ({
      name: plugin,
      artifact: selectedVer.artifact ?? pluginUrl(selectedVer.hash),
      version: selectedVer.name,
      hash: selectedVer.hash,
      install_type: installType,
    })),
  );
}

export async function checkForPluginUpdates(plugins: (Plugin | DisabledPlugin)[]): Promise<PluginUpdateMapping> {
  const { plugins: available, errors } = await loadSourcePlugins();
  if (available.length === 0 && errors.length > 0) throw errors[0].error;
  const updateMap = new Map<string, StorePluginVersion>();
  for (let plugin of plugins) {
    const sourcePlugin = findSourcePlugin(available, plugin.name);
    if (!sourcePlugin) continue;
    let remote: StorePluginVersion | null;
    try {
      remote = await getLatestVersion(sourcePlugin);
    } catch (error) {
      console.warn(`Could not check ${plugin.name} for updates`, error);
      continue;
    }
    //FIXME: Ugly hack since plugin.version might be null during evaluation,
    //so this will set the older version possible
    const curVer = plugin.version ? plugin.version : '0.0.0';
    const remoteVer = remote ? versionFromTag(remote.name) : '';

    if (
      remote &&
      plugin.version != remote.name &&
      validate(remoteVer) &&
      validate(curVer) &&
      compare(remoteVer, curVer, '>')
    ) {
      updateMap.set(plugin.name, { name: remote.name, hash: remote.hash, artifact: remote.artifact });
    }
  }
  return updateMap;
}

function pluginUrl(hash: string) {
  return `https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/${hash}.zip`;
}
