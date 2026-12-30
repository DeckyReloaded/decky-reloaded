import assert from 'node:assert/strict';

import { test } from 'node:test';

import {
  DECKYHUB_URL,
  DECKY_EXTENDED_URL,
  DECKY_STORE_URL,
  GithubRateLimitError,
  RELEASE_FRESH_MS,
  RELEASE_INDEX_MAX_AGE_MS,
  detectFormat,
  fetchHubRelease,
  findSourcePlugin,
  firstRelease,
  httpsUrl,
  indexedReleases,
  installKind,
  isHttpUrl,
  mergePlugins,
  nameHubRepos,
  newestUpdate,
  parseSource,
  plainNote,
  pluginOrigin,
  releaseNotes,
  repoOfSource,
  repoOfUrl,
  repoPlugin,
  repoSourcePlugin,
  resolveSources,
  selectHubRelease,
  sortEntries,
  sourceLabel,
  sourceUrl,
  sourcesToSetting,
  storeEntries,
  updateSource,
  updatesElsewhere,
  versionFromTag,
  wantsMore,
} from '../src/sources/sources.ts';
import { load } from './load.ts';

const HASH = 'a'.repeat(64);
const STORE = 'https://plugins.example/plugins';

const storePlugin = (name: string, extra: object = {}) => ({
  id: 1,
  name,
  versions: [{ name: '1.0.0', hash: HASH, artifact: `https://dl.example/${name}.zip` }],
  author: 'someone',
  description: 'desc',
  tags: [],
  image_url: 'https://img.example/a.png',
  ...extra,
});

const hubApp = (extra: object = {}) => ({
  id: 'hub-app',
  name: 'Hub App',
  description: 'From the hub',
  repo: 'owner/hub-app',
  category: 'Utilities',
  detect: { type: 'decky-plugin', names: ['Hub App'] },
  asset: { include: ['.zip'], exclude: ['source'] },
  ...extra,
});

test('detects formats by content', () => {
  assert.equal(detectFormat([]), 'decky-store');
  assert.equal(detectFormat({ format: 'decky-reloaded-list', version: 1, plugins: [] }), 'decky-reloaded-list');
  assert.equal(detectFormat({ format: 'decky-reloaded-list', version: 2, plugins: [] }), null);
  assert.equal(detectFormat({ schemaVersion: 1, apps: [] }), 'deckyhub');
  assert.equal(detectFormat({ plugins: [] }), null);
  assert.equal(detectFormat('text'), null);
  assert.throws(() => parseSource({ hello: 1 }, STORE), /Unknown plugin list format/);
});

test('parses the Decky store format and drops unsafe entries', () => {
  const plugins = parseSource(
    [
      storePlugin('Good', { tags: ['root'] }),
      storePlugin('CdnOnly', { versions: [{ name: '2.0.0', hash: HASH.toUpperCase(), artifact: null }] }),
      storePlugin('BadArtifact', { versions: [{ name: '1.0.0', hash: HASH, artifact: 'javascript:alert(1)' }] }),
      storePlugin('NoHashCdn', { versions: [{ name: '1.0.0', hash: '', artifact: null }] }),
      storePlugin('BadImage', { image_url: 'javascript:alert(1)' }),
      { name: '' },
      null,
    ],
    STORE,
  );
  assert.deepEqual(
    plugins.map((p) => p.name),
    ['Good', 'CdnOnly', 'BadImage'],
  );
  assert.equal(plugins[0].root, true);
  assert.equal(plugins[0].source, STORE);
  assert.deepEqual(plugins[1].versions, [{ name: '2.0.0', hash: HASH, artifact: null }]);
  assert.equal(plugins[2].image_url, '');
});

test('parses the DeckyReloaded list with AI and root info', () => {
  const plugins = parseSource(
    {
      format: 'decky-reloaded-list',
      version: 1,
      plugins: [
        storePlugin('A', { ai: 'partly', root: true, repo: 'x/a', license: 'MIT' }),
        storePlugin('B', { ai: false }),
        storePlugin('C', {
          ai: 'maybe',
          versions: [{ name: '1.0', hash: 'nothex', artifact: 'https://dl.example/c.zip' }],
        }),
      ],
    },
    'https://list.example/plugins.json',
  );
  assert.equal(plugins[0].ai, 'partly');
  assert.equal(plugins[0].root, true);
  assert.equal(plugins[1].ai, 'no');
  assert.equal(plugins[1].root, false);
  assert.equal(plugins[2].ai, undefined);
  assert.equal(plugins[2].versions[0].hash, '');
});

test('parses DeckyHub apps without versions and rejects bad repos', () => {
  const plugins = parseSource(
    {
      schemaVersion: 1,
      apps: [
        hubApp(),
        hubApp({ name: 'Multi', detect: { names: ['Old Name', 'New Name'] }, repo: 'o/multi' }),
        hubApp({ name: 'Evil', repo: '../../evil' }),
        hubApp({ name: 'Dots', repo: '../..' }),
      ],
    },
    DECKYHUB_URL,
  );
  assert.deepEqual(
    plugins.map((p) => p.name),
    ['Hub App', 'Multi'],
  );
  assert.deepEqual(plugins[0].versions, []);
  assert.equal(plugins[0].author, 'owner');
  assert.deepEqual(plugins[0].hub, { repo: 'owner/hub-app', tagInclude: '', include: ['.zip'], exclude: ['source'] });
  assert.deepEqual(plugins[1].aliases, ['Old Name', 'New Name']);
});

const asset = (name: string, digest?: string) => ({
  name,
  browser_download_url: `https://github.com/o/r/releases/download/x/${name}`,
  ...(digest ? { digest } : {}),
});
const hub = { repo: 'o/r', tagInclude: '', include: ['.zip'], exclude: ['source'] };

test('DeckyHub: picks newest stable release and matching asset', () => {
  const releases = [
    { tag_name: 'v3.0.0', draft: true, assets: [asset('p.zip')], published_at: '2026-03-01T00:00:00Z' },
    { tag_name: 'v2.1.0-beta', prerelease: true, assets: [asset('p.zip')], published_at: '2026-02-01T00:00:00Z' },
    {
      tag_name: 'v2.0.0',
      assets: [asset('source.zip'), asset('p.zip', `sha256:${HASH}`)],
      published_at: '2026-01-01T00:00:00Z',
    },
    { tag_name: 'v1.0.0', assets: [asset('p.zip')], published_at: '2025-01-01T00:00:00Z' },
  ];
  assert.deepEqual(selectHubRelease(releases, hub), {
    name: 'v2.0.0',
    hash: HASH,
    artifact: 'https://github.com/o/r/releases/download/x/p.zip',
  });
});

test('DeckyHub: prerelease only when no stable release, no digest means no hash', () => {
  const releases = [{ tag_name: 'v2.0.0-rc1', prerelease: true, assets: [asset('p.zip')] }];
  assert.deepEqual(selectHubRelease(releases, hub), {
    name: 'v2.0.0-rc1',
    hash: '',
    artifact: 'https://github.com/o/r/releases/download/x/p.zip',
  });
});

test('DeckyHub: tag filter and every include string', () => {
  const releases = [
    { tag_name: 'app-v9.0.0', assets: [asset('plugin.zip')], published_at: '2026-02-01T00:00:00Z' },
    {
      tag_name: 'plugin-v1.2.0',
      assets: [asset('other.zip'), asset('mako-decky.zip')],
      published_at: '2026-01-01T00:00:00Z',
    },
  ];
  const result = selectHubRelease(releases, { ...hub, tagInclude: 'plugin-v', include: ['mako-decky', '.zip'] });
  assert.equal(result?.name, 'plugin-v1.2.0');
  assert.equal(result?.artifact, 'https://github.com/o/r/releases/download/x/mako-decky.zip');
  assert.equal(selectHubRelease(releases, { ...hub, include: ['.tar.gz'] }), null);
  assert.equal(
    selectHubRelease([{ tag_name: 'v1', assets: [{ name: 'p.zip', browser_download_url: 'file:///x' }] }], hub),
    null,
  );
});

test('versionFromTag strips prefixes', () => {
  assert.equal(versionFromTag('v1.2.3'), '1.2.3');
  assert.equal(versionFromTag('plugin-v1.2.3'), '1.2.3');
  assert.equal(versionFromTag('1.0.0-beta.1'), '1.0.0-beta.1');
  assert.equal(versionFromTag('nightly'), 'nightly');
});

test('merge keeps the first source for the same plugin name', () => {
  const first = parseSource([storePlugin('Shared'), storePlugin('OnlyFirst')], 'https://first.example/plugins');
  const second = parseSource(
    { schemaVersion: 1, apps: [hubApp({ name: 'shared', detect: { names: ['shared'] } }), hubApp()] },
    DECKYHUB_URL,
  );
  const merged = mergePlugins([first, second]);
  assert.deepEqual(
    merged.map((p) => [p.name, p.source]),
    [
      ['Shared', 'https://first.example/plugins'],
      ['OnlyFirst', 'https://first.example/plugins'],
      ['Hub App', DECKYHUB_URL],
    ],
  );
  const reversed = mergePlugins([second, first]);
  assert.equal(findSourcePlugin(reversed, 'Shared')?.source, DECKYHUB_URL);
});

test('installed plugins are found by DeckyHub alias', () => {
  const plugins = parseSource(
    { schemaVersion: 1, apps: [hubApp({ name: 'Multi', detect: { names: ['Old Name', 'New Name'] } })] },
    DECKYHUB_URL,
  );
  assert.equal(findSourcePlugin(plugins, 'Old Name')?.name, 'Multi');
  assert.equal(findSourcePlugin(plugins, 'Other'), undefined);
});

test('sorts the store by name', () => {
  const entries = storeEntries(
    [{ url: STORE, plugins: parseSource([storePlugin('b'), storePlugin('A'), storePlugin('c')], STORE) }],
    [],
    {},
  );
  const names = (direction: string) => sortEntries(entries, 'name', direction).map((e) => e.plugin.name);
  assert.deepEqual(names('asc'), ['A', 'b', 'c']);
  assert.deepEqual(names('desc'), ['c', 'b', 'A']);
});

test('sorts by what any list knows about a plugin, unknown ones last', () => {
  // DeckyHub is the first list and has no numbers: its entry is shown, the number comes from the other list
  const hub = parseSource(
    {
      schemaVersion: 1,
      apps: [
        { id: 'rare', name: 'Rare', repo: 'me/rare' },
        { id: 'unknown', name: 'Unknown', repo: 'me/unknown' },
        { id: 'popular', name: 'Popular', repo: 'me/popular' },
      ],
    },
    DECKYHUB_URL,
  );
  const store = parseSource(
    [
      { ...storePlugin('Popular'), downloads: 1000, updated: '2026-01-01T00:00:00Z' },
      { ...storePlugin('Rare'), downloads: 3, updated: '2026-12-01T00:00:00Z' },
      { ...storePlugin('Other'), downloads: 50, updated: '2026-06-01T00:00:00Z' },
    ],
    STORE,
  );
  const entries = storeEntries(
    [
      { url: DECKYHUB_URL, plugins: hub },
      { url: STORE, plugins: store },
    ],
    [],
    {},
  );
  const names = (by: string, direction: string) => sortEntries(entries, by, direction).map((e) => e.plugin.name);
  assert.deepEqual(names('downloads', 'desc'), ['Popular', 'Other', 'Rare', 'Unknown']);
  assert.deepEqual(names('downloads', 'asc'), ['Rare', 'Other', 'Popular', 'Unknown']);
  assert.deepEqual(names('date', 'desc'), ['Rare', 'Other', 'Popular', 'Unknown']);
});

test('sources: defaults, saved order, legacy custom store URL', () => {
  // Decky's store is on the list, but off.
  assert.deepEqual(resolveSources(null, 0, null), [
    { url: DECKYHUB_URL, enabled: true, builtin: true },
    { url: DECKY_EXTENDED_URL, enabled: true, builtin: true },
    { url: DECKY_STORE_URL, enabled: false, builtin: true },
  ]);

  const saved = [
    { url: DECKYHUB_URL, enabled: false },
    { url: 'https://mine.example/list.json', enabled: true },
    { url: 'ftp://bad.example', enabled: true },
    { url: 'https://mine.example/list.json', enabled: false },
    { url: DECKY_STORE_URL, enabled: true },
  ];
  const list = resolveSources(saved, 2, 'https://custom.example/plugins');
  assert.deepEqual(list, [
    { url: DECKYHUB_URL, enabled: false, builtin: true },
    { url: 'https://mine.example/list.json', enabled: true },
    { url: DECKY_STORE_URL, enabled: true, builtin: true },
    { url: DECKY_EXTENDED_URL, enabled: true, builtin: true },
    { url: 'https://custom.example/plugins', enabled: true, legacy: true },
  ]);
  assert.deepEqual(sourcesToSetting(list), [
    { url: DECKYHUB_URL, enabled: false },
    { url: 'https://mine.example/list.json', enabled: true },
    { url: DECKY_STORE_URL, enabled: true },
    { url: DECKY_EXTENDED_URL, enabled: true },
  ]);

  // store 0/1 or an invalid URL add nothing; "2" as a string still counts.
  assert.equal(resolveSources(null, 1, 'https://custom.example/plugins').length, 3);
  assert.equal(resolveSources(null, 2, 'not a url').length, 3);
  assert.equal(resolveSources(null, '2', 'https://custom.example/plugins').length, 4);
  // Decky Extended set as Decky's custom store becomes the built-in source, not a second copy.
  assert.equal(resolveSources(null, 2, DECKY_EXTENDED_URL).length, 3);
});

test('DeckyHub releases are kept across restarts, revalidated by ETag and survive the rate limit', async () => {
  const hubAsset = { repo: 'author/plugin', include: ['.zip'], exclude: [] };
  const release = [{ tag_name: 'v1.0.0', assets: [{ name: 'p.zip', browser_download_url: 'https://x/p.zip' }] }];
  const store = new Map<string, string>();
  const storage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  };
  let now = 1_000_000;
  const calls: (string | null)[] = [];
  let reply: () => Response = () => new Response(JSON.stringify(release), { status: 200, headers: { ETag: '"e1"' } });
  const deps = {
    releases: async (_repo: string, etag: string | null) => (calls.push(etag), reply()),
    storage,
    now: () => now,
  };
  const expected = { name: 'v1.0.0', hash: '', artifact: 'https://x/p.zip' };

  assert.deepEqual(await fetchHubRelease(hubAsset, deps), expected);
  // Fresh: answered from storage (as after a loader restart), no request.
  assert.deepEqual(await fetchHubRelease(hubAsset, deps), expected);
  assert.equal(calls.length, 1);

  // Stale: conditional request; 304 keeps the stored release.
  now += RELEASE_FRESH_MS + 1;
  reply = () => new Response(null, { status: 304 });
  assert.deepEqual(await fetchHubRelease(hubAsset, deps), expected);
  assert.deepEqual(calls, [null, '"e1"']);

  // Rate limited with a stored release: the stored one is used.
  now += RELEASE_FRESH_MS + 1;
  const limited = () =>
    new Response('{}', { status: 403, headers: { 'x-ratelimit-remaining': '0', 'x-ratelimit-reset': '2000000' } });
  reply = limited;
  assert.deepEqual(await fetchHubRelease(hubAsset, deps), expected);

  // Rate limited with nothing stored: a clear error with the reset time.
  await assert.rejects(fetchHubRelease({ ...hubAsset, repo: 'other/plugin' }, deps), (error: unknown) => {
    assert.ok(error instanceof GithubRateLimitError);
    assert.equal(error.resetAt?.getTime(), 2_000_000_000);
    return true;
  });

  // Broken storage content is ignored, not fatal.
  store.set('drl-hub-releases', 'not json');
  reply = () => new Response(JSON.stringify(release), { status: 200 });
  assert.deepEqual(await fetchHubRelease(hubAsset, deps), expected);
});

test("DeckyHub's index answers for its plugins, and GitHub is asked for the rest", () => {
  const now = Date.parse('2026-12-30T12:00:00Z');
  const asset = { name: 'p.zip', browser_download_url: 'https://x/p.zip', size: 1, digest: `sha256:${HASH}` };
  const release = { tag_name: 'v1.0.0', prerelease: false, published_at: '2026-12-01T00:00:00Z', assets: [asset] };
  const index = { generatedAt: '2026-12-30T11:17:00Z', releases: { 'author/plugin': [release], 'author/no-file': [] } };

  const found = indexedReleases(index, 'Author/Plugin', now);
  assert.deepEqual(selectHubRelease(found, { repo: 'Author/Plugin', include: ['.zip'], exclude: [] }), {
    name: 'v1.0.0',
    hash: HASH,
    artifact: 'https://x/p.zip',
  });
  // Known to have no file: that is an answer too.
  assert.deepEqual(indexedReleases(index, 'author/no-file', now), []);

  assert.equal(indexedReleases(index, 'other/plugin', now), undefined);
  assert.equal(indexedReleases(index, 'constructor', now), undefined);
  assert.equal(indexedReleases(index, 'author/plugin', now + RELEASE_INDEX_MAX_AGE_MS), undefined);
  for (const broken of [undefined, null, [], {}, { releases: index.releases }, { ...index, releases: null }])
    assert.equal(indexedReleases(broken, 'author/plugin', now), undefined);
  assert.equal(indexedReleases({ ...index, releases: { 'author/plugin': 'v1' } }, 'author/plugin', now), undefined);
});

// Cut from the real lists of 2026-12-10: Decky Extended goes on with CSS Loader of another author under the same name.
const release = (repo: string, version: string) => ({
  name: version,
  hash: HASH,
  artifact: `https://github.com/${repo}/releases/download/v${version}/plugin.zip`,
});
const onDeckysCdn = (version: string) => ({ name: version, hash: HASH });
const CDN = `https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/${HASH}.zip`;
const CSS_LOADER = 'DeckThemes/SDH-CssLoader';
const CSS_LOADER_FORK = 'beallio/SDH-CssLoader';

const hubList = {
  url: DECKYHUB_URL,
  plugins: parseSource(
    {
      schemaVersion: 1,
      apps: [
        hubApp({ name: 'CSS Loader', repo: CSS_LOADER, detect: { names: ['CSS Loader'] } }),
        hubApp({ name: 'SteamDB Button', repo: 'EvkoSenk/steamdbDeckyButton', detect: { names: ['SteamDB Button'] } }),
        hubApp({ name: 'Bluetooth', repo: 'Outpox/Bluetooth', detect: { names: ['Bluetooth'] } }),
      ],
    },
    DECKYHUB_URL,
  ),
};
const extendedList = {
  url: DECKY_EXTENDED_URL,
  plugins: parseSource(
    [
      storePlugin('CSS Loader', { versions: [release(CSS_LOADER_FORK, '2.1.4'), onDeckysCdn('2.1.3')] }),
      storePlugin('steamdbDeckyButton', { versions: [release('evkosenk/steamdbDeckyButton', '1.0.0')] }),
      storePlugin('Bluetooth', { versions: [onDeckysCdn('3.1.1')] }),
    ],
    DECKY_EXTENDED_URL,
  ),
};
const down = (list: { url: string }) => ({ url: list.url, plugins: null });
const from = (source: string, artifact: string) => ({ source, artifact });

// "source repo[ moved]", "unavailable source" or "none"
function update(name: string, origin: Parameters<typeof updateSource>[1], lists: Parameters<typeof updateSource>[2]) {
  const result = updateSource(name, origin, lists);
  if (result.state === 'none') return 'none';
  if (result.state === 'unavailable') return `unavailable ${result.source}`;
  return `${result.plugin.source} ${result.repo}${result.moved ? ' moved' : ''}`;
}

test('the repository comes from the address of the file only', () => {
  assert.equal(repoOfUrl('https://github.com/Owner/a.b-c/releases/download/v1/x.zip'), 'Owner/a.b-c');
  assert.equal(repoOfUrl('https://github.com/o/r/releases/latest/download/x.zip'), 'o/r');
  for (const other of [
    CDN,
    'file:///home/deck/x.zip',
    'https://github.com/o/r/archive/main.zip',
    'https://github.com.evil.example/o/r/releases/download/v1/x.zip',
    'https://evil.example/https://github.com/o/r/releases/download/v1/x.zip',
    undefined,
  ])
    assert.equal(repoOfUrl(other), undefined, String(other));
  const climbing = 'https://github.com/good/r/releases/download/../../../../bad/r/releases/download/v1/x.zip';
  assert.equal(repoOfUrl(climbing), 'bad/r');
});

test('merge: plugins of one name and two authors stay apart, one plugin with two names does not', () => {
  const shown = (lists: (typeof hubList)[], preferred = []) =>
    mergePlugins(
      lists.map((l) => l.plugins),
      preferred,
    ).map((p) => `${p.name} ${p.source === DECKYHUB_URL ? 'hub' : 'extended'}`);
  assert.deepEqual(shown([hubList, extendedList]), [
    'CSS Loader hub',
    'SteamDB Button hub',
    'Bluetooth hub',
    'CSS Loader extended',
  ]);
  assert.deepEqual(shown([extendedList, hubList]), [
    'CSS Loader extended',
    'steamdbDeckyButton extended',
    'Bluetooth extended',
    'CSS Loader hub',
  ]);
  // the source an installed plugin comes from wins over the order
  const bluetooth = extendedList.plugins[2];
  assert.equal(
    mergePlugins([hubList.plugins, extendedList.plugins], [bluetooth]).filter((p) => p.name === 'Bluetooth')[0],
    bluetooth,
  );
  // a repository with two plugins does not say which one it is
  const both = parseSource(
    [
      storePlugin('A', { versions: [release('o/mono', '1')] }),
      storePlugin('B', { versions: [release('o/mono', '1')] }),
    ],
    STORE,
  );
  assert.equal(mergePlugins([both, both]).length, 2);
});

test('update source: the list a plugin was installed from, whatever the order', () => {
  const origin = from(DECKY_EXTENDED_URL, CDN);
  assert.equal(update('Bluetooth', origin, [hubList, extendedList]), `${DECKY_EXTENDED_URL} undefined`);
  assert.equal(update('Bluetooth', undefined, [hubList, extendedList]), `${DECKYHUB_URL} Outpox/Bluetooth`);
  // turned off: the next one that has it
  assert.equal(update('Bluetooth', origin, [hubList]), `${DECKYHUB_URL} Outpox/Bluetooth`);
  // not answering: no other one takes over
  assert.equal(update('Bluetooth', origin, [hubList, down(extendedList)]), `unavailable ${DECKY_EXTENDED_URL}`);
  assert.equal(update('Bluetooth', origin, [down(hubList), extendedList]), `${DECKY_EXTENDED_URL} undefined`);
  assert.equal(update('Bluetooth', undefined, [down(hubList), extendedList]), `unavailable ${DECKYHUB_URL}`);
  assert.equal(update('Unlisted', undefined, [hubList, extendedList]), 'none');
  // gone from its list, which answers
  const empty = { url: DECKY_EXTENDED_URL, plugins: [] };
  assert.equal(update('Bluetooth', origin, [empty, hubList]), `${DECKYHUB_URL} Outpox/Bluetooth`);
});

test('update source: another author is told apart', () => {
  // installed from Decky Extended while it was still the original
  const original = from(DECKY_EXTENDED_URL, CDN);
  assert.equal(update('CSS Loader', original, [hubList, extendedList]), `${DECKY_EXTENDED_URL} ${CSS_LOADER} moved`);
  assert.equal(update('CSS Loader', original, [extendedList]), `${DECKY_EXTENDED_URL} ${CSS_LOADER_FORK}`);
  assert.equal(update('CSS Loader', original, [down(hubList), extendedList]), `unavailable ${DECKYHUB_URL}`);
  // taken over from Decky
  assert.equal(update('CSS Loader', undefined, [hubList, extendedList]), `${DECKYHUB_URL} ${CSS_LOADER}`);
  // the fork itself
  const fork = from(DECKY_EXTENDED_URL, release(CSS_LOADER_FORK, '2.1.4').artifact);
  assert.equal(update('CSS Loader', fork, [hubList, extendedList]), `${DECKY_EXTENDED_URL} ${CSS_LOADER_FORK}`);
  assert.equal(update('CSS Loader', fork, [hubList]), `${DECKYHUB_URL} ${CSS_LOADER_FORK} moved`);
  // from its release page: the list with the same author, not the first one
  assert.equal(
    update('CSS Loader', { ...fork, source: '' }, [hubList, extendedList]),
    `${DECKY_EXTENDED_URL} ${CSS_LOADER_FORK}`,
  );
});

test('update source: a ZIP file, and a plugin whose name only the repository finds', () => {
  const zip = from('', 'file:///home/deck/Bluetooth.zip');
  assert.equal(update('Bluetooth', zip, [hubList, extendedList]), `${DECKYHUB_URL} Outpox/Bluetooth moved`);
  const button = from(DECKY_EXTENDED_URL, release('evkosenk/steamdbDeckyButton', '1.0.0').artifact);
  assert.equal(update('steamdbDeckyButton', button, [hubList]), `${DECKYHUB_URL} evkosenk/steamdbDeckyButton`);
});

test('origins of the wrong type count as none', () => {
  for (const wrong of [null, [], 'x', { A: 1 }, { A: {} }, { A: { artifact: 5 } }, {}])
    assert.equal(pluginOrigin(wrong, 'A'), undefined);
  assert.deepEqual(pluginOrigin({ A: { artifact: CDN, source: null } }, 'A'), { artifact: CDN, source: '' });
});

test('store: installed plugins show the entry they are updated from, another author says so', () => {
  const entries = (origins: object, installed: string[]) =>
    storeEntries([hubList, extendedList], installed, origins).map(
      (e) =>
        `${e.plugin.name} ${e.plugin.source === DECKYHUB_URL ? 'hub' : 'extended'}` +
        `${e.installed ? ' installed' : ''}${e.otherAuthor ? ' other' : ''}`,
    );
  assert.deepEqual(entries({}, ['CSS Loader']), [
    'CSS Loader hub installed',
    'SteamDB Button hub',
    'Bluetooth hub',
    'CSS Loader extended installed other',
  ]);
  const origins = {
    'CSS Loader': from(DECKY_EXTENDED_URL, release(CSS_LOADER_FORK, '2.1.4').artifact),
    Bluetooth: from(DECKY_EXTENDED_URL, CDN),
  };
  assert.deepEqual(entries(origins, ['CSS Loader', 'Bluetooth']), [
    'CSS Loader extended installed',
    'Bluetooth extended installed',
    'CSS Loader hub installed other',
    'SteamDB Button hub',
  ]);
});

test('store: two plugins of one name say who writes them', () => {
  const repos = storeEntries([hubList, extendedList], [], {}).map((e) => `${e.plugin.name} ${e.repo}`);
  assert.deepEqual(repos, [
    `CSS Loader ${CSS_LOADER}`,
    'SteamDB Button undefined',
    'Bluetooth undefined',
    `CSS Loader ${CSS_LOADER_FORK}`,
  ]);
});

test('a release without a file: the next list with the same plugin, never a fork', async () => {
  const find = async (name: string, lists: Parameters<typeof firstRelease>[1]) => {
    const plugin = hubList.plugins.find((p) => p.name === name)!;
    const found = await firstRelease(plugin, lists, name, async (p) => (p.hub ? null : p.versions[0]));
    return found && `${found.plugin.source} ${found.version.name}`;
  };
  const bluetooth = extendedList.plugins.find((p) => p.name === 'Bluetooth')!;
  const extended = `${DECKY_EXTENDED_URL} ${bluetooth.versions[0].name}`;
  assert.equal(await find('Bluetooth', [hubList, extendedList]), extended);
  assert.equal(await find('Bluetooth', [extendedList, hubList]), extended);
  assert.equal(await find('CSS Loader', [hubList, extendedList]), null);
  assert.equal(await find('Bluetooth', [hubList, { url: STORE, plugins: null }, extendedList]), null);
  const first = await firstRelease(bluetooth, [hubList], 'Bluetooth', async (p) => p.versions[0]);
  assert.equal(first?.plugin, bluetooth);
});

test('updates: the newest version of the same author, from its own source when several have it', async () => {
  const origins = {
    hub: from(DECKYHUB_URL, release('Outpox/Bluetooth', '3.1.0').artifact),
    extended: from(DECKY_EXTENDED_URL, 'https://cdn.example/other.zip'),
  };
  const find = async (
    name: string,
    version: string,
    origin: Parameters<typeof newestUpdate>[1],
    tag: string | null | Error,
    lists: Parameters<typeof newestUpdate>[2] = [hubList, extendedList],
  ) => {
    const found = await newestUpdate({ name, version }, origin, lists, async (p) => {
      if (!p.hub) return p.versions[0];
      if (tag instanceof Error) throw tag;
      return tag ? release(p.hub.repo, tag) : null;
    });
    const labels: Record<string, string> = { [DECKYHUB_URL]: 'hub', [DECKY_EXTENDED_URL]: 'extended' };
    return found && `${labels[found.plugin.source]} ${found.version.name}${found.moved ? ' moved' : ''}`;
  };
  // Bluetooth: 3.1.1 in Decky Extended
  assert.equal(await find('Bluetooth', '3.1.0', origins.hub, '3.1.0'), 'extended 3.1.1');
  assert.equal(await find('Bluetooth', '3.1.0', origins.extended, '3.2.0'), 'hub 3.2.0');
  assert.equal(await find('Bluetooth', '3.1.0', origins.hub, '3.1.1'), 'hub 3.1.1');
  assert.equal(await find('Bluetooth', '3.1.0', origins.extended, '3.1.1'), 'extended 3.1.1');
  assert.equal(await find('Bluetooth', '3.1.0', undefined, '3.1.1'), 'hub 3.1.1');
  assert.equal(await find('Bluetooth', '3.2.0', origins.hub, '3.2.0'), null);
  // no number, no file, GitHub's limit: the others still count
  for (const tag of ['nightly', null, new Error('limit')])
    assert.equal(await find('Bluetooth', '3.1.0', origins.hub, tag), 'extended 3.1.1');
  // a source does not answer
  assert.equal(await find('Bluetooth', '3.1.0', origins.hub, null, [down(hubList), extendedList]), null);
  assert.equal(await find('Bluetooth', '3.1.0', origins.hub, '3.2.0', [hubList, down(extendedList)]), 'hub 3.2.0');
  const ownDown = from(DECKY_EXTENDED_URL, release('Outpox/Bluetooth', '3.1.0').artifact);
  assert.equal(await find('Bluetooth', '3.1.0', ownDown, '3.2.0', [hubList, down(extendedList)]), 'hub 3.2.0');
  // over a ZIP file
  assert.equal(await find('Bluetooth', '3.1.0', from('', 'file:///tmp/b.zip'), '3.2.0'), 'hub 3.2.0 moved');
  // a fork never is an ordinary update, and the original never one of the fork
  const original = from(DECKYHUB_URL, release(CSS_LOADER, '2.1.3').artifact);
  assert.equal(await find('CSS Loader', '2.1.3', original, '2.1.3'), null);
  assert.equal(await find('CSS Loader', '2.1.3', from(DECKY_EXTENDED_URL, CDN), '2.1.3'), 'extended 2.1.4 moved');
  const fork = from(DECKY_EXTENDED_URL, release(CSS_LOADER_FORK, '2.1.2').artifact);
  assert.equal(await find('CSS Loader', '2.1.2', fork, '9.0.0'), 'extended 2.1.4');
  // a list cannot push a file of its own over another list's plugin
  const other = (name: string, version: object) => ({
    url: STORE,
    plugins: parseSource([storePlugin(name, { versions: [version] })], STORE),
  });
  const ownFile = { name: '99.0.0', hash: HASH, artifact: 'https://example.com/b.zip' };
  for (const version of [ownFile, release('someone/Bluetooth', '99.0.0')])
    assert.equal(await find('Bluetooth', '3.1.1', origins.hub, '3.1.1', [hubList, other('Bluetooth', version)]), null);
  // what is on Decky's CDN is not the fork's
  const cdn = other('CSS Loader', onDeckysCdn('9.0.0'));
  assert.equal(await find('CSS Loader', '2.1.4', fork, '2.1.3', [hubList, extendedList, cdn]), null);
  // the plugin in release 3.2.0 calls itself 3.1.1
  const same = from(DECKYHUB_URL, release('Outpox/Bluetooth', '3.2.0').artifact);
  assert.equal(await find('Bluetooth', '3.1.1', same, '3.2.0'), null);
});

test('a list with one address for every version: the hash says whether the file is the installed one', async () => {
  const artifact = 'https://github.com/a/b/releases/latest/download/b.zip';
  const version = { name: '2.0.0', hash: HASH, artifact };
  const lists = [{ url: STORE, plugins: parseSource([storePlugin('B', { versions: [version] })], STORE) }];
  const find = async (sha256?: string) => {
    const origin = pluginOrigin({ B: { artifact, source: STORE, sha256 } }, 'B');
    const update = await newestUpdate({ name: 'B', version: '1.0.0' }, origin, lists, async (p) => p.versions[0]);
    return update?.version.name;
  };
  assert.equal(await find('0'.repeat(64)), '2.0.0');
  assert.equal(await find(HASH.toUpperCase()), undefined);
  assert.equal(await find(), undefined, 'without a hash the address decides');
});

test('store: an installed plugin shows the entry its update is from', () => {
  const updates = new Map([['Bluetooth', { source: DECKY_EXTENDED_URL }]]);
  const sources = storeEntries([hubList, extendedList], ['Bluetooth'], {}, updates)
    .filter((e) => e.plugin.name === 'Bluetooth')
    .map((e) => [e.plugin.source, e.installed, e.otherAuthor]);
  assert.deepEqual(sources, [[DECKY_EXTENDED_URL, 'Bluetooth', false]]);
});

test('a repository renamed on GitHub is not another author', async () => {
  const [plugin] = parseSource({ schemaVersion: 1, apps: [hubApp({ repo: 'owner/old-name' })] }, DECKYHUB_URL);
  const lists = [{ url: DECKYHUB_URL, plugins: [plugin] }];
  const artifact = 'https://github.com/owner/new-name/releases/download/v1/x.zip';
  const saved = new Map<string, string>();
  const storage = {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => void saved.set(key, value),
  };
  const releases = [{ tag_name: 'v1', assets: [{ name: 'x.zip', browser_download_url: artifact }] }];
  const answer = async () => new Response(JSON.stringify(releases));
  await fetchHubRelease(plugin.hub!, { releases: answer, storage, now: () => 1 });
  const origin = from(DECKYHUB_URL, artifact);
  assert.equal(update('Hub App', origin, lists), `${DECKYHUB_URL} owner/new-name moved`);
  nameHubRepos([plugin], storage);
  assert.equal(update('Hub App', origin, lists), `${DECKYHUB_URL} owner/new-name`);
});

test('updates: a source the plugin names itself', async () => {
  const url = 'https://github.com/owner/mine';
  const own = { url, plugins: [repoPlugin('Bluetooth', 'owner/mine', url)], own: true };
  const origin = from(DECKY_EXTENDED_URL, release('Outpox/Bluetooth', '3.1.0').artifact);
  const find = async (tag: string | null, lists: Parameters<typeof newestUpdate>[2], changed?: typeof own) => {
    const installed = { name: 'Bluetooth', version: '3.1.0' };
    const newest = async (p: {
      hub?: { repo: string };
      versions: { name: string; hash: string; artifact?: string | null }[];
    }) => (p.hub ? (tag ? release(p.hub.repo, tag) : null) : (p.versions[0] as ReturnType<typeof release>));
    const found = await newestUpdate(installed, origin, lists, newest, changed);
    return found && `${found.plugin.source} ${found.version.name}${found.moved ? ' moved' : ''}`;
  };
  // newer, equal, older, without a file; the list has 3.1.1
  assert.equal(await find('3.2.0', [own, extendedList]), `${url} 3.2.0`);
  assert.equal(await find('3.1.1', [own, extendedList]), `${DECKY_EXTENDED_URL} 3.1.1`);
  assert.equal(await find('3.0.0', [own, extendedList]), `${DECKY_EXTENDED_URL} 3.1.1`);
  assert.equal(await find(null, [own, extendedList]), `${DECKY_EXTENDED_URL} 3.1.1`);
  // in no list
  assert.equal(await find('3.2.0', [own]), `${url} 3.2.0`);
  // a source nobody agreed to is shown apart, and never hides an ordinary update
  assert.equal(await find('3.2.0', [], own), `${url} 3.2.0 moved`);
  assert.equal(await find('3.2.0', [extendedList], own), `${DECKY_EXTENDED_URL} 3.1.1`);
});

test('a release of a named repository counts only when one file fits', () => {
  const { hub } = repoPlugin('x', 'owner/mine', 'https://github.com/owner/mine');
  const asset = (name: string) => ({
    name,
    digest: `sha256:${HASH}`,
    browser_download_url: `https://github.com/owner/mine/releases/download/v2/${name}`,
  });
  const releases = (...names: string[]) => [{ tag_name: 'v2', assets: names.map(asset) }];
  assert.equal(selectHubRelease(releases('a.zip', 'a.txt'), hub!)?.name, 'v2');
  assert.equal(selectHubRelease(releases('a.zip', 'b.zip'), hub!), null);
  assert.equal(selectHubRelease(releases('a.zip', 'b.zip'), { ...hub!, only: undefined })?.name, 'v2');
});

test('what an update wants more than the installed version', () => {
  const artifact = 'https://github.com/a/b/releases/download/v2/x.zip';
  const [mine, other] = ['https://github.com/a/b', 'https://github.com/c/d'];
  const wants = (updates: string | null = null, root = false) => ({ updates, root });
  const more = (now: ReturnType<typeof wants>, before: ReturnType<typeof wants> | null) =>
    wantsMore({ ...now, artifact, source: null, installed: before });
  assert.equal(more(wants(), wants()), null);
  assert.deepEqual(more(wants(null, true), wants()), { root: true, updates: undefined });
  assert.equal(more(wants(null, true), wants(null, true)), null);
  // the repository it comes from is no other address
  assert.equal(more(wants(mine), wants()), null);
  assert.equal(more(wants(other), wants(other)), null);
  assert.deepEqual(more(wants(other), wants(mine)), { root: false, updates: other });
  // a new plugin: only root asks, the window shows the rest
  assert.equal(more(wants(other), null), null);
  assert.deepEqual(more(wants(other, true), null), { root: true, updates: undefined });
  assert.equal(updatesElsewhere(other, artifact, other), undefined);
  assert.equal(repoOfSource('https://example.org/x.json'), undefined);
  assert.equal(sourceLabel(mine), 'github.com/a/b');
});

test('the category of a plugin comes from whichever list has one', () => {
  const hub = parseSource(
    {
      schemaVersion: 1,
      apps: [
        { id: 'a', name: 'Alpha', repo: 'me/alpha', category: 'Utilities' },
        { id: 'b', name: 'Beta', repo: 'me/beta', category: 'Performance' },
        { id: 'c', name: 'Gamma', repo: 'me/gamma' },
      ],
    },
    DECKYHUB_URL,
  );
  const release = (repo: string) => ({
    versions: [{ name: '1.0.0', hash: HASH, artifact: `https://github.com/${repo}/releases/download/v1/p.zip` }],
  });
  const own = parseSource(
    [
      storePlugin('Alpha', release('me/alpha')),
      storePlugin('Renamed', release('me/beta')),
      storePlugin('Gamma', release('other/gamma')),
    ],
    STORE,
  );
  const entries = storeEntries(
    [
      { url: STORE, plugins: own },
      { url: DECKYHUB_URL, plugins: hub },
    ],
    [],
    null,
  );
  assert.deepEqual(
    entries.map((entry) => [entry.plugin.name, entry.plugin.source === STORE, entry.category]),
    [
      ['Alpha', true, 'Utilities'],
      ['Renamed', true, 'Performance'],
      ['Gamma', true, undefined],
      ['Gamma', false, undefined],
    ],
  );
});

test('what installing a version means', () => {
  const versions = ['v1.3.0', '1.2.0', '1.1.0'];
  const kinds = (installed?: string, update?: string) =>
    versions.map((v) => installKind(installed, versions, v, update));
  assert.deepEqual(kinds(), ['INSTALL', 'INSTALL', 'INSTALL']);
  assert.deepEqual(kinds('1.2.0', 'v1.3.0'), ['UPDATE', 'REINSTALL', 'DOWNGRADE']);
  assert.deepEqual(kinds('1.3.0'), ['REINSTALL', 'DOWNGRADE', 'DOWNGRADE']);
  // older than all the list keeps, and newer
  assert.deepEqual(kinds('1.0.0', 'v1.3.0'), ['UPDATE', 'UPDATE', 'UPDATE']);
  assert.deepEqual(kinds('2.0.0'), ['DOWNGRADE', 'DOWNGRADE', 'DOWNGRADE']);
  // DeckyHub: before the release is looked up, and after that when the window was cancelled
  assert.equal(installKind('1.0.0', [], undefined, 'v1.3.0'), 'UPDATE');
  assert.equal(installKind('1.0.0', [], undefined, undefined), 'REINSTALL');
  assert.equal(installKind('1.0.0', ['v1.3.0'], 'v1.3.0', 'v1.3.0'), 'UPDATE');
  // versions that are no numbers: the list's order
  assert.equal(installKind('beta', ['gamma', 'beta', 'alpha'], 'gamma', undefined), 'UPDATE');
  assert.equal(installKind('beta', ['gamma', 'beta', 'alpha'], 'alpha', undefined), 'DOWNGRADE');
});

test('release notes: the versions after the installed one, newest first, as plain strings', () => {
  const releases = [
    { tag_name: 'v1.3.0', name: 'Big one', body: '- new option\n' },
    { tag_name: 'v1.2.0', name: '', body: null },
    { tag_name: 'v1.1.0', body: 'fixes' },
    { tag_name: 'v1.0.0', body: 'first' },
    { tag_name: 'v1.4.0', body: 'not yet offered' },
    { tag_name: 'v1.2.5', draft: true, body: 'draft' },
    { tag_name: 'nightly', body: 'no version' },
    { tag_name: 7, body: 'bad' },
    null,
  ];
  assert.deepEqual(releaseNotes(releases, '1.3.0', '1.0.0'), [
    { version: '1.3.0', title: 'Big one', text: '• new option' },
    { version: '1.2.0', title: 'v1.2.0', text: '' },
    { version: '1.1.0', title: 'v1.1.0', text: 'fixes' },
  ]);
  assert.deepEqual(
    releaseNotes(releases, 'v1.1.0').map((n) => n.text),
    ['fixes'],
  );
  assert.deepEqual(releaseNotes({ message: 'Not Found' }, '1.0.0'), []);
  assert.deepEqual(releaseNotes(releases, 'dev'), []);
  const many = Array.from({ length: 15 }, (_, i) => ({ tag_name: `v2.${i}.0`, body: `${i}` }));
  assert.equal(releaseNotes(many, '2.14.0', '1.0.0').length, 10);
  assert.equal(releaseNotes([{ tag_name: 'v1.0.0', body: 'x'.repeat(30_000) }], '1.0.0')[0].text.length, 20_000);
});

test('a GitHub repository as a source of its own', () => {
  for (const written of [
    'https://github.com/Owner/My.Plugin',
    ' https://github.com/Owner/My.Plugin/ ',
    'https://github.com/Owner/My.Plugin.git',
    'https://www.github.com/Owner/My.Plugin/releases/latest',
  ]) {
    assert.equal(sourceUrl(written), 'https://github.com/Owner/My.Plugin', written);
  }
  assert.equal(sourceUrl('https://example.org/list.json'), 'https://example.org/list.json');
  assert.equal(sourceUrl(' example.org:8080/list.json'), 'https://example.org:8080/list.json');
  assert.equal(sourceUrl('github.com/Owner/My.Plugin'), 'https://github.com/Owner/My.Plugin');
  for (const host of ['localhost:8000', 'mypc:8000', '192.168.1.2:80', 'xn--e1afmkfd.example', 'пример.рф', '[::1]'])
    assert.ok(isHttpUrl(httpsUrl(`${host}/p.zip`)), host);
  for (const none of ['', 'plugin', 'file:///x.y', 'javascript:a.b', '/home/deck/x.zip'])
    assert.ok(!isHttpUrl(sourceUrl(none)), none);
  assert.equal(repoOfSource(sourceUrl('https://github.com/Owner/My.Plugin/')), 'Owner/My.Plugin');
  assert.equal(sourceLabel('https://github.com/Owner/My.Plugin'), 'github.com/Owner/My.Plugin');

  const url = 'https://github.com/Owner/My.Plugin';
  const json = {
    name: 'My Plugin',
    author: 'Someone Else',
    publish: { description: 'D', image: 'https://i/x.png', tags: ['a'] },
  };
  const plugin = repoSourcePlugin(json, 'Owner/My.Plugin', url);
  assert.equal(plugin.name, 'My Plugin');
  assert.equal(plugin.author, 'Owner', "the repository's owner, not what plugin.json says");
  assert.equal(plugin.source, url);
  assert.equal(plugin.description, 'D');
  assert.deepEqual(plugin.tags, ['a']);
  assert.equal(plugin.hub?.repo, 'Owner/My.Plugin');
  assert.equal(repoSourcePlugin({ name: 'X', publish: { image: 'javascript:1' } }, 'a/b', url).image_url, '');
  assert.throws(() => repoSourcePlugin({ author: 'x' }, 'a/b', url), /no plugin.json/);
  assert.throws(() => repoSourcePlugin('<html>', 'a/b', url), /no plugin.json/);
});

test('release text loses its Markdown marks', () => {
  assert.equal(
    plainNote(
      "## What's new\r\n\r\n* **Fixed** the `fan` curve\r\n- See [the guide](https://x.y/z)\r\n  + nested\r\n\r\n\r\n---\r\n![shot](a.png)<!-- note -->\r\n#1 is not a heading, 2 * 3 * 4 stays",
    ),
    "What's new\n\n• Fixed the fan curve\n• See the guide\n  • nested\n\n#1 is not a heading, 2 * 3 * 4 stays",
  );
  assert.equal(
    plainNote(
      'Works on Decky <3.0 and >2.5, see <https://x.y/guide><br>\n## Support for C# ##\nFixed `__init__.py`\n* * *\n```py\n# comment\n- x\n```\ndone',
    ),
    'Works on Decky <3.0 and >2.5, see https://x.y/guide\nSupport for C#\nFixed __init__.py\n\n# comment\n- x\ndone',
  );
});

test("a plugin's own address never offers a prerelease, a repository added as a source does", async () => {
  const { listsFor } = load('store.tsx', {}, ['./sources/sources']);
  const url = 'https://github.com/owner/mine';
  const { lists } = await listsFor('P', undefined, [], { P: { url, agreed: true } });
  const beta = { tag_name: 'v2.0.0-beta.1', prerelease: true, assets: [asset('p.zip')] };
  const stable = { tag_name: 'v1.1.0', assets: [asset('p.zip')] };
  const { hub } = lists[0].plugins[0];
  assert.equal(selectHubRelease([beta], hub), null);
  assert.equal(selectHubRelease([beta, stable], hub)?.name, 'v1.1.0');
  const added = repoSourcePlugin({ name: 'P' }, 'owner/mine', url);
  assert.equal(selectHubRelease([beta], added.hub!)?.name, 'v2.0.0-beta.1');
});
