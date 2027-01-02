import assert from 'node:assert/strict';

import { test } from 'node:test';

import { byOrder, droppedOnto, linesAbove, movedInOrder } from '../src/utils/order.ts';

test('moving a plugin up and down, and staying at the ends', () => {
  const order = ['a', 'b', 'c'];
  assert.deepEqual(movedInOrder(order, 'b', -1), ['b', 'a', 'c']);
  assert.deepEqual(movedInOrder(order, 'b', 1), ['a', 'c', 'b']);
  assert.deepEqual(order, ['a', 'b', 'c']);
  assert.equal(movedInOrder(order, 'a', -1), null);
  assert.equal(movedInOrder(order, 'c', 1), null);
  assert.equal(movedInOrder(order, 'x', 1), null);
});

test('a plugin dropped onto another row takes its place; onto its own it stays', () => {
  const order = ['a', 'b', 'c', 'd'];
  assert.deepEqual(droppedOnto(order, 'a', 'c'), ['b', 'c', 'a', 'd']);
  assert.deepEqual(droppedOnto(order, 'd', 'b'), ['a', 'd', 'b', 'c']);
  assert.deepEqual(droppedOnto(order, 'b', 'b'), order);
});

test('a plugin that is not in the saved order comes last, where the core adds it', () => {
  const sorted = ['new', 'b', 'newer', 'a'].sort((x, y) => byOrder(['a', 'b'], x, y));
  assert.deepEqual(sorted, ['a', 'b', 'new', 'newer']);
});

test('a line stays when its plugin is hidden, and never tops the list', () => {
  const names = ['a', 'b', 'c', 'd'];
  assert.deepEqual(linesAbove(names, [], ['a', 'c']), ['c']);
  assert.deepEqual(linesAbove(names, ['b'], ['b']), ['c']);
  assert.deepEqual(linesAbove(names, ['a'], ['b']), []);
  assert.deepEqual(linesAbove(names, ['d'], ['d']), []);
});
