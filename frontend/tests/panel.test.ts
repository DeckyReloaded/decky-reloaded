import assert from 'node:assert/strict';

import { test } from 'node:test';

import { putDeckyTabs } from '../src/utils/steam-guards.ts';
import { elements, fakeReact, load } from './load.ts';

const g = globalThis as any;
const settle = () => new Promise((r) => setTimeout(r, 5));

test('Quick Access: the array of Steam always has each loader tab once, after its own', () => {
  const own = [{ key: 0 }, { key: 5 }];
  const steam: any[] = [...own];
  const tab = (key: number) => ({ key, decky: true });
  const keys = () => steam.map((t) => t.key);
  putDeckyTabs(steam, [tab(7)]);
  const first = steam[2];
  putDeckyTabs(steam, [tab(7)]);
  putDeckyTabs(steam, [tab(7), tab(8)]);
  assert.deepEqual(keys(), [0, 5, 7, 8]);
  assert.equal(steam[2], first, 'a tab that is there stays as it is');
  putDeckyTabs(steam, [tab(7)]);
  assert.deepEqual(keys(), [0, 5, 7]);
  putDeckyTabs(steam, [tab(9)]);
  assert.deepEqual(keys(), [0, 5, 9]);
  const two = [tab(9), tab(9)];
  putDeckyTabs(steam, two);
  putDeckyTabs(steam, two);
  assert.deepEqual(keys(), [0, 5, 9, 9]);
  assert.notEqual(steam[2], steam[3], 'two plugins with the same id keep a tab each');
});

test('Quick Access: 1, 2, then 1 tab in the array Steam keeps', () => {
  const steam: any[] = [{ key: 0, panel: {} }];
  let tabs = [{ id: 7 }];
  let visible = false;
  g.window = {};
  const Hook = load(
    'hooks/tabs.tsx',
    {
      '../logger': { default: class {} },
      '../components/DeckyQAMState': {
        DeckyQAMState: class {},
        useDeckyQAMState: () => ({ tabs, patches: new Map(), visible }),
      },
      '@decky/ui': { findInReactTree: () => ({ props: { tabs: steam } }) },
    },
    ['../utils/steam-guards'],
  ).default;
  const render = () => Hook.prototype.render.call({ toReplace: new Map() }, { children: [] });
  render();
  const told: boolean[] = [];
  steam[1].qAMVisibilitySetter = (on: boolean) => told.push(on);
  tabs = [{ id: 7 }, { id: 8 }];
  visible = true;
  render();
  assert.deepEqual(told, [true], 'the tab that stays hears that the menu opened');
  render();
  assert.deepEqual(
    steam.map((t) => t.key),
    [0, 7, 8],
  );
  tabs = [{ id: 7 }];
  render();
  assert.deepEqual(
    steam.map((t) => t.key),
    [0, 7],
  );
});

const matching = (text: string) => ({ find: 'var', match: { of: 'fn', includes: text } });

test('lookups: a way in the loader that works wins over data, data repairs one that does not', () => {
  const data = { format: 1, lookups: { route: [matching('wrong')], tabs: [matching('wrong')] } };
  const wrong = () => 'wrong';
  g.localStorage = { getItem: () => JSON.stringify({ fetchedAt: 0, data }) };
  g.window = { DFL: { findVar: (f: any) => [wrong].find(f) } };
  const { findInSteam } = load(
    'steam-ui.ts',
    {
      './logger': {
        default: class {
          log() {}
          error() {}
        },
      },
    },
    ['./steam-lookups'],
  );
  const right = () => 'right';
  assert.equal(findInSteam('route', [() => right]), right);
  assert.equal(
    findInSteam('tabs', [
      () => undefined,
      () => {
        throw new Error('gone');
      },
    ]),
    wrong,
  );
  assert.equal(findInSteam('other', [() => null]), undefined);
});

test('start: a Steam client with the old webpack interface gets a clear reason and no panel', async (t) => {
  const errors: string[] = [];
  t.mock.method(console, 'error', (text: string) => errors.push(text));
  for (const name of ['debug', 'time', 'timeEnd'] as const) t.mock.method(console, name, () => {});
  t.mock.method(g, 'fetch', async () => new Response('token'));
  g.window = { webpackChunksteamui: [] };
  let started = false;
  load('index.ts', {
    './wsrouter': {
      WSRouter: class {
        async connect() {}
      },
    },
    './utils/steam-guards': { waitForSteamApp: async () => 'ready' },
    get './start'() {
      started = true;
      return {};
    },
  });
  await settle();
  assert.deepEqual(errors, ['[Decky:Boot] This Steam client is too old, update Steam, the panel does not start']);
  assert.equal(started, false);
  assert.equal(g.window.DFL, undefined);
});

test('a call to a route that does not exist fails with the text the core sends', async () => {
  const { WSRouter } = load('wsrouter.ts', {
    './logger': {
      default: class {
        debug() {}
      },
    },
  });
  const router = new WSRouter();
  const answer = (error: object) => {
    const call = router.call('drl/x');
    router.onMessage({ data: JSON.stringify({ type: -1, id: router.reqId, error }) });
    return call;
  };
  g.WebSocket = { OPEN: 1 };
  await assert.rejects(answer({ name: 'RouteNotFoundError', error: 'Route drl/x does not exist.', traceback: null }), {
    name: 'Python RouteNotFoundError',
    message: 'Route drl/x does not exist.',
  });
  await assert.rejects(answer({ name: 'ValueError', message: 'no', traceback: null }), { message: 'no' });
});

test('the update dot goes away when the channel no longer offers a newer version', async () => {
  g.DeckyBackend = { callable: () => async () => {} };
  g.window = {};
  const dots: boolean[] = [];
  let version: object | undefined;
  const { default: Loader } = load('plugin-loader.tsx', {
    './logger': { default: class {} },
    './updater': { getVersionInfo: async () => version },
  });
  const loader = { deckyState: { setHasLoaderUpdate: (on: boolean) => dots.push(on), setVersionInfo() {} } };
  const offered = { current: '1.0.0', remote: { tag_name: '1.1.0-pre.1' } };
  for (version of [offered, { ...offered, older: true }, offered, { ...offered, remote: null }, undefined])
    await Loader.prototype.updateVersion.call(loader);
  assert.deepEqual(dots, [true, false, true, false, false]);
});

test('a new version is announced after the game, the dot is there at once', async () => {
  g.DeckyBackend = { callable: () => async () => {}, call: () => new Promise(() => {}), addEventListener() {} };
  g.window = { SteamUIStore: { MainRunningApp: {} } };
  let gameEnds = () => {};
  class Hook {
    add() {}
    addRoute() {}
    addRightSideButton() {}
  }
  const { default: Loader } = load(
    'plugin-loader.tsx',
    {
      './logger': { default: class {} },
      '@decky/ui': {
        QuickAccessTab: {},
        vrDashboardClasses: {},
        joinClassNames: String,
        sleep: (ms: number) => new Promise<void>((r) => ms == 5000 && (gameEnds = r)),
      },
      './hooks/tabs': { default: Hook },
      './hooks/router': { default: Hook },
      './hooks/vr-dashboard-bar': { default: Hook },
      './settings': { getSetting: async () => ({}), setSetting: async () => {} },
      './updater': { getVersionInfo: async () => versionInfo },
    },
    ['./utils/steam-guards', './utils/update-notices', './sources/sources'],
  );
  const dots: boolean[] = [];
  const toasts: any[] = [];
  const versionInfo = { current: 'v1.0.0', remote: { tag_name: 'v1.0.1' } };
  const loader = new Loader();
  Object.assign(loader, {
    deckyState: {
      setHasLoaderUpdate: (on: boolean) => dots.push(on),
      setVersionInfo() {},
      publicState: () => ({ versionInfo }),
    },
    notificationService: { shouldNotify: () => true },
    routerHook: { waitForUnlock: async () => {} },
    toaster: { toast: (toast: any) => toasts.push(toast) },
  });
  loader.notifyUpdates();
  await settle();
  assert.deepEqual([dots.at(-1), toasts.length], [true, 0]);
  g.window.SteamUIStore.MainRunningApp = undefined;
  gameEnds();
  await settle();
  assert.equal(toasts.length, 1);
  assert.deepEqual(toasts[0].body.props.i18nArgs, { tag_name: '1.0.1' });
});

test('changing the update channel says when the search for updates failed', async () => {
  const failures: unknown[] = [];
  g.DeckyPluginLoader = { updateCheckFailed: (e: unknown) => failures.push(e) };
  const offline = new Error('offline');
  const { default: BranchSelect } = load('components/settings/pages/general/BranchSelect.tsx', {
    'react-i18next': { useTranslation: () => ({ t: String }) },
    '../../../../logger': {
      default: class {
        log() {}
      },
    },
    '../../../../updater': { checkForUpdates: async () => Promise.reject(offline) },
    '../../../../utils/hooks/useSetting': { useSetting: () => [0, async () => {}] },
  });
  const [dropdown] = elements(BranchSelect({}), (props) => props.onChange);
  await dropdown.props.onChange({ data: 1 });
  await settle();
  assert.deepEqual(failures, [offline]);
});

test("store: 'Reinstall' never installs another version than the installed one", async () => {
  const { hooks, render } = fakeReact();
  const requests: string[] = [];
  let newest = 'v2.0.0';
  const loadHook = () =>
    load(
      'components/store/useStoreInstall.ts',
      {
        react: hooks,
        'react-i18next': { useTranslation: () => ({ t: String, i18n: {} }) },
        '../../plugin': {
          InstallType: { INSTALL: 0, REINSTALL: 1, UPDATE: 2, 0: 'INSTALL', 1: 'REINSTALL', 2: 'UPDATE' },
        },
        '../../store': {
          GithubRateLimitError: class {},
          findRelease: async (plugin: object) => ({ plugin, version: { name: newest } }),
          installTarget: (plugin: any, version: any) => ({ name: plugin.name, versionName: version.name }),
          requestPluginInstall: async (_: string, version: any, type: number) =>
            requests.push(`${type} ${version.name}`),
        },
      },
      ['../../sources/sources'],
    ).useStoreInstall;
  const item = {
    storePlugin: { name: 'P', versions: [], hub: {} },
    installedPlugin: { name: 'P', version: '1.0.0' },
    lists: [],
  };
  const useStoreInstall = loadHook();
  const store = () => render(() => useStoreInstall(item));
  assert.equal(store().installType, 1);
  assert.equal(await store().install(), false);
  assert.deepEqual(requests, []);
  assert.equal(store().installType, 2, 'the window now offers it as an update');
  assert.equal(await store().install(), true);
  assert.deepEqual(requests, ['2 v2.0.0']);

  newest = 'v1.0.0';
  const same = fakeReact();
  Object.assign(hooks, same.hooks);
  assert.equal(await same.render(() => useStoreInstall(item)).install(), true);
  assert.deepEqual(requests, ['2 v2.0.0', '1 v1.0.0']);
});

test('file picker: another folder, order or filter starts at the first page, and late answers do not count', async () => {
  const { hooks, render } = fakeReact();
  const answers: { path: string; page: number; answer(names: string[]): Promise<void> }[] = [];
  g.DeckyBackend = {
    callable:
      () =>
      (...args: any[]) =>
        new Promise((resolve) =>
          answers.push({
            path: args[0],
            page: args[7],
            answer: async (names) => {
              const files = names.map((name) => ({ name, realpath: name, isdir: true, modified: 0 }));
              resolve({ files, realpath: args[0], total: 5 });
              await settle();
            },
          }),
        ),
  };
  const { default: FilePicker } = load('components/modals/filepicker/index.tsx', {
    react: hooks,
    'react-i18next': { useTranslation: () => ({ t: String, i18n: { language: 'en' } }) },
    '../../../logger': {
      default: class {
        log() {}
        debug() {}
      },
    },
  });
  const picker = () =>
    render(() => FilePicker({ startPath: '/a/b', max: 2, onSubmit() {}, validFileExtensions: ['x'] }));
  const last = () => answers.at(-1)!;
  const buttons = () => elements(picker(), (props) => props.onClick);
  const press = (button: any) => {
    button.props.onClick();
    picker();
  };
  const change = (test: (props: any) => boolean, value: any) => {
    const [element] = elements(picker(), test);
    (element.props.onChange ?? element.props.onSelect)(value);
    picker();
  };
  const more = async () => {
    await last().answer(['c']);
    press(buttons().at(-1));
    assert.equal(last().page, 2);
    await last().answer(['c']);
  };
  picker();
  await more();
  press(buttons()[1]); // the folder c
  assert.deepEqual([last().path, last().page], ['/a/b/c', 1]);
  await more();
  press(buttons()[0]); // up
  assert.deepEqual([last().path, last().page], ['/a/b', 1]);
  for (const [test, value] of [
    [(p: any) => 'checked' in p, true],
    [(p: any) => 'rgOptions' in p, { data: 'size_asc' }],
    [(p: any) => 'onSelect' in p, ['x']],
    [(p: any) => 'value' in p && p.onChange, { target: { value: '/z' } }],
  ] as const) {
    await more();
    change(test, value);
    assert.equal(last().page, 1);
  }

  const old = last();
  change((p) => 'value' in p && p.onChange, { target: { value: '/new' } });
  await last().answer(['new']);
  await old.answer(['old']);
  const names = elements(picker(), (p) => p.children === 'new' || p.children === 'old').map((e) => e.props.children);
  assert.deepEqual(names, ['new']);
});

test('file picker: without a start folder it opens home, for a file the folder it is in', async () => {
  for (const [startPath, folder] of [
    [undefined, '/home/deck'],
    [null, '/home/deck'],
    ['/a/b/x.iso', '/a/b'],
    ['/a/b/', '/a/b'],
    ['/', '/'],
  ] as const) {
    const { hooks, render } = fakeReact();
    const asked: string[] = [];
    g.DeckyBackend = {
      callable:
        () =>
        async (path: string): Promise<any> => {
          asked.push(path);
          return { files: [{ name: 'f', realpath: 'f', isdir: false, modified: 0 }], realpath: folder, total: 1 };
        },
    };
    const { default: FilePicker } = load('components/modals/filepicker/index.tsx', {
      react: hooks,
      filesize: { filesize: String },
      'react-i18next': { useTranslation: () => ({ t: String, i18n: { language: 'en' } }) },
      '../../../logger': {
        default: class {
          log() {}
          debug() {}
        },
      },
    });
    const picked: any[] = [];
    const picker = () => render(() => FilePicker({ startPath, onSubmit: (file: any) => picked.push(file.path) }));
    for (let i = 0; i < 3; i++) {
      picker();
      await settle();
    }
    assert.ok(asked.every((path) => typeof path == 'string'));
    const file = elements(picker(), (p) => p.onClick).find((b) => elements(b, (p) => p.children === 'f').length);
    file.props.onClick();
    assert.deepEqual(picked, [folder == '/' ? '/f' : `${folder}/f`]);
  }
});

const quickly = (t: any) => {
  const real = setTimeout;
  t.mock.method(g, 'setTimeout', (f: any, _ms: number, ...args: any[]) => real(f, 0, ...args));
};

test('a restored backup is announced, also when no plugin is missing', async () => {
  const known = { name: 'A', version: '1.0', artifact: 'https://a/a.zip', sha256: null, source: null };
  const unknown = { ...known, name: 'B', artifact: null };
  for (const [missing, told, installed] of [
    [null, [], []],
    [[], [[]], []],
    [[known, unknown], [['B']], ['A']],
  ] as const) {
    const saved: unknown[] = [];
    const asked: string[] = [];
    const { installRestored } = load('backup.tsx', {
      './utils/settings': {
        getSetting: async () => missing,
        setSetting: async (_: string, v: unknown) => saved.push(v),
      },
      './store': { requestMultiplePluginInstalls: async (list: any[]) => asked.push(...list.map((p) => p.plugin)) },
    });
    const restored: string[][] = [];
    await installRestored((byHand: string[]) => restored.push(byHand));
    assert.deepEqual([restored, asked], [told, installed]);
    assert.deepEqual(saved, missing ? [null] : []);
  }
});

test('a request that a network change broke is tried again, other errors are not', async () => {
  const { noAnswer, retry } = load('utils/retry.ts');
  const url = 'http://127.0.0.1:1337/plugins/A%20B/dist/index.js?t=1';
  const lost = new TypeError(`Failed to fetch dynamically imported module: ${url}`);
  const run = async (errors: unknown[]) => {
    const waits: number[] = [];
    let tries = 0;
    const attempt = async () => {
      if (tries < errors.length) throw errors[tries++];
      return 'here';
    };
    const result = await retry(
      attempt,
      (e: unknown) => noAnswer(e, url),
      async (ms: number) => waits.push(ms),
    ).catch((e: unknown) => e);
    return [result, waits];
  };
  assert.deepEqual(await run([lost, lost]), ['here', [1000, 2000]]);
  assert.deepEqual(await run([lost, lost, lost]), [lost, [1000, 2000]]);
  // the plugin's own fault: another run would do its work twice
  for (const own of [new TypeError('x is undefined'), new TypeError('Failed to fetch'), new Error(lost.message)])
    assert.deepEqual(await run([own]), [own, []]);
});

test('start: the token is asked for again, and a first connection that fails does not stop the panel', async (t) => {
  quickly(t);
  for (const name of ['debug', 'time', 'timeEnd', 'error'] as const) t.mock.method(console, name, () => {});
  let asked = 0;
  t.mock.method(g, 'fetch', async () => {
    if (++asked < 3) throw new TypeError('Failed to fetch');
    return new Response('token');
  });
  g.window = { SP_REACT: {} };
  let started = false;
  let sockets = 0;
  g.WebSocket = class extends EventTarget {
    static OPEN = 1;
    constructor() {
      super();
      const event = new Event(++sockets < 3 ? 'close' : 'open');
      setImmediate(() => this.dispatchEvent(event));
    }
  };
  g.deckyAuthToken = 'token';
  const { WSRouter } = load('wsrouter.ts', {
    './logger': {
      default: class {
        debug() {}
        error() {}
      },
    },
  });
  load('index.ts', {
    './wsrouter': { WSRouter },
    './utils/steam-guards': { waitForSteamApp: async () => 'ready' },
    '@decky/ui/dist/index': {},
    get './start'() {
      started = true;
      return {};
    },
  });
  for (let i = 0; i < 50 && !started; i++) await settle();
  assert.deepEqual([asked, sockets, started, g.window.deckyAuthToken], [3, 3, true, 'token']);
});

test("crash screen: it also comes when Steam's error store is not found", () => {
  class Boundary {
    render() {}
  }
  const patches: string[] = [];
  g.window = {};
  const Hook = load('errorboundary-hook.tsx', {
    '@decky/ui': {
      ErrorBoundary: Boundary,
      callOriginal: 'original',
      replacePatch: (object: any, name: string, handler: any) => {
        patches.push(name);
        object[name] = function (...args: any[]) {
          return handler.call(this, args);
        };
      },
    },
    './logger': {
      default: class {
        log() {}
        debug() {}
        warn() {}
        error() {}
      },
    },
    './steam-ui': { findInSteam: () => undefined },
    './components/DeckyErrorBoundary': { default: 'crash screen' },
    './utils/errors': { getLikelyErrorSourceFromValveReactError: () => ['Steam', false, true] },
    './utils/crash-guard': { CrashGuard: class {} },
  }).default;
  new Hook();
  assert.deepEqual(patches, ['render']);
  const boundary = Object.assign(new Boundary(), {
    state: { error: {}, lastErrorKey: 1, identifierHash: 'h' },
    props: { errorKey: 1 },
  });
  assert.equal((boundary.render() as any).type, 'crash screen');
});

test("the panel counts as working only with Steam's menu and its router", () => {
  const { default: Loader } = load('plugin-loader.tsx', { './logger': { default: class {} } });
  const { get } = Object.getOwnPropertyDescriptor(Loader.prototype, 'inSteam')!;
  for (const [tabs, router] of [
    [true, true],
    [true, false],
    [false, true],
  ])
    assert.equal(get!.call({ tabsHook: { found: tabs }, routerHook: { found: router } }), tabs && router);
});

test('a dismissed toast also leaves the queue, the others stay', () => {
  let queue: any[] = [{ nNotificationID: 1 }];
  g.window = {
    NotificationStore: {
      ProcessNotification: (_: any, toast: any) => queue.push(toast),
      RemoveFromToastsWhere: (keep: (toast: any) => boolean) => (queue = queue.filter(keep)),
    },
  };
  let id = 0;
  const { default: Toaster } = load('hooks/toaster.tsx', {
    '../logger': {
      default: class {
        log() {}
        error() {}
      },
    },
    '@decky/ui': { ESteamNotificationAction: {} },
    '../steam-ui': { findInSteam: () => undefined },
    '../utils/steam-guards': { nextNotificationId: () => ++id },
  });
  const toaster = new Toaster();
  const [first] = ['first', 'second'].map((title) => toaster.toast({ title }));
  first.dismiss();
  assert.deepEqual(
    queue.map((toast) => [toast.nNotificationID, toast.data?.title]),
    [
      [1, undefined], // Steam's own, with the same id
      [2, 'second'],
    ],
  );
});

test('file picker: typing past the name of a file keeps the text, a pick is in the folder shown', async () => {
  const { hooks, render } = fakeReact();
  g.DeckyBackend = {
    callable: () => async (path: string) => ({
      files: [{ name: 'f', realpath: 'f', isdir: false, modified: 0 }],
      realpath: path == '/g/mod' ? '/g' : path, // the core's answer for a file
      total: 1,
    }),
  };
  const { default: FilePicker } = load('components/modals/filepicker/index.tsx', {
    react: hooks,
    filesize: { filesize: String },
    'react-i18next': { useTranslation: () => ({ t: String, i18n: { language: 'en' } }) },
    '../../../logger': {
      default: class {
        log() {}
        debug() {}
      },
    },
  });
  const picked: string[] = [];
  const picker = () => render(() => FilePicker({ startPath: '/g', onSubmit: (file: any) => picked.push(file.path) }));
  const field = () => elements(picker(), (p) => 'value' in p && p.onChange)[0].props;
  picker();
  await settle();
  field().onChange({ target: { value: '/g/mod' } });
  picker();
  await settle();
  assert.equal(field().value, '/g/mod');
  elements(picker(), (p) => p.onClick)
    .find((b) => elements(b, (p) => p.children === 'f').length)
    .props.onClick();
  assert.deepEqual(picked, ['/g/f']);
});

const translated = { useTranslation: () => ({ t: String, i18n: { language: 'en' } }) };

/** The loader after its start, with an update there is for it. */
async function startLoader(settings: Record<string, unknown> = {}) {
  const listeners = new Map<string, Set<any>>();
  const answers: Record<string, any> = {
    'drl/version_info': { current: 'v1.0.0', remote: { tag_name: 'v1.0.1' }, updatable: true, supported: true },
    'loader/get_plugins': [],
    'utilities/get_user_info': {},
  };
  const call = async (route: string, ...args: any[]) =>
    route == 'utilities/settings/get' ? settings[args[0]] ?? args[1] : answers[route] ?? null;
  g.DeckyBackend = {
    call,
    callable:
      (route: string) =>
      (...args: any[]) =>
        call(route, ...args),
    addEventListener: (event: string, listener: any) => {
      listeners.set(event, (listeners.get(event) ?? new Set()).add(listener));
      return listener;
    },
    removeEventListener: (event: string, listener: any) => listeners.get(event)?.delete(listener),
  };
  g.window = {};
  g.SteamClient = {
    UI: {
      RegisterForUIModeChanged: (told: any) => {
        setImmediate(told, 1);
        return { unregister() {} };
      },
    },
  };
  class Hook {
    add() {}
    addRoute() {}
    addRightSideButton() {}
    async waitForUnlock() {}
  }
  const toasts: any[] = [];
  let pluginChecks = 0;
  const { default: Loader } = load(
    'plugin-loader.tsx',
    {
      './logger': {
        default: class {
          log() {}
          error() {}
        },
      },
      '@decky/ui': {
        EUIMode: { GamePad: 4 },
        QuickAccessTab: {},
        quickAccessMenuClasses: {},
        vrDashboardClasses: {},
        joinClassNames: String,
        findSP: () => undefined,
        sleep: settle,
      },
      './backup': { installRestored: async () => {} },
      './hooks/tabs': { default: Hook },
      './hooks/router': { default: Hook },
      './hooks/vr-dashboard-bar': { default: Hook },
      './hooks/toaster': {
        default: class {
          toast = (toast: any) => toasts.push(toast);
        },
      },
      './notification-service': {
        NotificationService: class {
          shouldNotify = () => true;
        },
      },
      './plugin': { PluginLoadType: { LEGACY_EVAL_IIFE: 0, ESMODULE_V1: 1 } },
      './store': {
        checkForPluginUpdates: async () => {
          pluginChecks++;
          return { updates: new Map(), otherUpdates: new Map() };
        },
      },
    },
    [
      './components/DeckyState',
      './settings',
      './sources/sources',
      './updater',
      './utils/retry',
      './utils/settings',
      './utils/steam-guards',
      './utils/update-notices',
    ],
  );
  const loader = new Loader();
  await new Promise((r) => setTimeout(r, 100));
  const fire = async (event: string, ...args: any[]) => {
    for (const listener of listeners.get(event) ?? []) await listener(...args);
  };
  return { loader, fire, toasts, state: () => loader.deckyState.publicState(), pluginChecks: () => pluginChecks };
}

test('a panel that is loaded again has the update dot and looks for updates, unless that is turned off', async () => {
  const start = async (updateAutoCheck: boolean) => {
    const { state, toasts, pluginChecks } = await startLoader({ updateAutoCheck });
    return [state().hasLoaderUpdate, toasts.map((toast) => toast.body.props.transText), pluginChecks()];
  };
  assert.deepEqual(await start(true), [true, ['decky_update_available'], 2]);
  assert.deepEqual(await start(false), [true, [], 0]);
});

test('an update of the loader that fails gives the button back, wherever it was started', async () => {
  const { loader, fire, state } = await startLoader();
  g.DeckyPluginLoader = loader;
  let update = async () => {};
  const { hooks, render } = fakeReact();
  const { default: Updater } = load(
    'components/settings/pages/general/Updater.tsx',
    {
      react: { ...hooks, lazy: () => 'lazy' },
      'react-i18next': translated,
      '@decky/ui': { DialogButton: 'button', gamepadDialogClasses: {} },
      '../../../../updater': { doUpdate: () => update() },
      '../../../../utils/hooks/useSetting': { useSetting: () => [true, () => {}] },
      '../../../DeckyState': { useDeckyState: state },
    },
    ['../../../../sources/sources'],
  );
  const page = () => render(() => Updater());
  const button = () => elements(page(), (p) => 'disabled' in p)[0]?.props;
  const text = () => elements(page(), (p) => 'nProgress' in p)[0]?.props.sOperationText;
  page();
  await fire('updater/update_download_percentage', 37);
  await fire('updater/finish_download');
  assert.equal(text(), 'Updater.updates.reloading');
  await fire('updater/update_failed');
  assert.ok(button());
  await fire('updater/update_download_percentage', 1);
  assert.equal(text(), 'Updater.updates.updating');
  await fire('updater/update_failed');

  // started here, with a core that sends no such event
  update = async () => {
    await fire('updater/finish_download');
    throw new Error('no');
  };
  await button().onClick();
  update = () => new Promise(() => {});
  button().onClick();
  assert.equal(text(), 'Updater.updates.updating');
});

test('patch notes are offered only when there are some', () => {
  for (const all of [[], [{ tag_name: 'v1.0.1' }]]) {
    const { hooks, render } = fakeReact();
    g.DeckyBackend = { addEventListener() {} };
    const { default: Updater } = load('components/settings/pages/general/Updater.tsx', {
      react: { ...hooks, lazy: () => 'lazy' },
      'react-i18next': translated,
      '../../../../utils/hooks/useSetting': { useSetting: () => [true, () => {}] },
      '../../../DeckyState': { useDeckyState: () => ({ versionInfo: { current: 'v1.0.0', remote: null, all } }) },
    });
    const [{ props }] = elements(
      render(() => Updater()),
      (p) => 'onOptionsButton' in p,
    );
    assert.deepEqual([!!props.onOptionsButton, !!props.onOptionsActionDescription], Array(2).fill(all.length > 0));
  }
});

test('crash screen: the buttons come back when an update from the rescue page fails', async () => {
  const { loader, fire } = await startLoader();
  g.DeckyPluginLoader = Object.assign(loader, { errorBoundaryHook: { temporarilyDisableReporting() {} } });
  const { hooks, render } = fakeReact();
  const { default: Screen } = load(
    'components/DeckyErrorBoundary.tsx',
    {
      react: { ...hooks, useRef: (current: any) => hooks.useMemo(() => ({ current }), []) },
      '../utils/errors': { getLikelyErrorSourceFromValveReactError: () => ['Steam', false, true] },
      '../utils/settings': { getSetting: async () => 0 },
    },
    ['../utils/crash-screen'],
  );
  const buttons = () =>
    elements(
      render(() => Screen({ error: {}, identifier: '', reset() {} })),
      (p) => 'data-id' in p,
    ).length;
  const before = buttons();
  assert.ok(before);
  await fire('updater/update_download_percentage', 37);
  assert.equal(buttons(), 0);
  await fire('updater/update_failed');
  assert.equal(buttons(), before);
});

test('a plugin that is turned off leaves the list with its files, and stays in it when it is only updated', async () => {
  const { loader, fire, state } = await startLoader();
  const other = { name: 'Other', version: '1.0' };
  loader.deckyState.setDisabledPlugins([{ name: 'P', version: '1.0' }, other]);
  await fire('loader/unload_plugin', 'P');
  assert.deepEqual([state().disabledPlugins, state().installedPlugins], [[other], [other]]);
  await fire('loader/disable_plugin', 'P', '2.0');
  assert.deepEqual(state().installedPlugins, [other, { name: 'P', version: '2.0' }]);
});

test('a panel that takes too long to load counts as one that cannot be loaded', async (t) => {
  const { loader, fire, state, toasts } = await startLoader();
  t.mock.method(
    g,
    'fetch',
    (_: string, { signal }: RequestInit) =>
      new Promise((_, reject) =>
        signal!.addEventListener('abort', () => reject(Object.assign(new Error(), { name: 'AbortError' }))),
      ),
  );
  loader.plugins.push({ name: 'P', version: '1.0' });
  toasts.length = 0;
  await fire('loader/import_plugin', 'P', '2.0', 0, true, 10);
  assert.deepEqual(
    state().plugins.map((p: any) => `${p.name} ${p.version}`),
    ['P 2.0'],
  );
  assert.match(state().panelErrors.get('P').text, /failed to load within 0.01 second/);
  assert.equal(toasts.length, 1);
});

test("'Turn all on' cannot be pressed again while it runs", async () => {
  const { hooks, render } = fakeReact();
  const answers: (() => void)[] = [];
  const nothing = () => new Promise(() => {});
  g.DeckyPluginLoader = { checkPluginUpdates() {} };
  g.DeckyBackend = { call: nothing, callable: () => nothing, addEventListener() {}, removeEventListener() {} };
  const { default: PluginList } = load('components/settings/pages/plugin_list/index.tsx', {
    react: hooks,
    'react-i18next': translated,
    '../../../DeckyState': {
      useDeckyState: () => ({
        installedPlugins: [{ name: 'A' }, { name: 'B' }, { name: 'C' }],
        disabledPlugins: [{ name: 'A' }, { name: 'B' }],
        pluginOrder: [],
        frozenPlugins: [],
        hiddenPlugins: [],
        panelErrors: new Map(),
      }),
    },
    '../../../../plugin': { enablePlugin: () => new Promise<void>((r) => answers.push(r)) },
  });
  const [row] = elements(PluginList({ isDeveloper: false }), (p) => 'installed' in p && 'disabled' in p);
  const own = fakeReact();
  Object.assign(hooks, own.hooks);
  const buttons = () =>
    elements(
      own.render(() => row.type(row.props)),
      (p) => 'onClick' in p,
    ).map((b) => b.props);
  const off = () => buttons().map((b) => b.disabled);
  assert.deepEqual(off(), [false, false]);
  buttons()[1].onClick();
  assert.deepEqual(off(), [true, true]);
  for (const _ of 'AB') {
    answers.pop()!();
    await settle();
  }
  assert.deepEqual(off(), [false, false]);
});

test('a call with arguments that JSON cannot write is not kept', async () => {
  const { WSRouter } = load('wsrouter.ts', {
    './logger': {
      default: class {
        debug() {}
      },
    },
  });
  g.WebSocket = { OPEN: 1 };
  const router = new WSRouter();
  const sent: string[] = [];
  router.ws = { readyState: 1, send: (text: string) => sent.push(text) };
  const event: any = {};
  event.target = event;
  assert.throws(() => router.call('drl/x', event), /circular/);
  router.call('drl/y');
  assert.deepEqual([[...router.runningCalls.keys()], sent.length], [[2], 1]);
  // while the loader restarts too: the call would stop the FULL_SYNC that follows
  router.ws.readyState = 3;
  assert.throws(() => router.call('drl/x', event), /circular/);
  router.call('drl/z');
  assert.deepEqual([[...router.runningCalls.keys()], sent.length], [[2, 4], 1]);
});

test('safe mode: a failure to turn the other plugins on is shown', async (t) => {
  t.mock.method(console, 'error', () => {});
  const toasts: any[] = [];
  g.DeckyPluginLoader = { toaster: { toast: (toast: any) => toasts.push(toast) } };
  g.DeckyBackend = {
    addEventListener() {},
    call: async (route: string) => {
      if (route == 'drl/leave_safe_mode') throw new Error('disk full');
      return { reason: 'steam', plugin: 'P' };
    },
  };
  const { hooks, render } = fakeReact();
  const { default: SafeModeBox } = load('components/SafeModeBox.tsx', { react: hooks, 'react-i18next': translated });
  const box = () => render(() => SafeModeBox({}));
  box();
  await settle();
  await elements(box(), (p) => p.onClick)[0].props.onClick();
  assert.deepEqual(
    toasts.map((toast) => [toast.title, toast.body]),
    [['PluginLoader.plugin_disable.error', 'disk full']],
  );
});
