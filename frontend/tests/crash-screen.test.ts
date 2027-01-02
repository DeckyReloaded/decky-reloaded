import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { test } from 'node:test';

import { ENGLISH, crashKind, fill, leftOut, mainActions, nextButton } from '../src/utils/crash-screen.ts';

const texts = (language: string) =>
  JSON.parse(readFileSync(new URL(`../../backend/decky_loader/locales/${language}.json`, import.meta.url), 'utf8'))
    .CrashScreen;

test('the cause decides the main action', () => {
  const main = (source: [string, boolean, boolean], loaded: boolean) => mainActions(crashKind(source, loaded, true))[0];
  assert.equal(main(['Steam', false, true], false), 'retry');
  assert.equal(main(['the DeckyReloaded frontend', false, false], false), 'retry');
  assert.equal(main(['X', true, false], true), 'turn_off');
  assert.equal(main(['X', true, false], false), 'restart_steam');
  // a plugin that changed Steam's own parts leaves no trace
  assert.equal(crashKind(['Steam', false, true], false, true), 'steam_plugins');
  assert.ok(mainActions('steam_plugins').includes('all_off'));
  assert.equal(crashKind(['Steam', false, true], false, false), 'steam');
});

test('a value in Arabic text keeps its own direction', () => {
  assert.equal(
    fill(texts('ar-AA').go_back, { version: '1.0.0-pre.3' }).match(/\u2068.*\u2069/)?.[0],
    '\u20681.0.0-pre.3\u2069',
  );
  assert.equal(fill(texts('en-US').go_back, { version: '1.0.0-pre.3' }), 'Back to 1.0.0-pre.3');
});

test('the gamepad goes by rows and stays at the ends', () => {
  const box = (left: number, top: number, width = 100) => ({ left, top, width, height: 40 });
  // two buttons; a wide row; two buttons at the right
  const boxes = [box(0, 0), box(120, 0), box(0, 60, 600), box(380, 120), box(500, 120)];
  const go = (from: number, ...directions: ('up' | 'down' | 'left' | 'right')[]) =>
    directions.reduce((at, direction) => nextButton(boxes, at, direction), from);
  assert.equal(go(0, 'right'), 1);
  assert.equal(go(1, 'right'), 1);
  assert.equal(go(0, 'up'), 0);
  assert.equal(go(0, 'down'), 2);
  assert.equal(go(0, 'down', 'down'), 3);
  assert.equal(go(0, 'down', 'down', 'right'), 4);
  assert.equal(go(4, 'left', 'left'), 3);
  assert.equal(go(4, 'up', 'up'), 1);
  assert.equal(go(4, 'down'), 4);
});

test('the texts are the same as in the translations', () => {
  assert.deepEqual(ENGLISH, texts('en-US'));
  assert.deepEqual(Object.keys(texts('pl-PL')).sort(), Object.keys(ENGLISH).sort());
  assert.equal(fill('{{a}} and {{b}}', { a: '$&' }), '$& and {{b}}');
});

test('an update that wants more, replaces another plugin or was refused is left out', () => {
  const checks = [{ more: false }, { more: true }, { error: {} }, { same_folder: {} }];
  assert.deepEqual(
    leftOut<{ more?: boolean; error?: object; same_folder?: object }>(checks, (check) => check.more),
    [1, 2, 3],
  );
});
