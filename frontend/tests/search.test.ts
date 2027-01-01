import assert from 'node:assert/strict';
import { test } from 'node:test';

import { fitsSearch } from '../src/utils/search.ts';

test('a name fits with or without spaces and punctuation', () => {
  assert.ok(fitsSearch('TabMaster', [], 'tab master'));
  assert.ok(fitsSearch('Tab Master', [], 'tabmaster'));
  assert.ok(fitsSearch('SteamGridDB', [], ' steam-grid '));
  assert.ok(fitsSearch('TabMaster', [], ''));
});

test('other texts fit only as written', () => {
  assert.ok(fitsSearch('A', ['Sorts your library'], 'your lib'));
  assert.ok(!fitsSearch('A', ['Sorts your library'], 'yourlib'));
  assert.ok(!fitsSearch('TabMaster', [], '++'));
});
