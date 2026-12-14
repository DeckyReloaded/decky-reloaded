import assert from 'node:assert/strict';

import { test } from 'node:test';

import {
  LOOKUPS_CACHE_KEY,
  LOOKUPS_REFRESH_MS,
  compileMatcher,
  compileWay,
  parseLookups,
  readCachedLookups,
  refreshLookups,
} from '../src/steam-lookups.ts';

function Renderer() {
  return 'controller:`notification`,method:';
}
const routerModule = {
  a: 'router-backstack',
  Route: function Route() {
    return 'routePath:e.match?.path.x';
  },
};
const classModule = { TabCount: 'tc_1', TabTitle: 'tt_1' };

// a fake @decky/ui over a few "modules"
const values = [Renderer, routerModule, classModule, 'router-backstack'];
const dfl = {
  findVar: (f: (v: any) => boolean) => values.find(f),
  findModuleExport: (f: (v: any) => boolean) => values.find(f),
  findModule: (f: (v: any) => boolean) => [routerModule, classModule].find(f),
  findModuleByExport: (f: (v: any) => boolean) => [routerModule, classModule].find((m) => Object.values(m).some(f)),
};

const file = (lookups: unknown) => ({ format: 1, lookups });

test('matchers: includes, regex, equals, keys', () => {
  assert.equal(compileMatcher({ of: 'fn', includes: 'controller:`notification`' })(Renderer), true);
  assert.equal(compileMatcher({ of: 'fn', regex: 'method:$' })(Renderer), false);
  assert.equal(compileMatcher({ of: 'value', equals: 'router-backstack' })('router-backstack'), true);
  assert.equal(compileMatcher({ of: 'value', equals: 'router-backstack' })(Renderer), false);
  assert.equal(compileMatcher({ keys: ['TabCount', 'TabTitle'] })(classModule), true);
  assert.equal(compileMatcher({ keys: ['TabCount', 'Missing'] })(classModule), false);
  assert.equal(compileMatcher({ of: 'type', includes: 'x' })(null), false);
});

test('ways: find, pick, get and builds', () => {
  const { lookups, errors } = parseLookups(
    file({
      toast: [{ find: 'var', match: { of: 'fn', includes: 'controller:`notification`' }, builds: ['esm'] }],
      route: [
        {
          find: 'moduleByExport',
          match: { of: 'value', equals: 'router-backstack' },
          minExports: 1,
          pick: { of: 'fn', regex: 'routePath:[\\w$]+\\.match\\?\\.path' },
        },
      ],
      tab: [{ find: 'module', match: { keys: ['TabCount', 'TabTitle'] }, get: 'TabCount' }],
    }),
  );
  assert.deepEqual(errors, []);
  assert.equal(compileWay(lookups.toast[0], dfl, 'esm')(), Renderer);
  assert.equal(compileWay(lookups.toast[0], dfl, 'webpack')(), undefined);
  assert.equal(compileWay(lookups.route[0], dfl, 'webpack')(), routerModule.Route);
  assert.equal(compileWay(lookups.tab[0], dfl, 'esm')(), 'tc_1');
});

test('a way whose @decky/ui function is missing throws (findInSteam moves on)', () => {
  const way = parseLookups(file({ a: [{ find: 'scopeByVar', match: { of: 'type', includes: 'X' } }] })).lookups.a[0];
  assert.throws(() => compileWay(way, dfl, 'webpack')());
});

test('invalid ways are dropped, valid ones kept', () => {
  const { lookups, errors } = parseLookups(
    file({
      a: [
        { find: 'eval', match: { of: 'fn', includes: 'x' } },
        { find: 'var', match: { of: 'fn', includes: 'x', regex: 'y' } },
        { find: 'var', match: { of: 'fn', regex: '(' } },
        { find: 'var', match: { of: 'code', includes: 'x' } },
        { find: 'var', match: { of: 'fn', includes: 'ok' } },
      ],
      b: 'nope',
    }),
  );
  assert.equal(errors.length, 5);
  assert.equal(lookups.a.length, 1);
  assert.equal(lookups.b, undefined);
  assert.deepEqual(parseLookups({ format: 2, lookups: {} }).errors, ['not a format 1 lookups file']);
});

test('data cannot add ways for a lookup whose result is not one thing (toast-classes is a pair)', () => {
  const way = { find: 'module', match: { keys: ['ShortTemplate'] } };
  const { lookups, errors } = parseLookups(file({ 'toast-classes': [way], other: [way] }));
  assert.equal(lookups['toast-classes'], undefined);
  assert.equal(lookups.other.length, 1);
  assert.deepEqual(errors, ['toast-classes: only the loader can find this']);
});

function memoryStorage(initial?: unknown) {
  const items = new Map<string, string>();
  if (initial) items.set(LOOKUPS_CACHE_KEY, JSON.stringify(initial));
  return {
    getItem: (k: string) => items.get(k) ?? null,
    setItem: (k: string, v: string) => void items.set(k, v),
    items,
  };
}

const okFile = file({ a: [{ find: 'var', match: { of: 'fn', includes: 'x' } }] });

test('refresh downloads, caches and serves from cache until stale', async () => {
  const storage = memoryStorage();
  let calls = 0;
  const fetch = async () => {
    calls++;
    return new Response(JSON.stringify(okFile));
  };
  assert.equal((await refreshLookups({ fetch, storage, now: 1000 })).result, 'updated');
  assert.equal(readCachedLookups(storage).a.length, 1);
  assert.equal((await refreshLookups({ fetch, storage, now: 2000 })).result, 'fresh');
  assert.equal((await refreshLookups({ fetch, storage, now: 1000 + LOOKUPS_REFRESH_MS })).result, 'updated');
  assert.equal(calls, 2);
});

test('a failed or bad download keeps the old cache', async () => {
  const storage = memoryStorage({ fetchedAt: 0, data: okFile });
  const now = LOOKUPS_REFRESH_MS * 2;
  const notFound = async () => new Response('Not Found', { status: 404 });
  assert.equal((await refreshLookups({ fetch: notFound, storage, now })).result, 'failed');
  const wrongFormat = async () => new Response(JSON.stringify({ format: 9 }));
  assert.equal((await refreshLookups({ fetch: wrongFormat, storage, now })).result, 'failed');
  const offline = async () => {
    throw new TypeError('Failed to fetch');
  };
  assert.equal((await refreshLookups({ fetch: offline, storage, now })).result, 'failed');
  assert.equal(readCachedLookups(storage).a.length, 1);
});

test('a broken cache reads as empty', () => {
  const storage = memoryStorage();
  storage.items.set(LOOKUPS_CACHE_KEY, '{not json');
  assert.deepEqual(readCachedLookups(storage), {});
});
