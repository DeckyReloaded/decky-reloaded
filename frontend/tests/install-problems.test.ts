import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { test } from 'node:test';

import { installProblems, uninstallLeft } from '../src/utils/install-problems.ts';

const texts = (language: string) =>
  JSON.parse(readFileSync(new URL(`../../backend/decky_loader/locales/${language}.json`, import.meta.url), 'utf8'))
    .PluginLoader.install_problem;

// like i18next: the text of a key, with {{name}} and {{detail}} filled in
const translate = (language: string) => (key: string, args: { name: string; detail: string }) =>
  (texts(language)[key.split('.').pop()!] as string).replace(/{{(\w+)}}/g, (_, k: 'name' | 'detail') => args[k]);

test('each problem in the panel language, by where it failed', () => {
  const answer = JSON.stringify([
    { name: 'A', step: 'download', detail: 'the download failed: 404' },
    { name: 'B', step: 'something new', detail: 'odd' },
  ]);
  const shown = installProblems(answer, translate('pl-PL')).split('\n');
  assert.equal(shown.length, 2);
  assert.ok(shown[0].startsWith('A'), shown[0]);
  assert.ok(!shown[0].includes('404'), 'the reason is said, not the English detail');
  assert.ok(shown[1].includes('odd'), 'an unknown step keeps the detail');
});

test('any other answer is shown as it is', () => {
  assert.equal(installProblems('A: SHA-256 Mismatch', translate('en-US')), 'A: SHA-256 Mismatch');
  assert.equal(installProblems('{"a": 1}', translate('en-US')), '{"a": 1}');
});

test('every step has a text in English and Polish', () => {
  for (const language of ['en-US', 'pl-PL']) {
    for (const step of ['expired', 'download', 'checksum', 'unpack', 'blocked', 'remote_binary', 'other']) {
      assert.equal(typeof texts(language)[step], 'string', `${language} ${step}`);
    }
  }
});

test('what an uninstall left behind', () => {
  assert.deepEqual(
    uninstallLeft(
      'cannot remove /home/deck/homebrew/plugins/X: Operation not permitted (os error 1); cannot remove /home/deck/.config/X: y; cannot remove /var/tmp/x: y',
    ),
    ['plugins/X', '~/.config/X', '/var/tmp/x'],
  );
  assert.deepEqual(uninstallLeft('the host is gone'), []);
});
