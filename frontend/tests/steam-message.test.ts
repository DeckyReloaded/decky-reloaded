import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { test } from 'node:test';

const core = (file: string) => readFileSync(new URL(`../../crates/drl-core/src/${file}`, import.meta.url), 'utf8');
const run = (code: string, scope: Record<string, any>) =>
  new Function(...Object.keys(scope), `return (${code}\n)`)(...Object.values(scope));

class FakeElement {
  children: FakeElement[] = [];
  style: any = {};
  id = '';
  textContent = '';
  parent?: FakeElement;
  listeners: Record<string, () => void> = {};
  append(child: FakeElement) {
    child.parent = this;
    this.children.push(child);
  }
  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((c) => c !== this);
  }
  setAttribute() {}
  addEventListener(name: string, listener: () => void) {
    this.listeners[name] = listener;
  }
}

/** Steam's Game Mode window, found as Steam has it now. */
function gameMode() {
  const body = new FakeElement();
  const buttons = new Set<(event: any) => void>();
  const win: any = {
    addEventListener: (name: string, f: any) => name === 'vgp_onbuttondown' && buttons.add(f),
    removeEventListener: (_: string, f: any) => buttons.delete(f),
  };
  win.document = {
    body,
    defaultView: win,
    createElement: () => new FakeElement(),
    getElementById: (id: string) => body.children.find((c) => c.id === id),
  };
  const tree = { m_ID: 'GamepadUI_Full_Root', Root: { Element: { ownerDocument: win.document } } };
  const window = { FocusNavController: { m_ActiveContext: { m_rgGamepadNavigationTrees: [tree] } } };
  let now = 0;
  const say = run(core('message.js'), { window, document: { title: 'SharedJSContext' }, Date: { now: () => now } });
  const press = (button: number) => {
    let taken = false;
    const event = { detail: { button }, preventDefault() {}, stopImmediatePropagation: () => (taken = true) };
    for (const f of [...buttons]) f(event);
    return taken;
  };
  return { body, say, press, buttons, wait: (ms: number) => (now += ms) };
}

const message = { title: 'Title', lines: ['One', 'Two'], close: 'Close' };

test('the message is there once, with its texts, and a touch closes it', () => {
  const { body, say, buttons } = gameMode();
  assert.equal(say(message, false), true);
  assert.equal(say(message, false), true);
  assert.equal(body.children.length, 1);
  assert.deepEqual(
    body.children[0].children.map((c) => c.textContent),
    ['Title', 'One', 'Two', 'Close'],
  );
  body.children[0].children[3].listeners.click();
  assert.equal(body.children.length, 0);
  assert.equal(buttons.size, 0);
});

test('A and B close it and go no further; other buttons, and one pressed as it comes up, go to Steam', () => {
  for (const button of [1, 2]) {
    const { body, say, press, wait } = gameMode();
    say(message, false);
    assert.equal(press(button), false);
    wait(1500);
    assert.equal(press(9), false);
    assert.equal(body.children.length, 1);
    assert.equal(press(button), true);
    assert.equal(body.children.length, 0);
    assert.equal(press(button), false);
  }
});

test('an update of the message does not bring a closed one back; null takes an open one away', () => {
  const { body, say } = gameMode();
  assert.equal(say(message, true), false);
  assert.equal(body.children.length, 0);
  say(message, false);
  assert.equal(say({ ...message, title: 'New' }, true), true);
  assert.equal(body.children[0].children[0].textContent, 'New');
  assert.equal(say(null, false), false);
  assert.equal(body.children.length, 0);
});

test('without the Game Mode window there is no message and no error', () => {
  const say = run(core('message.js'), { window: {}, document: { title: 'SharedJSContext' } });
  assert.equal(say(message, false), false);
});

test('what the core hears about Steam', async () => {
  const state = async (window: any, mode = 4) => {
    const SteamClient = { UI: { GetUIMode: async () => mode } };
    return JSON.parse(await run(core('steam_state.js'), { window, SteamClient, navigator: { language: 'pl' } }));
  };
  const App = { BFinishedInitBeforeLogin: () => true };
  const idle = { started: true, game_mode: true, locked: false, game: false, old: false, language: 'pl' };
  assert.deepEqual(await state({ App }), idle);
  assert.deepEqual(await state({ App }, 7), { ...idle, game_mode: false });
  assert.equal((await state({ App: { BFinishedInitBeforeLogin: () => false }, SteamUIStore: {} })).started, false);
  assert.equal((await state({})).started, false, 'nothing of Steam is there yet');
  assert.equal((await state({ App: {}, SteamUIStore: {} })).started, true, 'only the method has another name');
  assert.equal((await state({ App, SteamUIStore: { MainRunningApp: {} } })).game, true);
  assert.equal((await state({ App, webpackChunksteamui: [] })).old, true);
  assert.equal((await state({ App, securitystore: { IsLockScreenActive: () => true } })).locked, true);
});
