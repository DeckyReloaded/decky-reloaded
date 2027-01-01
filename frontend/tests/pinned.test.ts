import assert from 'node:assert/strict';
import { test } from 'node:test';

import { MOST_PINNED, pinnedTabs } from '../src/utils/pinned.ts';

const plugins = ['A', 'B', 'C', 'D'].map((name) => ({ name, content: {} }));
const names = (pinned: string[], from: { name: string; content?: unknown }[] = plugins) =>
  pinnedTabs(pinned, from).map((plugin) => plugin.name);

test('tabs are in the order of pinning', () => {
  assert.deepEqual(names(['C', 'A']), ['C', 'A']);
});

test('no tab for a plugin that does not run or has no panel', () => {
  assert.deepEqual(names(['Gone', 'A', 'B'], [plugins[0], { name: 'B' }]), ['A']);
});

test('at most so many', () => {
  assert.equal(names(['A', 'B', 'C', 'D']).length, MOST_PINNED);
});
