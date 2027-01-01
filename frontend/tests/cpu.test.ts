import assert from 'node:assert/strict';
import { test } from 'node:test';

import { cpuPercent } from '../src/utils/cpu.ts';

test('percent of one core between two readings', () => {
  assert.deepEqual(cpuPercent({ A: 100, B: 50 }, { A: 150, B: 50 }, 5), { A: 10, B: 0 });
});

test('nothing for a new plugin, no less than 0 for a restarted one', () => {
  assert.deepEqual(cpuPercent({ A: 900 }, { A: 10, New: 40 }, 5), { A: 0 });
});
