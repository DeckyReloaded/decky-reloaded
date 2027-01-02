import i18n from 'i18next';
import { FC, ReactNode, useEffect, useRef, useState } from 'react';

import { InstallType, disablePlugin, uninstallPlugin } from '../plugin';
import { wantsMore } from '../sources/sources';
import { checkInstall, requestMultiplePluginInstalls } from '../store';
import { VerInfo, checkForUpdates, doRestart, doShutdown, doUpdate } from '../updater';
import {
  CrashText,
  Direction,
  ENGLISH,
  crashKind,
  fill,
  leftOut,
  mainActions,
  nextButton,
} from '../utils/crash-screen';
import { ValveReactErrorInfo, getLikelyErrorSourceFromValveReactError } from '../utils/errors';
import { getSetting, setSetting } from '../utils/settings';

// Plain HTML: @decky/ui and Steam's own parts may be what failed (docs/design/crash-screen.md).

interface DeckyErrorBoundaryProps {
  error: ValveReactErrorInfo;
  errorKey: string;
  identifier: string;
  reset: () => void;
}

declare global {
  interface Window {
    SystemNetworkStore?: any;
  }
}

const startSSH = DeckyBackend.callable('utilities/start_ssh');
const allowRemoteDebugging = DeckyBackend.callable('utilities/allow_remote_debugging');

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const CHANNELS = [
  ['stable', 'Stable'],
  ['prerelease', 'Beta'],
];
// Steam's numbers of the buttons that are taken; all others still do what they always do
const PRESS = 1;
const DIRECTIONS: Record<number, Direction> = { 9: 'up', 10: 'down', 11: 'left', 12: 'right' };

const css = `
  *:has(> .drlCrash) { margin-top: var(--basicui-header-height); overflow-y: auto !important; background: #0e141b; }
  .drlCrash { color: #dcdedf; font-size: 16px; line-height: 1.5; width: 100%; max-width: 860px; box-sizing: border-box; margin: 0 auto; padding: 32px 20px 60px; }
  .drlCrash h1 { color: #fff; font-size: 24px; line-height: 1.3; margin: 0 0 4px; }
  .drlCrash .buttons { display: flex; flex-wrap: wrap; gap: 12px; }
  .drlCrash .main { margin: 24px 0; min-height: 44px; align-items: center; }
  .drlCrash button { border: none; border-radius: 4px; padding: 10px 20px; min-height: 44px; background: #3d4450;
    color: #fff; font: inherit; text-align: center; outline: none; }
  .drlCrash button.first { background: #1a9fff; }
  .drlCrash button.danger { background: #8c2f2f; }
  .drlCrash button.focused { box-shadow: 0 0 0 2px #0e141b, 0 0 0 4px #fff; }
  .drlCrash button.fold { display: flex; justify-content: space-between; width: 100%; background: #23262e; margin-top: 8px; }
  .drlCrash .row { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px 16px;
    background: #1b1d23; border-radius: 4px; padding-block: 8px; padding-inline: 20px 8px; margin-top: 4px; }
  .drlCrash .row > :first-child { flex: 1 1 180px; min-width: 0; overflow-wrap: anywhere; }
  .drlCrash .small { color: #a7abb3; font-size: 13px; overflow-wrap: anywhere; }
  .drlCrash .failure { color: #ff9c8a; margin-top: 8px; overflow-wrap: anywhere; }
  .drlCrash .details { background: #1b1d23; border-radius: 4px; padding: 16px 20px; margin-top: 4px; }
  .drlCrash pre { white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; font-size: 12px; margin: 12px 0; }
`;

function text(key: CrashText, values?: Record<string, string | number>): string {
  try {
    const found = i18n.t(`CrashScreen.${key}`, { defaultValue: '', skipInterpolation: true }) as unknown;
    if (typeof found === 'string' && found) return fill(found, values);
  } catch {
    // English then
  }
  return fill(ENGLISH[key], values);
}

/** As the settings call it. */
function channelName(channel: number): string {
  const [key, english] = CHANNELS[channel] ?? [];
  try {
    return i18n.t(`BranchSelect.update_channel.${key}`, { defaultValue: english ?? `${channel}` });
  } catch {
    return english ?? `${channel}`;
  }
}

/** The backend may be what failed: a call that is never answered must not leave the screen without buttons. */
export function answered<T>(call: Promise<T>, seconds = 20): Promise<T> {
  const late = sleep(seconds * 1000).then(() => {
    throw new Error(text('no_answer'));
  });
  return Promise.race([call, late]);
}

function address(): string | undefined {
  const ip = window.SystemNetworkStore?.wirelessNetworkDevice?.ip4?.addresses?.[0]?.ip;
  return ip && [24, 16, 8, 0].map((shift) => (ip >>> shift) & 255).join('.');
}

/** Two digits each, in the user's time: 2026-12-11 12.30.05 */
export function now(): string {
  const local = new Date(Date.now() - new Date().getTimezoneOffset() * 60_000).toISOString();
  return local.slice(0, 19).replace('T', ' ').replaceAll(':', '.');
}

const DeckyErrorBoundary: FC<DeckyErrorBoundaryProps> = ({ error, identifier, reset }) => {
  const root = useRef<HTMLDivElement>(null);
  const [source] = useState(() => getLikelyErrorSourceFromValveReactError(error));
  const name = source[0];
  // as it was when the screen came up: turning the plugin off must not change the screen under the user's finger
  const [kind] = useState(() => crashKind(source, DeckyPluginLoader.hasPlugin(name), DeckyPluginLoader.anyPlugin));
  const isPlugin = source[1];

  const [focused, setFocused] = useState<string>(() => mainActions(kind)[0]);
  const [armed, setArmed] = useState<string | null>(null); // waits for a second press
  const [doing, setDoing] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [more, setMore] = useState(false);
  const [details, setDetails] = useState(false);
  const [version, setVersion] = useState<string>();
  const [channel, setChannel] = useState(0);
  const [update, setUpdate] = useState<string | null>(null); // '': there is none
  const [older, setOlder] = useState(false); // the newest of the channel is older than this version: going back
  const [debugging, setDebugging] = useState<string | null>(null);
  const [report, setReport] = useState<string | null>(null);
  const [previous, setPrevious] = useState<string>(); // the version kept from before the last update
  const [plugins, setPlugins] = useState<string | null>(null); // what updating them came to

  useEffect(() => {
    if (!source[2]) DeckyPluginLoader.errorBoundaryHook.temporarilyDisableReporting();
    DeckyPluginLoader.updateVersion()
      .then((info) => setVersion(info?.current))
      .catch(() => {});
    getSetting<number>('branch', 0)
      .then(setChannel)
      .catch(() => {});
    if (isPlugin)
      DeckyBackend.call<[], Record<string, string>>('drl/previous_versions')
        .then((kept) => setPrevious(kept?.[name]))
        .catch(() => {});

    const onProgress = (percent: number) => setDoing(text('updating', { percent }));
    const onFinish = () => setDoing(text('restarting_loader'));
    const onFailed = () => setDoing(null); // of an update started on the rescue page; else `run` does it
    DeckyBackend.addEventListener('updater/update_download_percentage', onProgress);
    DeckyBackend.addEventListener('updater/finish_download', onFinish);
    DeckyBackend.addEventListener('updater/update_failed', onFailed);
    return () => {
      DeckyBackend.removeEventListener('updater/update_download_percentage', onProgress);
      DeckyBackend.removeEventListener('updater/finish_download', onFinish);
      DeckyBackend.removeEventListener('updater/update_failed', onFailed);
    };
  }, []);

  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(null), 5000);
    return () => clearTimeout(timer);
  }, [armed]);

  const at = useRef(focused);
  at.current = focused;
  useEffect(() => {
    const controller = window.FocusNavController;
    const onButton = (button: number, down: boolean): boolean => {
      const element = root.current;
      const direction = DIRECTIONS[button];
      if (!element?.getClientRects().length || (button !== PRESS && !direction)) return false;
      // the menus are windows of their own and work as always
      const active = controller.GetActiveContext?.()?.m_rootWindow;
      if (active && active !== element.ownerDocument.defaultView) return false;
      if (!down) return true;
      const buttons = [...element.querySelectorAll('button')];
      if (buttons.length === 0) return true;
      const index = buttons.findIndex((button) => button.dataset.id === at.current);
      if (button === PRESS) {
        if (index >= 0) buttons[index].click();
        return true;
      }
      const boxes = buttons.map((button) => button.getBoundingClientRect());
      const next = buttons[index < 0 ? 0 : nextButton(boxes, index, direction)];
      setFocused(next.dataset.id!);
      next.scrollIntoView({ block: 'center', behavior: 'smooth' });
      return true;
    };
    try {
      const taken = controller?.SetCatchAllGamepadInput?.(onButton);
      return () => taken?.Unregister?.();
    } catch (e) {
      console.error('The crash screen has no gamepad', e); // touch works
      return undefined;
    }
  }, []);

  const run = async (what: string, action: () => Promise<unknown>) => {
    setFailure(null);
    setDoing(what);
    try {
      await action();
    } catch (e) {
      console.error('An action of the crash screen failed', e);
      setFailure(text('failed', { reason: e instanceof Error ? e.message : String(e) }));
    }
    setDoing(null);
  };

  const restartSteam = async () => {
    setDoing(text('restarting_steam'));
    SteamClient.User.StartRestart(false);
    await sleep(30_000); // the buttons come back if it does not
  };
  const restartLoader = async () => {
    setDoing(text('restarting_loader'));
    doRestart().catch(() => {}); // it ends before it answers
    await sleep(3000);
  };
  const turnOff = () =>
    run(text('turning_off', { name }), async () => {
      await answered(disablePlugin(name));
      await restartSteam();
    });

  const allOff = () =>
    run('', async () => {
      await answered(DeckyBackend.call('utilities/set_all_plugins_disabled'));
      await restartLoader();
      await restartSteam();
    });

  // Without the install window: what it would have to ask about is left for the plugin list
  const updatePlugins = () =>
    run(text('updating_plugins'), async () => {
      setPlugins(null);
      const updates = await answered(DeckyPluginLoader.checkPluginUpdates(), 60);
      if (!updates) throw new Error(text('no_answer'));
      if (updates.size === 0) return setPlugins(text('plugins_current'));
      const names = [...updates.keys()];
      const prompt = new Promise<string>((resolve, reject) => {
        DeckyPluginLoader.takeInstallPrompt = resolve;
        requestMultiplePluginInstalls(
          [...updates].map(([plugin, selectedVer]) => ({ installType: InstallType.UPDATE, plugin, selectedVer })),
        ).catch(reject);
      });
      const requestId = await answered(prompt, 60).finally(() => (DeckyPluginLoader.takeInstallPrompt = undefined));
      const checks = await answered(checkInstall(requestId), 300); // it downloads them
      if (!checks) throw new Error(text('no_answer'));
      const skip = leftOut(checks, (check) => !check.error && wantsMore(check));
      if (skip.length === names.length) await answered(DeckyBackend.call('utilities/cancel_plugin_install', requestId));
      else await answered(DeckyBackend.call('drl/confirm_install', requestId, skip), 600);
      const left = skip.map((i) => names[i]);
      setPlugins(
        [
          text('plugins_updated', { count: names.length - left.length }),
          left.length > 0 && text('plugins_left', { names: left.join(', ') }),
        ]
          .filter(Boolean)
          .join('. '),
      );
    });

  const button = (
    id: string,
    label: string,
    press: () => void,
    { first, confirm }: { first?: boolean; confirm?: boolean } = {},
  ): ReactNode => (
    <button
      key={id}
      data-id={id}
      className={[first && 'first', focused === id && 'focused', armed === id && 'danger'].filter(Boolean).join(' ')}
      onClick={() => {
        setFocused(id);
        setArmed(confirm && armed !== id ? id : null);
        if (!confirm || armed === id) press();
      }}
    >
      {armed === id ? text('confirm') : label}
    </button>
  );
  const fold = (id: string, label: string, open: boolean, setOpen: (open: boolean) => void) => (
    <button
      data-id={id}
      className={`fold ${focused === id ? 'focused' : ''}`}
      aria-expanded={open}
      onClick={() => {
        setFocused(id);
        setOpen(!open);
      }}
    >
      {label}
      <span aria-hidden>{open ? '▴' : '▾'}</span>
    </button>
  );
  const row = (label: string, desc: string | null, ...buttons: ReactNode[]) => (
    <div className="row">
      <div>
        {label}
        {desc && <div className="small">{desc}</div>}
      </div>
      <div className="buttons">{buttons}</div>
    </div>
  );

  const actions = mainActions(kind);
  const first = actions[0];
  const main = {
    retry: () => button('retry', text('retry'), reset, { first: first === 'retry' }),
    restart_steam: () =>
      button('restart_steam', text('restart_steam'), () => run('', restartSteam), { first: first === 'restart_steam' }),
    turn_off: () => button('turn_off', text('turn_off_name', { name }), turnOff, { first: first === 'turn_off' }),
    all_off: () => button('all_off', text('turn_off_all'), allOff, { confirm: true }),
  };
  const stack = `${error.error?.stack ?? error.error}\n\nComponent stack:${error.info?.componentStack ?? ''}`;

  return (
    <>
      <style>{css}</style>
      <div className="drlCrash" ref={root}>
        <h1>{text('title')}</h1>
        <div>{text(`cause_${kind}`, { name })}</div>
        {failure && (
          <div role="alert" className="failure">
            {failure}
          </div>
        )}
        {report && (
          <div role="status" className="small">
            {text('saved', { path: report })}
          </div>
        )}
        {doing !== null ? (
          <div role="status" className="main">
            {doing || text('working')}
          </div>
        ) : (
          <>
            <div className="buttons main">{actions.map((action) => main[action]())}</div>
            {fold('more', text('more'), more, setMore)}
            {more && (
              <>
                {row(
                  text('loader'),
                  null,
                  button('restart_loader', text('restart'), () => run('', restartLoader)),
                )}
                {isPlugin &&
                  row(
                    text('plugin', { name }),
                    text('plugin_desc'),
                    previous &&
                      button(
                        'go_back',
                        text('go_back', { version: previous }),
                        () =>
                          run(text('going_back', { version: previous }), async () => {
                            await answered(DeckyBackend.call('drl/go_back', name), 120);
                            await restartSteam();
                          }),
                        { confirm: true },
                      ),
                    button(
                      'uninstall',
                      text('uninstall'),
                      () =>
                        run(text('uninstalling', { name }), async () => {
                          await answered(uninstallPlugin(name), 60);
                          await DeckyPluginLoader.frozenPluginsService.invalidate();
                          await DeckyPluginLoader.hiddenPluginsService.invalidate();
                          await restartSteam();
                        }),
                      { confirm: true },
                    ),
                  )}
                {!actions.includes('all_off') &&
                  row(text('all_plugins'), null, button('all_off', text('turn_off'), allOff, { confirm: true }))}
                {row(
                  text('updates'),
                  update === '' ? text('up_to_date') : null,
                  button('channel', text('channel', { name: channelName(channel) }), () => {
                    const next = (channel + 1) % CHANNELS.length;
                    setChannel(next);
                    setUpdate(null);
                    setSetting('branch', next).catch((e) => setFailure(text('failed', { reason: String(e) })));
                  }),
                  update
                    ? button('update', text(older ? 'go_back_to' : 'update_to', { name: update }), () =>
                        run(text('updating', { percent: 0 }), async () => {
                          await doUpdate();
                          await sleep(30_000);
                        }),
                      )
                    : button('update', text('check'), () =>
                        run(text('checking'), async () => {
                          const info: VerInfo = await answered(checkForUpdates(), 60);
                          const newest = info?.remote?.tag_name;
                          setOlder(!!info.older);
                          setUpdate(newest && newest !== info.current ? newest : '');
                        }),
                      ),
                )}
                {row(
                  text('all_plugins'),
                  plugins,
                  button('update_plugins', text('update_all'), updatePlugins, { confirm: true }),
                )}
                {row(
                  text('until_next_start'),
                  null,
                  button(
                    'loader_off',
                    text('turn_off'),
                    () =>
                      run(text('turning_off', { name: text('loader') }), async () => {
                        doShutdown().catch(() => {}); // it ends before it answers
                        await sleep(5000);
                        await restartSteam();
                      }),
                    { confirm: true },
                  ),
                )}
                {row(
                  text('debug'),
                  debugging ?? text('debug_desc'),
                  !debugging &&
                    button(
                      'debug',
                      text('turn_on'),
                      () =>
                        run('', async () => {
                          await answered(allowRemoteDebugging());
                          await answered(startSSH());
                          const ip = address();
                          setFocused('more'); // the button goes away
                          setDebugging(ip ? text('debug_on', { ip }) : text('debug_on_no_ip'));
                        }),
                      { confirm: true },
                    ),
                )}
              </>
            )}
            {fold('details', text('details'), details, setDetails)}
            {details && (
              <div className="details">
                <div className="small">
                  {[version && `DeckyReloaded ${version}`, identifier].filter(Boolean).join(' · ')}
                </div>
                <pre dir="ltr">{stack}</pre>
                {!report &&
                  button('save', text('save'), () =>
                    run('', async () => {
                      const content = `DeckyReloaded ${version ?? '?'}\nReference: ${identifier}\nLikely cause: ${name}\n\n${stack}`;
                      setFocused('details'); // the button goes away
                      setReport(
                        await answered(
                          DeckyBackend.call<[string, string], string>(
                            'drl/save_report',
                            now(),
                            content.slice(0, 60_000),
                          ),
                        ),
                      );
                    }),
                  )}
                <div className="small" style={{ marginTop: '12px' }}>
                  {text('hint')}
                </div>
              </div>
            )}
          </>
        )}
      </div>
    </>
  );
};

export default DeckyErrorBoundary;
