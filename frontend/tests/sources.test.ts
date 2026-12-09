import assert from 'node:assert/strict';

import { test } from 'node:test';

import {
  DECKYHUB_URL,
  DECKY_EXTENDED_URL,
  DECKY_RELOADED_LIST_URL,
  GithubRateLimitError,
  RELEASE_FRESH_MS,
  detectFormat,
  fetchHubRelease,
  findSourcePlugin,
  mergePlugins,
  parseSource,
  resolveSources,
  selectHubRelease,
  sortPlugins,
  sourcesToSetting,
  versionFromTag,
} from '../src/sources/sources.ts';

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
    DECKY_RELOADED_LIST_URL,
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

test('sorts merged plugins by name', () => {
  const plugins = parseSource([storePlugin('b'), storePlugin('A'), storePlugin('c')], STORE);
  assert.deepEqual(
    sortPlugins(plugins, 'name', 'asc').map((p) => p.name),
    ['A', 'b', 'c'],
  );
  assert.deepEqual(
    sortPlugins(plugins, 'name', 'desc').map((p) => p.name),
    ['c', 'b', 'A'],
  );
});

test('sources: defaults, saved order, legacy custom store URL', () => {
  assert.deepEqual(resolveSources(null, 0, null), [
    { url: DECKY_RELOADED_LIST_URL, enabled: true, builtin: true },
    { url: DECKYHUB_URL, enabled: true, builtin: true },
    { url: DECKY_EXTENDED_URL, enabled: true, builtin: true },
  ]);

  const saved = [
    { url: DECKYHUB_URL, enabled: false },
    { url: 'https://mine.example/list.json', enabled: true },
    { url: 'ftp://bad.example', enabled: true },
    { url: 'https://mine.example/list.json', enabled: false },
  ];
  const list = resolveSources(saved, 2, 'https://custom.example/plugins');
  assert.deepEqual(list, [
    { url: DECKYHUB_URL, enabled: false, builtin: true },
    { url: 'https://mine.example/list.json', enabled: true },
    { url: DECKY_RELOADED_LIST_URL, enabled: true, builtin: true },
    { url: DECKY_EXTENDED_URL, enabled: true, builtin: true },
    { url: 'https://custom.example/plugins', enabled: true, legacy: true },
  ]);
  assert.deepEqual(sourcesToSetting(list), [
    { url: DECKYHUB_URL, enabled: false },
    { url: 'https://mine.example/list.json', enabled: true },
    { url: DECKY_RELOADED_LIST_URL, enabled: true },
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
  const calls: Record<string, string>[] = [];
  let reply: () => Response = () => new Response(JSON.stringify(release), { status: 200, headers: { ETag: '"e1"' } });
  const deps = {
    fetch: async (_url: string, init: { headers: Record<string, string> }) => (calls.push(init.headers), reply()),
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
  assert.equal(calls[1]['If-None-Match'], '"e1"');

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
