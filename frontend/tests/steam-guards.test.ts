import assert from 'node:assert/strict';

import { test } from 'node:test';

import {
  APP_METHODS_MISSING_MS,
  APP_STILL_STARTING_MS,
  gamepadRouteLists,
  jsxRuntimeOf,
  nextNotificationId,
  qamTabsOf,
  spWindowDied,
  waitFor,
  waitForSteamApp,
} from '../src/utils/steam-guards.ts';

// a clock that moves only when the code sleeps
function fakeTime() {
  let t = 0;
  return { now: () => t, sleep: async (ms: number) => void (t += ms) };
}

test('the wait for Steam ends when App says its start is done', async () => {
  const time = fakeTime();
  const app = { BFinishedInitBeforeLogin: () => time.now() >= 1000 };
  assert.equal(await waitForSteamApp(() => app, time.sleep, time.now), 'ready');
  assert.ok(time.now() >= 1000 && time.now() < 1100);
});

test('the older method name still counts', async () => {
  const time = fakeTime();
  const app = { BFinishedInitStageOne: () => true };
  assert.equal(await waitForSteamApp(() => app, time.sleep, time.now), 'ready');
  assert.equal(time.now(), 0);
});

test('without either method the wait goes on after a while instead of forever', async () => {
  const time = fakeTime();
  assert.equal(await waitForSteamApp(() => ({ BFinishedInitRenamed: () => true }), time.sleep, time.now), 'no-methods');
  assert.ok(time.now() >= APP_METHODS_MISSING_MS && time.now() < APP_STILL_STARTING_MS);
  const time2 = fakeTime();
  assert.equal(await waitForSteamApp(() => undefined, time2.sleep, time2.now), 'no-methods');
});

test('a Steam that never finishes starting is waited for much longer', async () => {
  const time = fakeTime();
  const app = { BFinishedInitBeforeLogin: () => false };
  assert.equal(await waitForSteamApp(() => app, time.sleep, time.now), 'still-starting');
  assert.ok(time.now() >= APP_STILL_STARTING_MS);
});

test('the JSX runtime is Steam’s when found, else built on React.createElement', () => {
  const React = { Fragment: Symbol('f'), createElement: (type: any, props: any) => ({ type, props }) };
  const full = { jsx: () => 1, jsxs: () => 2, Fragment: React.Fragment };
  assert.equal(jsxRuntimeOf(full, React), full);
  const single = { jsx: () => 1 };
  assert.deepEqual(jsxRuntimeOf(single, React), { jsx: single.jsx, jsxs: single.jsx, Fragment: React.Fragment });

  const fallback = jsxRuntimeOf(undefined, React);
  assert.equal(fallback.Fragment, React.Fragment);
  assert.deepEqual(fallback.jsx('div', { children: 'a' }), { type: 'div', props: { children: 'a' } });
  assert.deepEqual(fallback.jsxs('div', { children: ['a'] }, 'k'), {
    type: 'div',
    props: { children: ['a'], key: 'k' },
  });
});

test('waitFor gives up after its time and counts a throw as not yet', async () => {
  const time = fakeTime();
  assert.equal(await waitFor(() => time.now() >= 500, 10_000, time.sleep, 100, time.now), true);
  assert.equal(time.now(), 500);
  const time2 = fakeTime();
  const throws = () => {
    throw new Error('renamed');
  };
  assert.equal(await waitFor(throws, 2000, time2.sleep, 100, time2.now), false);
  assert.equal(time2.now(), 2000);
});

test('Steam’s window counts as died only when findSP misses it and it really closed', () => {
  assert.equal(spWindowDied({ closed: true }, undefined), true);
  assert.equal(spWindowDied({ closed: false }, undefined), false, 'only findSP stopped matching');
  assert.equal(spWindowDied({ closed: true }, {}), false, 'a new window was found');
  assert.equal(spWindowDied(undefined, undefined), false, 'never found');
});

test('the route lists are taken only when both are arrays', () => {
  const main = [1];
  const ingame = [2];
  const tree = (...lists: any[]) => ({ props: { children: lists.map((children) => ({ props: { children } })) } });
  assert.deepEqual(gamepadRouteLists(tree(main, ingame)), { main, ingame });
  assert.deepEqual(gamepadRouteLists(tree(main)), { main, ingame: undefined });
  assert.deepEqual(gamepadRouteLists(tree({})), { main: undefined, ingame: undefined });
  assert.deepEqual(gamepadRouteLists(undefined), { main: undefined, ingame: undefined });
});

test('the Quick Access tabs are an array or nothing', () => {
  const tabs = [{ key: 1 }];
  assert.equal(qamTabsOf({ props: { tabs } }), tabs);
  assert.equal(qamTabsOf(undefined), undefined);
  assert.equal(qamTabsOf({ props: { rgTabs: tabs } }), undefined);
  assert.equal(qamTabsOf({ props: { tabs: {} } }), undefined);
});

test('a toast gets an id even without Steam’s NotificationStore', () => {
  const store = { m_nNextTestNotificationID: 7 };
  assert.equal(nextNotificationId(store), 7);
  assert.equal(store.m_nNextTestNotificationID, 8);
  assert.equal(nextNotificationId(undefined), 0);
});
