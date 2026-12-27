import { ErrorBoundary, Navigation, Patch, callOriginal, findModuleExport, replacePatch, sleep } from '@decky/ui';
import { FaExclamationTriangle } from 'react-icons/fa';

import DeckyErrorBoundary, { answered } from './components/DeckyErrorBoundary';
import { DeckyToastLogo } from './components/DeckyIcon';
import Logger from './logger';
import { findInSteam } from './steam-ui';
import { CrashAction, CrashGuard } from './utils/crash-guard';
import {
  ValveReactErrorInfo,
  getLikelyErrorSourceFromValveError,
  getLikelyErrorSourceFromValveReactError,
} from './utils/errors';
import TranslationHelper, { TranslationClass } from './utils/TranslationHelper';

declare global {
  interface Window {
    __ERRORBOUNDARY_HOOK_INSTANCE: any;
  }
}

class ErrorBoundaryHook extends Logger {
  private errorBoundaryPatch?: Patch;
  private errorCheckPatch?: Patch;
  public doNotReportErrors: boolean = false;
  private disableReportingTimer: number = 0;
  private crashGuard = new CrashGuard();
  private crashActions = new WeakMap<ValveReactErrorInfo, CrashAction>();
  // what is being done about a plugin; one fault can crash several of Steam's boundaries at once
  private recovering = new Map<string, { action: CrashAction; done: Promise<void> }>();

  constructor() {
    super('ErrorBoundaryHook');

    this.log('Initialized');
    window.__ERRORBOUNDARY_HOOK_INSTANCE?.deinit?.();
    window.__ERRORBOUNDARY_HOOK_INSTANCE = this;

    // valve writes only the sanest of code
    const exp = /^\(\)=>\([\w$]+\|\|(?:[\w$]+\(|\([\w$]+=)new [\w$]+\),[\w$]+\)$/;
    const initErrorReportingStore = findInSteam<() => any>('error-store', [
      () =>
        findModuleExport(
          (e) =>
            typeof e == 'function' &&
            e?.toString &&
            (exp.test(e.toString()) || e.toString() == '()=>(store||=new CErrorReportingStore,store)'),
        ),
    ]);

    // without it Steam's own error reports are not held back; the crash screen does not need it
    if (!initErrorReportingStore) this.error('could not find initErrorReportingStore!');
    // will replace the existing one for us seemingly? doesnt matter anyway lol
    const errorReportingStore = initErrorReportingStore?.();

    // NUH UH.
    // Object.defineProperty(Object.getPrototypeOf(errorReportingStore), 'reporting_enabled', {
    //   get: () => false,
    // });
    // errorReportingStore.m_bEnabled = false;

    // @ts-ignore
    // window.errorStore = errorReportingStore;

    const react15069WorkaroundRegex = /    at .+\.componentDidCatch\..+\.callback /;
    const checkError = (args: any[]) => {
      const [errorSource, wasPlugin, shouldReport] = getLikelyErrorSourceFromValveError(args[0]);
      this.debug('Caught an error', args, {
        errorSource,
        wasPlugin,
        shouldReport,
        skipAllReporting: this.doNotReportErrors || this.disableReportingTimer,
      });
      if (!shouldReport) this.temporarilyDisableReporting();
      // react#15069 workaround. this took 2 hours to figure out.
      if (
        args[0]?.message?.[3]?.[0] &&
        args[0]?.message?.[1]?.[0] == '    at console.error ' &&
        react15069WorkaroundRegex.test(args[0].message[3][0])
      ) {
        this.debug('ignoring early report caused by react#15069');
        return true;
      }
      if (this.doNotReportErrors || this.disableReportingTimer) return true;
      return shouldReport ? callOriginal : true;
    };
    if (errorReportingStore)
      this.errorCheckPatch = replacePatch(Object.getPrototypeOf(errorReportingStore), 'BIsBlacklisted', checkError);

    if (!ErrorBoundary) {
      this.error('@decky/ui could not find ErrorBoundary, skipping patch');
      return;
    }

    const hook = this;
    this.errorBoundaryPatch = replacePatch(ErrorBoundary.prototype, 'render', function (this: any) {
      if (this.state._deckyForceRerender) {
        const stateClone = { ...this.state, _deckyForceRerender: null };
        this.setState(stateClone);
        return null;
      }
      // yoinked from valve error boundary
      if (this.state.error && this.props.errorKey == this.state.lastErrorKey) {
        if (this.props._deckyContained) hook.noteContainedCrash(this.state.error, this.props._deckyOnCrash);
        else if (hook.recoverFromPluginCrash(this)) return null;
        const store = Object.getPrototypeOf(this)?.constructor?.sm_ErrorReportingStore || errorReportingStore;

        return void 0 !== this.props.fallback ? (
          'function' == typeof this.props.fallback ? (
            this.props.fallback(this.state.error.error)
          ) : (
            this.props.fallback
          )
        ) : (
          <DeckyErrorBoundary
            error={this.state.error}
            errorKey={this.props.errorKey}
            identifier={`${store?.product}_${store?.version}_${this.state.identifierHash}`}
            reset={() => this.Reset()}
          />
        );
      }
      return callOriginal;
    });
    // Small hack that gives us a lot more flexibility to force rerenders.
    ErrorBoundary.prototype._deckyForceRerender = function (this: any) {
      this.setState({ ...this.state, _deckyForceRerender: true });
    };
  }

  /**
   * A plugin crashed Steam's interface (not UI it added through the loader, which has its own boundaries):
   * retry once, then turn the plugin off. Returns true while recovering, so the boundary renders nothing.
   */
  private recoverFromPluginCrash(boundary: any): boolean {
    const error: ValveReactErrorInfo = boundary.state.error;
    const [plugin, wasPlugin] = getLikelyErrorSourceFromValveReactError(error);
    if (!wasPlugin) return false;
    // render runs more than once per crash; decide and act once
    let action = this.crashActions.get(error);
    if (!action) {
      let recovery = this.recovering.get(plugin);
      action = recovery?.action ?? this.crashGuard.decide(plugin);
      // only a loaded plugin can be turned off; otherwise show the crash screen and its options
      if (!recovery && action == 'disable' && !DeckyPluginLoader.hasPlugin(plugin)) action = 'show';
      this.crashActions.set(error, action);
      if (action != 'show') {
        if (!recovery) {
          recovery = { action, done: this.recover(action, plugin).finally(() => this.recovering.delete(plugin)) };
          this.recovering.set(plugin, recovery);
        }
        recovery.done.then(() => boundary.Reset());
      }
    }
    return action != 'show';
  }

  /** A crash inside UI a plugin added through the loader API: it stays there, the log says whose it was. */
  private noteContainedCrash(error: ValveReactErrorInfo, onCrash?: (error: unknown) => void) {
    if (this.crashActions.has(error)) return;
    this.crashActions.set(error, 'show');
    const [source] = getLikelyErrorSourceFromValveReactError(error);
    this.warn(`UI added by ${source} crashed and was contained`, error?.error);
    if (onCrash) sleep(0).then(() => onCrash(error?.error)); // not during render
  }

  /** Never fails: if it did not help, the plugin crashes again and the crash screen comes. */
  private async recover(action: CrashAction, plugin: string) {
    await sleep(0); // not during render
    if (action == 'disable') {
      this.warn(`${plugin} crashed Steam's interface twice in a row, turning it off`);
      try {
        await answered(DeckyBackend.call('utilities/disable_plugin', plugin), 10); // Steam shows nothing meanwhile
        await sleep(500); // let the frontend unload it before rendering again
      } catch (e) {
        this.error(`Could not turn off ${plugin}`, e);
        return;
      }
      // the boundary resets once this returns, so a failing toast must not throw out of here
      try {
        DeckyPluginLoader.toaster.toast({
          title: (
            <TranslationHelper
              transClass={TranslationClass.PLUGIN_LOADER}
              transText="plugin_auto_disabled.title"
              i18nArgs={{ name: plugin }}
            />
          ),
          body: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="plugin_auto_disabled.desc" />,
          logo: <DeckyToastLogo />,
          icon: <FaExclamationTriangle />,
          onClick: () => Navigation.Navigate('/decky/settings/plugins'),
        });
      } catch (e) {
        this.error('Could not show the toast', e);
      }
    } else {
      this.warn(`${plugin} crashed Steam's interface, retrying`);
    }
  }

  public temporarilyDisableReporting() {
    this.debug('Reporting disabled for 30s due to a non-steam error.');
    if (this.disableReportingTimer) {
      clearTimeout(this.disableReportingTimer);
    }
    this.disableReportingTimer = setTimeout(() => {
      this.debug('Reporting re-enabled after 30s timeout.');
      this.disableReportingTimer = 0;
    }, 30000);
  }

  deinit() {
    this.errorCheckPatch?.unpatch();
    this.errorBoundaryPatch?.unpatch();
  }
}

export default ErrorBoundaryHook;
