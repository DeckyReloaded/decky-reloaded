import assert from 'node:assert/strict';

import { test } from 'node:test';

import * as sources from '../src/sources/sources.ts';
import { load } from './load.ts';

const release = (version: string) => ({
  tag_name: version,
  assets: [{ name: 'p.zip', browser_download_url: `https://x/${version}.zip` }],
});

/** The store with DeckyHub's index as `index` answers it; GitHub knows version v2 of everything. */
function store(t: any, index: () => Promise<Response>) {
  const asked = { index: 0, github: [] as string[] };
  const kept = new Map<string, string>();
  t.mock.timers.enable({ apis: ['setTimeout'] });
  t.mock.method(globalThis, 'fetch', async (url: string) => {
    assert.equal(url, sources.DECKYHUB_RELEASES_URL);
    asked.index++;
    return index();
  });
  const before = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  const storage = { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) };
  Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true });
  t.after(() =>
    before ? Object.defineProperty(globalThis, 'localStorage', before) : delete (globalThis as any).localStorage,
  );
  (globalThis as any).DeckyBackend = {
    call: async (_route: string, repo: string) => {
      asked.github.push(repo);
      return { status: 200, headers: {}, body: JSON.stringify([release('v2')]) };
    },
  };
  t.after(() => delete (globalThis as any).DeckyBackend);
  const { getLatestVersion } = load('store.tsx', { './sources/sources': sources });
  const latest = async (repo: string, source = sources.DECKYHUB_URL) =>
    (await getLatestVersion({ name: repo, source, aliases: [], hub: { repo, include: ['.zip'], exclude: [] } }))?.name;
  return { asked, latest };
}

test("one download of DeckyHub's index answers for its plugins; GitHub only for one it does not have", async (t) => {
  const releases = { 'o/a': [release('v1')], 'o/b': [release('v1')] };
  const { asked, latest } = store(t, async () => Response.json({ generatedAt: new Date().toISOString(), releases }));
  assert.deepEqual(await Promise.all(['O/A', 'o/b', 'o/c'].map((repo) => latest(repo))), ['v1', 'v1', 'v2']);
  assert.deepEqual(asked, { index: 1, github: ['o/c'] });
  // A repository the user added as a source is not DeckyHub's.
  assert.equal(await latest('o/mine', 'https://github.com/o/mine'), 'v2');
  assert.deepEqual(asked, { index: 1, github: ['o/c', 'o/mine'] });
});

for (const [what, index] of Object.entries({
  missing: async () => new Response('404: Not Found', { status: 404 }),
  'not JSON': async () => new Response('<html>'),
  unreachable: async () => Promise.reject(new TypeError('Failed to fetch')),
}))
  test(`GitHub is asked when the index is ${what}`, async (t) => {
    const { asked, latest } = store(t, index);
    assert.equal(await latest('o/a'), 'v2');
    assert.deepEqual(asked.github, ['o/a']);
  });
