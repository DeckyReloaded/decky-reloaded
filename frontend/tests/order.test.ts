import assert from 'node:assert/strict';

import { test } from 'node:test';

import { byOrder, movedInOrder } from '../src/utils/order.ts';

test('moving a plugin up and down, and staying at the ends', () => {
  const order = ['a', 'b', 'c'];
  assert.deepEqual(movedInOrder(order, 'b', -1), ['b', 'a', 'c']);
  assert.deepEqual(movedInOrder(order, 'b', 1), ['a', 'c', 'b']);
  assert.deepEqual(order, ['a', 'b', 'c']);
  assert.equal(movedInOrder(order, 'a', -1), null);
  assert.equal(movedInOrder(order, 'c', 1), null);
  assert.equal(movedInOrder(order, 'x', 1), null);
});

test('a plugin that is not in the saved order comes last, where the core adds it', () => {
  const sorted = ['new', 'b', 'newer', 'a'].sort((x, y) => byOrder(['a', 'b'], x, y));
  assert.deepEqual(sorted, ['a', 'b', 'new', 'newer']);
});
