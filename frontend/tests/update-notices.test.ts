import assert from 'node:assert/strict';

import { test } from 'node:test';

import { gameRuns } from '../src/utils/steam-guards.ts';
import { load } from './load.ts';

/** The notices of one start of Steam; `settings` stay over the next one. */
function start(settings: Record<string, any>, free = async () => {}) {
  const { UpdateNotices } = load('utils/update-notices.ts', {
    './settings': {
      getSetting: async (key: string, def: any) => settings[key] ?? def,
      setSetting: async (key: string, value: any) => void (settings[key] = value),
    },
  });
  return new UpdateNotices(free);
}

test('an update is announced once, also after a restart; a newer one again', async () => {
  const settings = {};
  const shown: any[] = [];
  const announce = (updates: any) =>
    start(settings).announce(
      'x',
      () => updates,
      (now: any) => shown.push(now),
    );
  await announce({ A: '1.1', B: '2.0' });
  await announce({ A: '1.1', B: '2.0' });
  await announce({ B: '2.0' });
  await announce({});
  assert.deepEqual(shown, [{ A: '1.1', B: '2.0' }]);
  await announce({ A: '1.2', B: '2.0' });
  await announce({ A: '1.2', B: '2.0' });
  assert.deepEqual(shown.slice(1), [{ A: '1.2', B: '2.0' }]);
});

test('during a game nothing is shown; after it, once, what there is then', async () => {
  let over = () => {};
  const game = new Promise<void>((r) => (over = r));
  const notices = start({}, () => game);
  const shown: any[] = [];
  let updates: any = { A: '1.1' };
  const checks = [1, 2].map(() =>
    notices.announce(
      'x',
      () => updates,
      (now: any) => shown.push(now),
    ),
  );
  await new Promise((r) => setTimeout(r, 5));
  assert.deepEqual(shown, []);
  updates = { A: '1.2' };
  over();
  await Promise.all(checks);
  assert.deepEqual(shown, [{ A: '1.2' }]);
});

test('an update installed during the game is not announced after it', async () => {
  let updates: any = { A: '1.1' };
  const notices = start({}, async () => void (updates = {}));
  await notices.announce(
    'x',
    () => updates,
    () => assert.fail('shown'),
  );
});

test('without word from Steam no game runs', () => {
  assert.equal(gameRuns(undefined), false);
  assert.equal(gameRuns({}), false);
  const throws = Object.defineProperty({}, 'MainRunningApp', {
    get() {
      throw new Error('renamed');
    },
  });
  assert.equal(gameRuns(throws), false);
  assert.equal(gameRuns({ MainRunningApp: { appid: 1 } }), true);
});
