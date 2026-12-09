import assert from 'node:assert/strict';

import { test } from 'node:test';

import { CRASH_WINDOW_MS, CrashGuard } from '../src/utils/crash-guard.ts';

test('retries first, then disables, then shows the crash screen', () => {
  const guard = new CrashGuard();
  assert.equal(guard.decide('A', 0), 'retry');
  assert.equal(guard.decide('A', 1000), 'disable');
  assert.equal(guard.decide('A', 2000), 'show');
});

test('counts each plugin separately', () => {
  const guard = new CrashGuard();
  assert.equal(guard.decide('A', 0), 'retry');
  assert.equal(guard.decide('B', 10), 'retry');
  assert.equal(guard.decide('A', 20), 'disable');
});

test('a crash long after the last one starts over', () => {
  const guard = new CrashGuard();
  assert.equal(guard.decide('A', 0), 'retry');
  assert.equal(guard.decide('A', CRASH_WINDOW_MS), 'retry');
  assert.equal(guard.decide('A', CRASH_WINDOW_MS + 1), 'disable');
});
