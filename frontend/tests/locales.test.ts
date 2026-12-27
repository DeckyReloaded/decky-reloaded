import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';

import { test } from 'node:test';

const dir = new URL('../../backend/decky_loader/locales/', import.meta.url);
const PLURAL = ['_zero', '_one', '_two', '_few', '_many', '_other'];

const flat = (d: Record<string, unknown>, p = ''): Record<string, string> =>
  Object.entries(d).reduce(
    (out, [k, v]) =>
      typeof v === 'object' && v
        ? { ...out, ...flat(v as Record<string, unknown>, `${p}${k}.`) }
        : { ...out, [`${p}${k}`]: v as string },
    {} as Record<string, string>,
  );
const load = (file: string) => flat(JSON.parse(readFileSync(new URL(file, dir), 'utf8')));
const baseOf = (key: string) => PLURAL.find((s) => key.endsWith(s)) && key.slice(0, key.lastIndexOf('_'));
const fields = (text: string) => [...text.matchAll(/{{\s*(\w+)\s*}}/g)].map((m) => m[1]).sort();

const en = load('en-US.json');
const singles = Object.keys(en).filter((k) => !baseOf(k));
const groups = [
  ...new Set(
    Object.keys(en)
      .map(baseOf)
      .filter((b): b is string => !!b),
  ),
];

for (const file of readdirSync(dir).filter((f) => f.endsWith('.json') && f !== 'en-US.json')) {
  const lang = file.replace('.json', '');
  test(`${lang} has every text, with the same {{fields}}`, () => {
    const texts = load(file);
    const missing = singles.filter((k) => !texts[k]);
    assert.deepEqual(missing, [], `missing in ${lang}`);
    for (const k of singles) assert.deepEqual(fields(texts[k]), fields(en[k]), `${lang} ${k}`);
  });
  test(`${lang} has every plural form its language uses`, () => {
    const texts = load(file);
    const forms = new Intl.PluralRules(lang).resolvedOptions().pluralCategories;
    for (const base of groups) {
      for (const form of forms) {
        const text = texts[`${base}_${form}`];
        assert.ok(text, `${lang} ${base}_${form}`);
        // a form may leave out {{count}} (Polish "1 plugin"), never add a field no English form has
        const allowed = new Set(PLURAL.flatMap((s) => fields(en[base + s] ?? '')));
        for (const f of fields(text)) assert.ok(allowed.has(f), `${lang} ${base}_${form}: {{${f}}}`);
      }
    }
  });
}
