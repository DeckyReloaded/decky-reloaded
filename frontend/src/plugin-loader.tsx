import { ToastNotification } from '@decky/api';
import {
  EUIMode,
  ModalRoot,
  Navigation,
  PanelSection,
  PanelSectionRow,
  QuickAccessTab,
  findSP,
  joinClassNames,
  quickAccessMenuClasses,
  showModal,
  sleep,
} from '@decky/ui';
import { vrDashboardClasses } from '@decky/ui-esm';
import i18n from 'i18next';
import { FC, lazy } from 'react';
import { FaBan, FaDownload, FaExclamationCircle, FaExclamationTriangle, FaPlug } from 'react-icons/fa';

import { installRestored } from './backup';
import { DeckyToastLogo } from './components/DeckyIcon';
import { DeckyState, DeckyStateContextProvider, UserInfo, useDeckyState } from './components/DeckyState';
import { File, FileSelectionType } from './components/modals/filepicker';
import MultiplePluginsInstallModal from './components/modals/MultiplePluginsInstallModal';
import PluginDisableModal from './components/modals/PluginDisableModal';
import PluginInstallModal from './components/modals/PluginInstallModal';
import PluginUninstallModal from './components/modals/PluginUninstallModal';
import NotificationBadge from './components/NotificationBadge';
import PluginView from './components/PluginView';
import { QuickAccessVisibleStateProvider, useQuickAccessVisible } from './components/QuickAccessVisibleState';
import WithSuspense from './components/WithSuspense';
import ErrorBoundaryHook from './errorboundary-hook';
import { FrozenPluginService } from './frozen-plugins-service';
import { HiddenPluginsService } from './hidden-plugins-service';
import RouterHook from './hooks/router';
import TabsHook from './hooks/tabs';
import Toaster from './hooks/toaster';
import VRDashboardBarHook from './hooks/vr-dashboard-bar';
import Logger from './logger';
import { NotificationService } from './notification-service';
import { InstallType, Plugin, PluginLoadType } from './plugin';
import { blockReason } from './sources/sources';
import { isEsmSteam, refreshSteamLookups, startFeature } from './steam-ui';
import { deinitSteamFixes, initSteamFixes } from './steamfixes';
import { BlockReason, PluginUpdateMapping, checkForPluginUpdates } from './store';
import { getVersionInfo } from './updater';
import { installProblems } from './utils/install-problems';
import { getPluginDisplayName } from './utils/pluginHelpers';
import { getSetting, setSetting } from './utils/settings';
import TranslationHelper, { TranslationClass } from './utils/TranslationHelper';

const StorePage = lazy(() => import('./components/store/Store'));
const SettingsPage = lazy(() => import('./components/settings'));

const FilePicker = lazy(() => import('./components/modals/filepicker'));

declare global {
  interface Window {
    __DECKY_SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED_deckyLoaderAPIInit?: {
      connect: (version: number, key: string) => any; // Returns the backend API used above, no real point adding types to this.
    };
    /** Only on DeckyReloaded: how a plugin's panel knows where it runs (docs/design/detection.md). */
    DeckyReloaded?: Readonly<{ version: string; features: readonly string[] }>;
  }
}

/** Map of event names to event listeners */
type listenerMap = Map<string, Set<(...args: any) => any>>;

interface DeckyRequestInit extends RequestInit {
  excludedHeaders: string[];
}

const callPluginMethod = DeckyBackend.callable<[pluginName: string, method: string, ...args: any], any>(
  'loader/call_plugin_method',
);

class PluginLoader extends Logger {
  private plugins: Plugin[] = [];
  public errorBoundaryHook: ErrorBoundaryHook = new ErrorBoundaryHook();
  private tabsHook: TabsHook = new TabsHook();
  private vrDashboardBarHook: VRDashboardBarHook = new VRDashboardBarHook(); // TODO public? unsure
  public routerHook: RouterHook = new RouterHook();
  public toaster: Toaster = new Toaster();
  private deckyState: DeckyState = new DeckyState();
  // stores a map of plugin names to all their event listeners
  private pluginEventListeners: Map<string, listenerMap> = new Map();
  // Steam's notifications of games, ended in `deinit`
  private gameWatch?: { unregister(): void };

  public frozenPluginsService = new FrozenPluginService(this.deckyState);
  public hiddenPluginsService = new HiddenPluginsService(this.deckyState);
  public notificationService = new NotificationService(this.deckyState);

  private reloadLock: boolean = false;
  // stores a list of plugin names which requested to be reloaded
  private pluginReloadQueue: { name: string; version?: string; loadType: PluginLoadType }[] = [];
  // The plugins being imported, or about to be. Unloading, disabling or importing one again takes it out or puts another
  // object there: the import before then does not count any more.
  private imports = new Map<string, { version?: string }>();

  private loaderUpdateToast?: ToastNotification;
  private pluginUpdateToast?: ToastNotification;

  constructor() {
    super(PluginLoader.name);

    DeckyBackend.addEventListener('loader/notify_updates', this.notifyUpdates.bind(this));
    DeckyBackend.addEventListener('loader/import_plugin', this.importPlugin.bind(this));
    DeckyBackend.addEventListener('loader/unload_plugin', this.unloadPlugin.bind(this));
    DeckyBackend.addEventListener('loader/disable_plugin', this.doDisablePlugin.bind(this));
    DeckyBackend.addEventListener('loader/add_plugin_install_prompt', this.addPluginInstallPrompt.bind(this));
    DeckyBackend.addEventListener(
      'loader/add_multiple_plugins_install_prompt',
      this.addMultiplePluginsInstallPrompt.bind(this),
    );
    DeckyBackend.addEventListener('updater/update_download_percentage', () => {
      this.deckyState.setIsLoaderUpdating(true);
    });
    DeckyBackend.addEventListener(`loader/plugin_event`, this.pluginEventListener);
    DeckyBackend.addEventListener('drl/plugin_memory', this.notifyMemory.bind(this));
    DeckyBackend.addEventListener('drl/plugins_blocked', this.notifyBlocked.bind(this));
    DeckyBackend.addEventListener('drl/suspend', () => this.tellPlugins('drl/suspend', []));
    DeckyBackend.addEventListener('drl/resume', () => this.tellPlugins('drl/resume', []));
    startFeature('Game events', () => this.watchGames());

    startFeature('Quick Access tab', () => this.tabsHook.init());
    // The VR dashboard bar exists only in ES modules Steam builds
    if (isEsmSteam()) startFeature('VR dashboard button', () => this.vrDashboardBarHook.init());

    const TabBadge = ({ vr }: { vr?: boolean }) => {
      const { updates, hasLoaderUpdate } = useDeckyState();
      return <NotificationBadge vr={vr} show={(updates && updates.size > 0) || hasLoaderUpdate} />;
    };

    this.tabsHook.add({
      id: QuickAccessTab.Decky,
      title: null,
      content: (
        <DeckyStateContextProvider deckyState={this.deckyState}>
          <PluginView />
        </DeckyStateContextProvider>
      ),
      icon: (
        <DeckyStateContextProvider deckyState={this.deckyState}>
          <FaPlug />
          <TabBadge />
        </DeckyStateContextProvider>
      ),
    });

    this.vrDashboardBarHook.addRightSideButton({
      id: 999,
      tooltip: 'DeckyReloaded',
      popupContents: (
        <QuickAccessVisibleStateProvider initialVal={true}>
          {' '}
          {/*for compat only, these don't render when inactive*/}
          <DeckyStateContextProvider deckyState={this.deckyState}>
            <div className={joinClassNames(vrDashboardClasses.DashboardBarPopupContents)}>
              <PluginView vr={true} />
            </div>
          </DeckyStateContextProvider>
        </QuickAccessVisibleStateProvider>
      ),
      children: (
        <DeckyStateContextProvider deckyState={this.deckyState}>
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
            }}
            className={'deckyVRIcon'}
          >
            <FaPlug style={{ marginRight: '0px' }} />
            <TabBadge vr={true} />
            <style>
              {`
                div:has(>.deckyVRIcon) {
                  overflow: visible !important;
                }
              `}
            </style>
          </div>
        </DeckyStateContextProvider>
      ),
    });

    this.routerHook.addRoute('/decky/store', () => (
      <DeckyStateContextProvider deckyState={this.deckyState}>
        <WithSuspense route={true}>
          <StorePage />
        </WithSuspense>
      </DeckyStateContextProvider>
    ));
    this.routerHook.addRoute('/decky/settings', () => {
      return (
        <DeckyStateContextProvider deckyState={this.deckyState}>
          <WithSuspense route={true}>
            <SettingsPage />
          </WithSuspense>
        </DeckyStateContextProvider>
      );
    });

    initSteamFixes();

    this.initPluginBackendAPI();

    Promise.all([this.getUserInfo(), this.updateVersion(), this.setAbout()])
      .then(() => this.loadPlugins())
      .then(() => this.log('Initialized'))
      .then(() => {
        this.notifySupportStatus();
        this.notifyFailedUpdate();
        this.notifyBlocked();
        this.installRestored();
      }) // TODO safeguard this
      .then(() => sleep(30000)) // Internet might not immediately be up
      .then(() => this.checkPluginUpdates());
  }

  private checkForSP(): boolean {
    try {
      return !!findSP();
    } catch (e) {
      this.warn('Error checking for SP tab', e);
      return false;
    }
  }

  private async runCrashChecker() {
    const spExists = this.checkForSP();
    await sleep(5000);
    if (spExists && !this.checkForSP()) {
      // SP died after plugin loaded. Give up and let the loader's crash loop detection handle it.
      this.error('SP died during startup. Restarting webhelper.');
      await this.restartWebhelper();
    }
  }

  private getPluginsFromBackend = DeckyBackend.callable<
    [],
    { name: string; version: string; load_type: PluginLoadType; disabled: boolean }[]
  >('loader/get_plugins');

  private restartWebhelper = DeckyBackend.callable<[], void>('utilities/restart_webhelper');

  private async loadPlugins() {
    let registration: any;
    const uiMode = await new Promise(
      (r) =>
        (registration = SteamClient.UI.RegisterForUIModeChanged((mode: EUIMode) => {
          r(mode);
          registration.unregister();
        })),
    );
    if (uiMode == EUIMode.GamePad) {
      // wait for SP window to exist before loading plugins
      while (!findSP()) {
        await sleep(100);
      }
    }
    this.runCrashChecker();
    const careful = await DeckyBackend.call<[], boolean>('drl/careful').catch(() => false);
    const plugins = await this.getPluginsFromBackend();
    const pluginLoadPromises = [];
    const loadStart = performance.now();
    const disabled = plugins.filter((p) => p.disabled).map(({ name, version }) => ({ name, version }));
    if (disabled.length) this.deckyState.setDisabledPlugins(disabled);
    const enabled = plugins.filter((p) => !p.disabled && !this.hasPlugin(p.name));
    for (const plugin of enabled) this.imports.set(plugin.name, plugin);
    for (const plugin of enabled) {
      // with `careful` this takes a while, and the user or the core may turn one off
      if (this.imports.get(plugin.name) === plugin) {
        if (careful) await this.importAlone(plugin.name, plugin.version, plugin.load_type);
        else pluginLoadPromises.push(this.importPlugin(plugin.name, plugin.version, plugin.load_type, false));
      }
    }
    await Promise.all(pluginLoadPromises);
    const loadEnd = performance.now();
    this.log(`Loaded ${plugins.length} plugins in ${loadEnd - loadStart}ms`);
    if (careful) sleep(5000).then(() => this.loadingPlugin(null));

    this.checkPluginUpdates();
  }

  private loadingPlugin = DeckyBackend.callable<[name: string | null], void>('drl/loading_plugin');

  // the start after restoring a backup: the plugins it had that are missing here (docs/design/backup.md)
  private async installRestored() {
    await this.routerHook.waitForUnlock();
    await installRestored((names) =>
      this.toaster.toast({
        title: i18n.t('Backup.restored'),
        body: i18n.t('Backup.by_hand', { names: names.join(', ') }),
      }),
    ).catch((e) => this.error('Could not install the plugins of the backup', e));
  }

  // Steam's window closed again soon after the last time. The core hears which plugin is loading, so it can say which one
  // was when that happens once more.
  private async importAlone(name: string, version: string, loadType: PluginLoadType) {
    const spExists = this.checkForSP();
    await this.loadingPlugin(name);
    await this.importPlugin(name, version, loadType, false).catch((e) => this.error(`Could not load ${name}`, e));
    await sleep(1000);
    if (spExists && !this.checkForSP()) {
      this.error(`SP died after loading ${name}. Restarting webhelper.`);
      await this.restartWebhelper();
      await sleep(60000); // the next plugin would be taken for the one at fault
    }
  }

  private async notifySupportStatus() {
    await this.routerHook.waitForUnlock();
    if (!this.deckyState.publicState().versionInfo?.supported) {
      this.toaster.toast({
        title: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="decky_unsupported" />,
        body: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="decky_unsupported_body" />,
        logo: <DeckyToastLogo />,
        icon: <FaExclamationTriangle />,
        onClick: () => Navigation.Navigate('/decky/settings'),
      });
    }
  }

  // The new version did not start and the core went back to this one
  private async notifyFailedUpdate() {
    const version = await DeckyBackend.call<[], string | null>('drl/failed_update').catch(() => null);
    if (!version) return;
    await this.routerHook.waitForUnlock();
    this.toaster.toast({
      title: (
        <TranslationHelper
          transClass={TranslationClass.PLUGIN_LOADER}
          transText="update_undone.title"
          i18nArgs={{ version }}
        />
      ),
      body: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="update_undone.desc" />,
      icon: <FaExclamationCircle />,
    });
  }

  // Harmful plugins the core turned off; it names each one once, also when the panel was not there then
  private async notifyBlocked() {
    await this.routerHook.waitForUnlock();
    const plugins = await DeckyBackend.call<[], { name: string; reason: BlockReason }[]>('drl/blocked_plugins').catch(
      (e): [] => {
        this.error('Could not ask about blocked plugins', e);
        return [];
      },
    );
    for (const { name, reason } of plugins) {
      this.toaster.toast({
        title: (
          <TranslationHelper
            transClass={TranslationClass.PLUGIN_LOADER}
            transText="plugin_blocked.title"
            i18nArgs={{ name }}
          />
        ),
        body: blockReason(reason, i18n.language) || (
          <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="plugin_blocked.desc" />
        ),
        logo: <DeckyToastLogo />,
        icon: <FaBan />,
        onClick: () => Navigation.Navigate('/decky/settings/plugins'),
      });
    }
  }

  private notifyMemory(name: string, bytes: number) {
    this.toaster.toast({
      title: (
        <TranslationHelper
          transClass={TranslationClass.PLUGIN_LOADER}
          transText="plugin_memory.title"
          i18nArgs={{ name }}
        />
      ),
      body: (
        <TranslationHelper
          transClass={TranslationClass.PLUGIN_LOADER}
          transText="plugin_memory.desc"
          i18nArgs={{ size: (bytes / 2 ** 30).toFixed(1) }}
        />
      ),
      logo: <DeckyToastLogo />,
      icon: <FaExclamationTriangle />,
      onClick: () => Navigation.Navigate('/decky/settings/plugins'),
    });
  }

  // Shows why an update (or the search for one) failed; without it the progress bar would stay forever
  public updateFailed(error: unknown) {
    this.error('Update failed', error);
    this.deckyState.setIsLoaderUpdating(false);
    this.toaster.toast({
      title: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="update_error" />,
      body: error instanceof Error ? error.message : '' + error,
      icon: <FaExclamationCircle />,
    });
  }

  public async getUserInfo() {
    const userInfo = await DeckyBackend.call<[], UserInfo>('utilities/get_user_info');
    setSetting('user_info.user_name', userInfo.username);
    setSetting('user_info.user_home', userInfo.path);
  }

  /** Before any plugin loads, so one can look at it right away. */
  private async setAbout() {
    const about = await DeckyBackend.call<[], { version: string; features: string[] }>('drl/about');
    window.DeckyReloaded = Object.freeze({ version: about.version, features: Object.freeze(about.features) });
  }

  public async updateVersion() {
    const versionInfo = await getVersionInfo();
    this.deckyState.setVersionInfo(versionInfo);

    return versionInfo;
  }

  public async notifyUpdates() {
    const versionInfo = await this.updateVersion();
    if (versionInfo?.remote && versionInfo?.remote?.tag_name != versionInfo?.current && !versionInfo.older) {
      this.deckyState.setHasLoaderUpdate(true);
      if (this.notificationService.shouldNotify('deckyUpdates')) {
        this.loaderUpdateToast && this.loaderUpdateToast.dismiss();
        await this.routerHook.waitForUnlock();
        this.loaderUpdateToast = this.toaster.toast({
          title: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="decky_title" />,
          body: (
            <TranslationHelper
              transClass={TranslationClass.PLUGIN_LOADER}
              transText="decky_update_available"
              i18nArgs={{ tag_name: versionInfo?.remote?.tag_name }}
            />
          ),
          logo: <DeckyToastLogo />,
          icon: <FaDownload />,
          onClick: () => Navigation.Navigate('/decky/settings'),
        });
      }
    }
    await sleep(7000);
    await this.notifyPluginUpdates();
  }

  public async checkPluginUpdates(): Promise<PluginUpdateMapping | null> {
    try {
      const frozenPlugins = this.deckyState.publicState().frozenPlugins;

      const { updates, otherUpdates } = await checkForPluginUpdates(
        this.deckyState.publicState().installedPlugins.filter((p) => !frozenPlugins.includes(p.name)),
      );
      this.deckyState.setUpdates(updates);
      this.deckyState.setOtherUpdates(otherUpdates);
      return updates;
    } catch (error) {
      this.error('Failed to check for plugin updates', error);
      return null;
    }
  }

  public async notifyPluginUpdates() {
    const updates = await this.checkPluginUpdates();
    if (updates && updates.size > 0 && this.notificationService.shouldNotify('pluginUpdates')) {
      this.pluginUpdateToast && this.pluginUpdateToast.dismiss();
      this.pluginUpdateToast = this.toaster.toast({
        title: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="decky_title" />,
        body: (
          <TranslationHelper
            transClass={TranslationClass.PLUGIN_LOADER}
            transText="plugin_update"
            i18nArgs={{ count: updates.size }}
          />
        ),
        logo: <DeckyToastLogo />,
        icon: <FaDownload />,
        onClick: () => Navigation.Navigate('/decky/settings/plugins'),
      });
    }
  }

  // A failed install leaves the installed version as it was; without a word it would look like it worked
  // `skip`: the places in the request of the plugins to leave out
  private async confirmPluginInstall(request_id: string, skip: number[] = []) {
    try {
      await DeckyBackend.call<[string, number[]]>('drl/confirm_install', request_id, skip);
    } catch (e) {
      this.error('Install failed', e);
      this.toaster.toast({
        title: <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="plugin_install_error" />,
        // an unknown question (answered already, or the core started again since) comes back without a message
        body:
          installProblems(e instanceof Error ? e.message : '' + e, (key, args) => i18n.t(key, args)) ||
          i18n.t('PluginLoader.install_problem.gone'),
        icon: <FaExclamationCircle />,
      });
    }
  }

  // Plugins look for the listener of this event by the name of this method
  public addPluginInstallPrompt(
    artifact: string,
    version: string,
    request_id: string,
    _hash: string,
    install_type: number,
  ) {
    showModal(
      <PluginInstallModal
        requestId={request_id}
        artifact={artifact}
        version={version}
        installType={install_type}
        disabled={this.deckyState.publicState().disabledPlugins.some((p) => p.name === artifact)}
        onOK={() => this.confirmPluginInstall(request_id)}
        onCancel={() => DeckyBackend.call<[string]>('utilities/cancel_plugin_install', request_id)}
      />,
    );
  }

  public addMultiplePluginsInstallPrompt(
    request_id: string,
    requests: { name: string; version: string; hash: string; install_type: InstallType }[],
  ) {
    showModal(
      <MultiplePluginsInstallModal
        requestId={request_id}
        requests={requests}
        disabledPlugins={this.deckyState.publicState().disabledPlugins}
        onOK={(skip) => this.confirmPluginInstall(request_id, skip)}
        onCancel={() => DeckyBackend.call<[string]>('utilities/cancel_plugin_install', request_id)}
      />,
    );
  }

  public uninstallPlugin(name: string, title: string, buttonText: string, description: string) {
    showModal(
      <PluginUninstallModal
        name={name}
        title={title}
        buttonText={buttonText}
        description={description}
        deckyState={this.deckyState}
      />,
    );
  }

  public disablePlugin(name: string, title: string, buttonText: string, description: string) {
    showModal(<PluginDisableModal names={[name]} title={title} buttonText={buttonText} description={description} />);
  }

  public hasPlugin(name: string) {
    return Boolean(this.plugins.find((plugin) => plugin.name == name));
  }

  public dismountAll() {
    for (const plugin of this.plugins) {
      this.log(`Dismounting ${getPluginDisplayName(plugin.name, plugin.version)}`);
      this.dismount(plugin);
    }
  }

  // A plugin that fails here must not stay in the menu, or keep its new version out
  private dismount(plugin?: Plugin) {
    try {
      plugin?.onDismount?.();
    } catch (e) {
      this.error(`${plugin?.name} failed to clean up`, e);
    }
  }

  public init() {
    getSetting('developer.enabled', false).then((val) => {
      if (val) import('./developer').then((developer) => developer.startup());
    });

    // Grab and set plugin order
    getSetting<string[]>('pluginOrder', []).then((pluginOrder) => {
      this.debug('pluginOrder: ', pluginOrder);
      this.deckyState.setPluginOrder(pluginOrder);
    });

    // Grab and set sort plugins setting
    getSetting<boolean>('sortPlugins', false).then((sortPlugins) => {
      this.debug('sortPlugins: ', sortPlugins);
      this.deckyState.setSortPlugins(sortPlugins);
    });

    this.frozenPluginsService.init();
    this.hiddenPluginsService.init();
    this.notificationService.init();
    refreshSteamLookups();
  }

  public deinit() {
    this.routerHook.removeRoute('/decky/store');
    this.routerHook.removeRoute('/decky/settings');
    deinitSteamFixes();

    this.routerHook.deinit();
    this.tabsHook.deinit();
    this.vrDashboardBarHook.deinit();
    this.toaster.deinit();
    this.errorBoundaryHook.deinit();
    this.gameWatch?.unregister();
  }

  /** Starts and ends of games, for every plugin's panel and backend (docs/design/events.md). */
  private watchGames() {
    // shortcut: Steam gives 0 for a non-Steam game, so plugins get 0 too; when a plugin needs the shortcut's id
    this.gameWatch = SteamClient.GameSessions.RegisterForAppLifetimeNotifications((game) => {
      this.tellPlugins(game.bRunning ? 'drl/game_start' : 'drl/game_stop', [game.unAppID]);
      DeckyBackend.call<[number, boolean]>('drl/game', game.unAppID, game.bRunning).catch((e) =>
        this.error('Could not tell the plugins about a game', e),
      );
    });
  }

  /** One of DeckyReloaded's own events, to the listeners of every running plugin: one turned off or removed hears none. */
  private tellPlugins(event: string, args: any[]) {
    for (const plugin of this.pluginEventListeners.keys())
      if (this.plugins.some((p) => p.name === plugin)) this.pluginEventListener({ plugin, event, args });
  }

  // `version`: a disabled plugin was updated and stays disabled
  public doDisablePlugin(name: string, version?: string) {
    const plugin = this.plugins.find((plugin) => plugin.name === name);
    const loading = this.imports.get(name) ?? this.pluginReloadQueue.find((plugin) => plugin.name === name);
    if (plugin == undefined && loading == undefined && version == undefined) return;
    this.forgetImports(name);
    this.deckyState.clearPanelError(name);

    this.dismount(plugin);
    this.plugins = this.plugins.filter((p) => p !== plugin);
    this.deckyState.setDisabledPlugins([
      ...this.deckyState.publicState().disabledPlugins.filter((d) => d.name !== name),
      { name, version: version ?? plugin?.version ?? loading?.version },
    ]);
    this.deckyState.setPlugins(this.plugins);
  }

  private forgetImports(name: string) {
    this.imports.delete(name);
    this.pluginReloadQueue = this.pluginReloadQueue.filter((plugin) => plugin.name !== name);
  }

  public unloadPlugin(name: string, skipStateUpdate: boolean = false) {
    if (!skipStateUpdate) this.forgetImports(name); // else it is being imported again
    this.deckyState.clearPanelError(name);
    const plugin = this.plugins.find((plugin) => plugin.name === name);
    this.dismount(plugin);
    this.plugins = this.plugins.filter((p) => p !== plugin);
    if (!skipStateUpdate) this.deckyState.setPlugins(this.plugins);
  }

  public async importPlugin(
    name: string,
    version?: string | undefined,
    loadType: PluginLoadType = PluginLoadType.ESMODULE_V1,
    useQueue: boolean = true,
    timeoutMS?: number,
  ) {
    if (useQueue && this.reloadLock) {
      this.log(`Reload currently in progress, adding ${getPluginDisplayName(name, version)} to queue`);
      this.pluginReloadQueue.push({ name, version: version, loadType });
      return;
    }

    const current = { version };
    this.imports.set(name, current);
    const wanted = () => this.imports.get(name) === current;
    try {
      if (useQueue) this.reloadLock = true;
      this.log(`Trying to load ${getPluginDisplayName(name, version)}`);

      this.unloadPlugin(name, true);
      const startTime = performance.now();

      await this.importReactPlugin(name, version, loadType, timeoutMS, wanted);
      const endTime = performance.now();
      if (!wanted()) {
        this.log(`${getPluginDisplayName(name, version)} was turned off or replaced while it was loading`);
        return;
      }

      this.deckyState.setDisabledPlugins(this.deckyState.publicState().disabledPlugins.filter((d) => d.name !== name));
      this.deckyState.setPlugins(this.plugins);
      this.log(`Loaded ${getPluginDisplayName(name, version)} in ${endTime - startTime}ms`);
    } catch (e) {
      throw e;
    } finally {
      if (wanted()) this.imports.delete(name);
      if (useQueue) {
        this.reloadLock = false;
        const nextPlugin = this.pluginReloadQueue.shift();
        if (nextPlugin) {
          this.importPlugin(nextPlugin.name, nextPlugin.version, nextPlugin.loadType, true, timeoutMS);
        }
      }
    }
  }

  private async importReactPlugin(
    name: string,
    version: string | undefined,
    loadType: PluginLoadType,
    timeoutMS: number | undefined,
    wanted: () => boolean,
  ) {
    let spExists = this.checkForSP();
    const timeoutException = new Error(
      `${name} failed to load within ${timeoutMS ? `${timeoutMS / 1000} second` : ''} time limit`,
    );
    let timeout: number | undefined;

    try {
      switch (loadType) {
        case PluginLoadType.ESMODULE_V1:
          const importJS = () => import(`http://127.0.0.1:1337/plugins/${name}/dist/index.js?t=${Date.now()}`);

          const promise =
            timeoutMS === undefined
              ? importJS()
              : Promise.race([
                  importJS(),
                  new Promise((_, reject) => (timeout = setTimeout(() => reject(timeoutException), timeoutMS))),
                ]);

          const plugin_exports = await promise;
          if (!wanted()) return;
          let plugin = plugin_exports.default();

          this.plugins.push({
            ...plugin,
            name: name,
            version: version,
            loadType,
          });
          break;

        case PluginLoadType.LEGACY_EVAL_IIFE:
          const fetchJS = async () => {
            const controller = new AbortController();
            const { signal } = controller;

            if (timeoutMS !== undefined) timeout = setTimeout(() => controller.abort(), timeoutMS);

            try {
              return await fetch(`http://127.0.0.1:1337/plugins/${name}/frontend_bundle`, {
                credentials: 'include',
                headers: {
                  'X-Decky-Auth': deckyAuthToken,
                },
                signal,
              });
            } catch (e: any) {
              throw 'name' in e && e.name === 'AbortError' ? timeoutException : e;
            }
          };

          let res = await fetchJS();
          if (res.ok) {
            let plugin_export: (serverAPI: any) => Plugin = await eval(
              (await res.text()) + `\n//# sourceURL=decky://decky/legacy_plugin/${encodeURIComponent(name)}/index.js`,
            );
            if (!wanted()) return;
            let plugin = plugin_export(this.createLegacyPluginAPI(name));
            this.plugins.push({
              ...plugin,
              name: name,
              version: version,
              loadType,
            });
          } else throw new Error(`${getPluginDisplayName(name, version)} frontend_bundle not OK`);
          break;

        default:
          throw new Error(`${getPluginDisplayName(name, version)} has no defined loadType.`);
      }
    } catch (e) {
      if (e === timeoutException) throw timeoutException;
      if (!wanted()) return;

      this.error(`Error loading plugin ${getPluginDisplayName(name, version)}`, e);
      this.deckyState.setPanelError(name, e);

      const TheError: FC<{}> = () => (
        <PanelSection>
          <PanelSectionRow>
            <div className={quickAccessMenuClasses.FriendsTitle} style={{ display: 'flex', justifyContent: 'center' }}>
              <TranslationHelper transClass={TranslationClass.PLUGIN_LOADER} transText="error" />
            </div>
          </PanelSectionRow>
          <PanelSectionRow>
            <pre style={{ overflowX: 'scroll' }}>
              <code>{e instanceof Error ? '' + e.stack : JSON.stringify(e)}</code>
            </pre>
          </PanelSectionRow>
          <PanelSectionRow>
            <div className={quickAccessMenuClasses.Text}>
              <TranslationHelper
                transClass={TranslationClass.PLUGIN_LOADER}
                transText="plugin_error_uninstall"
                i18nArgs={{ name: name }}
              />
            </div>
          </PanelSectionRow>
        </PanelSection>
      );
      this.plugins.push({
        name: name,
        version: version,
        content: <TheError />,
        icon: <FaExclamationCircle />,
        loadType,
      });
      this.toaster.toast({
        title: (
          <TranslationHelper
            transClass={TranslationClass.PLUGIN_LOADER}
            transText="plugin_load_error.toast"
            i18nArgs={{ name: name }}
          />
        ),
        body: '' + e,
        icon: <FaExclamationCircle />,
      });
    } finally {
      if (timeout !== undefined) clearTimeout(timeout);
    }

    if (spExists && !this.checkForSP()) {
      // SP died after plugin loaded. Give up and let the loader's crash loop detection handle it.
      this.error('SP died after loading plugin. Restarting webhelper.');
      await this.restartWebhelper();
    }
  }

  async callServerMethod(methodName: string, args = {}) {
    this.warn(
      `Calling ${methodName} via callServerMethod, which is deprecated and will be removed in a future release. Please switch to the backend API.`,
    );
    return await DeckyBackend.call<[methodName: string, kwargs: any], any>(
      'utilities/_call_legacy_utility',
      methodName,
      args,
    );
  }

  openFilePickerLegacy(
    startPath: string,
    selectFiles?: boolean,
    regex?: RegExp,
  ): Promise<{ path: string; realpath: string }> {
    this.warn('openFilePicker is deprecated and will be removed. Please migrate to openFilePickerV2');
    if (selectFiles) {
      return this.openFilePicker(FileSelectionType.FILE, startPath, true, true, regex);
    } else {
      return this.openFilePicker(FileSelectionType.FOLDER, startPath, false, true, regex);
    }
  }

  openFilePicker(
    select: FileSelectionType,
    startPath: string,
    includeFiles?: boolean,
    includeFolders?: boolean,
    filter?: RegExp | ((file: File) => boolean),
    extensions?: string[],
    showHiddenFiles?: boolean,
    allowAllFiles?: boolean,
    max?: number,
  ): Promise<{ path: string; realpath: string }> {
    return new Promise((resolve, reject) => {
      const Content = ({ closeModal }: { closeModal?: () => void }) => (
        // Purposely outside of the FilePicker component as lazy-loaded ModalRoots don't focus correctly
        <ModalRoot
          onCancel={() => {
            reject('User canceled');
            closeModal?.();
          }}
        >
          <WithSuspense>
            <FilePicker
              startPath={startPath}
              includeFiles={includeFiles}
              includeFolders={includeFolders}
              filter={filter}
              validFileExtensions={extensions}
              allowAllFiles={allowAllFiles}
              defaultHidden={showHiddenFiles}
              onSubmit={resolve}
              closeModal={closeModal}
              fileSelType={select}
              max={max}
            />
          </WithSuspense>
        </ModalRoot>
      );
      showModal(<Content />);
    });
  }

  // Useful for audio/video streams
  getExternalResourceURL(url: string) {
    return `http://127.0.0.1:1337/fetch?auth=${deckyAuthToken}&fetch_url=${encodeURIComponent(url)}`;
  }

  // Same syntax as fetch but only supports the url-based syntax and an object for headers since it's the most common usage pattern
  fetchNoCors(input: string, init?: DeckyRequestInit | undefined): Promise<Response> {
    const { headers: initHeaders = {}, ...restOfInit } = init || {};
    const getPrefixedHeaders = () => {
      let prefixedInitHeaders: { [name: string]: any } = {};
      for (const [key, value] of Object.entries(initHeaders)) {
        prefixedInitHeaders[`X-Decky-Header-${key}`] = value;
      }
      return prefixedInitHeaders;
    };
    const headers: { [name: string]: string } = getPrefixedHeaders();

    if (init?.excludedHeaders) {
      headers['X-Decky-Fetch-Excluded-Headers'] = init.excludedHeaders.join(', ');
    }

    return fetch(this.getExternalResourceURL(input), {
      ...restOfInit,
      credentials: 'include',
      headers,
    });
  }

  async legacyFetchNoCors(url: string, request: any = {}) {
    let method: string;
    const req = { headers: {}, ...request, data: request.body };
    req?.body && delete req.body;
    if (!request.method) {
      method = 'POST';
    } else {
      method = request.method;
      delete req.method;
    }
    try {
      const ret = await DeckyBackend.call<
        [method: string, url: string, extra_opts?: any],
        { status: number; headers: { [key: string]: string }; body: string }
      >('utilities/http_request', method, url, req);
      return { success: true, result: ret };
    } catch (e) {
      return { success: false, result: e?.toString() };
    }
  }

  initPluginBackendAPI() {
    // Things will break *very* badly if plugin code touches this outside of @decky/api, so lets make that clear.
    window.__DECKY_SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED_deckyLoaderAPIInit = {
      connect: (version: number, pluginName: string) => {
        if (version < 1 || version > 3) {
          console.warn(`Plugin ${pluginName} requested unsupported api version ${version}.`);
        }

        const eventListeners: listenerMap = new Map();
        this.pluginEventListeners.set(pluginName, eventListeners);

        const backendAPI = {
          call: (methodName: string, ...args: any) => {
            return callPluginMethod(pluginName, methodName, ...args);
          },
          callable: (methodName: string) => {
            return (...args: any) => callPluginMethod(pluginName, methodName, ...args);
          },
          addEventListener: (event: string, listener: (...args: any) => any) => {
            if (!eventListeners.has(event)) {
              eventListeners.set(event, new Set([listener]));
            } else {
              eventListeners.get(event)?.add(listener);
            }
            return listener;
          },
          removeEventListener: (event: string, listener: (...args: any) => any) => {
            if (eventListeners.has(event)) {
              const set = eventListeners.get(event);
              set?.delete(listener);
            }
          },
          openFilePicker: this.openFilePicker.bind(this),
          executeInTab: DeckyBackend.callable<
            [tab: String, runAsync: Boolean, code: string],
            { success: boolean; result: any }
          >('utilities/execute_in_tab'),
          fetchNoCors: this.fetchNoCors.bind(this),
          getExternalResourceURL: this.getExternalResourceURL.bind(this),
          injectCssIntoTab: DeckyBackend.callable<[tab: string, style: string], string>(
            'utilities/inject_css_into_tab',
          ),
          removeCssFromTab: DeckyBackend.callable<[tab: string, cssId: string]>('utilities/remove_css_from_tab'),
          routerHook: this.routerHook,
          toaster: this.toaster,
          _version: 1,
        } as any;

        if (version >= 2) {
          backendAPI._version = 2;
          backendAPI.useQuickAccessVisible = useQuickAccessVisible;
        }

        if (version >= 3) {
          backendAPI._version = 3;
          backendAPI.tabsHook = this.tabsHook;
        }

        // Note: version info not available at connection time
        this.debug(`Plugin ${pluginName} connected to loader API.`);
        return backendAPI;
      },
    };
  }

  pluginEventListener = (data: { plugin: string; event: string; args: any }) => {
    const { plugin, event, args } = data;
    this.debug(`Recieved plugin event ${event} for ${plugin} with args`, args);
    if (!this.pluginEventListeners.has(plugin)) {
      this.warn(`plugin ${plugin} does not have event listeners`);
      return;
    }
    const eventListeners = this.pluginEventListeners.get(plugin)!;
    if (eventListeners.has(event)) {
      for (const listener of eventListeners.get(event)!) {
        (async () => {
          try {
            await listener(...args);
          } catch (e) {
            this.error(`error in event ${event}`, e, listener);
          }
        })();
      }
    }
  };

  createLegacyPluginAPI(pluginName: string) {
    const pluginAPI = {
      routerHook: this.routerHook,
      toaster: this.toaster,
      // Legacy
      callServerMethod: this.callServerMethod.bind(this),
      openFilePicker: this.openFilePickerLegacy.bind(this),
      openFilePickerV2: this.openFilePicker.bind(this),
      // Legacy
      async callPluginMethod(methodName: string, args = {}) {
        return DeckyBackend.call<[pluginName: string, methodName: string, kwargs: any], any>(
          'loader/call_legacy_plugin_method',
          pluginName,
          methodName,
          args,
        );
      },
      fetchNoCors: this.legacyFetchNoCors.bind(this),
      executeInTab: DeckyBackend.callable<
        [tab: String, runAsync: Boolean, code: string],
        { success: boolean; result: any }
      >('utilities/execute_in_tab'),
      injectCssIntoTab: DeckyBackend.callable<[tab: string, style: string], string>('utilities/inject_css_into_tab'),
      removeCssFromTab: DeckyBackend.callable<[tab: string, cssId: string]>('utilities/remove_css_from_tab'),
    };

    return pluginAPI;
  }
}

export default PluginLoader;
