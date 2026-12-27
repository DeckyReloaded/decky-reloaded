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
  const { default: Loader } = load('plugin-loader.tsx', {
    './logger': { default: class {} },
    '@decky/ui': { sleep: async () => {} },
  });
  const dots: boolean[] = [];
  let version: object | undefined;
  const loader = {
    updateVersion: async () => version,
    deckyState: { setHasLoaderUpdate: (on: boolean) => dots.push(on) },
    notificationService: { shouldNotify: () => false },
    notifyPluginUpdates: async () => {},
  };
  const offered = { current: '1.0.0', remote: { tag_name: '1.1.0-pre.1' } };
  for (version of [offered, { ...offered, older: true }, offered, { ...offered, remote: null }, undefined])
    await Loader.prototype.notifyUpdates.call(loader);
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
    },
    ['./utils/steam-guards', './utils/update-notices', './sources/sources'],
  );
  const dots: boolean[] = [];
  const toasts: any[] = [];
  const versionInfo = { current: 'v1.0.0', remote: { tag_name: 'v1.0.1' } };
  const loader = new Loader();
  Object.assign(loader, {
    updateVersion: async () => versionInfo,
    deckyState: { setHasLoaderUpdate: (on: boolean) => dots.push(on), publicState: () => ({ versionInfo }) },
    notificationService: { shouldNotify: () => true },
    routerHook: { waitForUnlock: async () => {} },
    toaster: { toast: (toast: any) => toasts.push(toast) },
  });
  loader.notifyUpdates();
  await settle();
  assert.deepEqual([dots, toasts.length], [[true], 0]);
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
