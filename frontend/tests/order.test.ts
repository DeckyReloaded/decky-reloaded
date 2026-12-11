import assert from 'node:assert/strict';

import { test } from 'node:test';

import { movedInOrder } from '../src/utils/order.ts';

test('moving a plugin up and down, and staying at the ends', () => {
  const order = ['a', 'b', 'c'];
  assert.deepEqual(movedInOrder(order, 'b', -1), ['b', 'a', 'c']);
  assert.deepEqual(movedInOrder(order, 'b', 1), ['a', 'c', 'b']);
  assert.deepEqual(order, ['a', 'b', 'c']);
  assert.equal(movedInOrder(order, 'a', -1), null);
  assert.equal(movedInOrder(order, 'c', 1), null);
  assert.equal(movedInOrder(order, 'x', 1), null);
});
