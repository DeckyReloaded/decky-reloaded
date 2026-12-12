import assert from 'node:assert/strict';

import { test } from 'node:test';

import { SCOPE_FINDERS, withScopeFinders } from '../src/dfl-stable.ts';

test('stable Steam gets the 5.x scope finders, which find nothing there', () => {
  const moduleScopes = new Map();
  const findVar = (f: (v: unknown) => boolean) => [...moduleScopes.values()].find(f);
  const system = Object.fromEntries(SCOPE_FINDERS.map((n) => [n, n == 'findVar' ? findVar : () => undefined]));
  const own = () => 'webpack';
  const dfl = withScopeFinders({ findModuleExport: own, findScope: own }, system) as Record<string, any>;
  assert.equal(dfl.findModuleExport, own);
  assert.equal(dfl.findScope, own, 'what 4.x has stays');
  assert.equal(
    dfl.findVar((v: unknown) => !!v),
    undefined,
  );
  for (const n of SCOPE_FINDERS) assert.equal(typeof dfl[n], 'function', n);
});
