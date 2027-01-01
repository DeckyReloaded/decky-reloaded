import { FC, ReactNode, createContext, useContext, useEffect, useState } from 'react';

import { DEFAULT_NOTIFICATION_SETTINGS, NotificationSettings } from '../notification-service';
import { DisabledPlugin, Plugin } from '../plugin';
import { OtherUpdateMapping, PluginUpdateMapping } from '../store';
import { VerInfo } from '../updater';

// What the panel of a plugin threw: while it was loaded, or (`opened`) when the user opened it
export interface PanelError {
  text: string;
  opened: boolean;
}

interface PublicDeckyState {
  plugins: Plugin[];
  disabledPlugins: DisabledPlugin[];
  installedPlugins: (Plugin | DisabledPlugin)[];
  pluginsLoaded: boolean; // false while they are loading after the start
  pluginOrder: string[];
  dividers: string[];
  sortPlugins: boolean;
  frozenPlugins: string[];
  hiddenPlugins: string[];
  activePlugin: Plugin | null;
  updates: PluginUpdateMapping | null;
  otherUpdates: OtherUpdateMapping | null;
  panelErrors: Map<string, PanelError>;
  hasLoaderUpdate?: boolean;
  isLoaderUpdating: boolean;
  versionInfo: VerInfo | null;
  notificationSettings: NotificationSettings;
  userInfo: UserInfo | null;
}

export interface UserInfo {
  username: string;
  path: string;
}

export class DeckyState {
  private _plugins: Plugin[] = [];
  private _disabledPlugins: DisabledPlugin[] = [];
  private _installedPlugins: (Plugin | DisabledPlugin)[] = [];
  private _pluginsLoaded: boolean = false;
  private _pluginOrder: string[] = [];
  private _dividers: string[] = [];
  private _sortPlugins: boolean = false;
  private _frozenPlugins: string[] = [];
  private _hiddenPlugins: string[] = [];
  private _activePlugin: Plugin | null = null;
  private _updates: PluginUpdateMapping | null = null;
  private _otherUpdates: OtherUpdateMapping | null = null;
  private _panelErrors = new Map<string, PanelError>();
  private _hasLoaderUpdate: boolean = false;
  private _isLoaderUpdating: boolean = false;
  private _versionInfo: VerInfo | null = null;
  private _notificationSettings = DEFAULT_NOTIFICATION_SETTINGS;
  private _userInfo: UserInfo | null = null;

  public eventBus = new EventTarget();

  publicState(): PublicDeckyState {
    return {
      plugins: this._plugins,
      disabledPlugins: this._disabledPlugins,
      installedPlugins: this._installedPlugins,
      pluginsLoaded: this._pluginsLoaded,
      pluginOrder: this._pluginOrder,
      dividers: this._dividers,
      sortPlugins: this._sortPlugins,
      frozenPlugins: this._frozenPlugins,
      hiddenPlugins: this._hiddenPlugins,
      activePlugin: this._activePlugin,
      updates: this._updates,
      otherUpdates: this._otherUpdates,
      panelErrors: this._panelErrors,
      hasLoaderUpdate: this._hasLoaderUpdate,
      isLoaderUpdating: this._isLoaderUpdating,
      versionInfo: this._versionInfo,
      notificationSettings: this._notificationSettings,
      userInfo: this._userInfo,
    };
  }

  setVersionInfo(versionInfo: VerInfo) {
    this._versionInfo = versionInfo;
    this.notifyUpdate();
  }

  setPlugins(plugins: Plugin[]) {
    this._plugins = plugins;
    this._installedPlugins = [...plugins, ...this._disabledPlugins];
    // loaded again: its new panel; gone: the list
    this._activePlugin = plugins.find((plugin) => plugin.name === this._activePlugin?.name) ?? null;
    this.notifyUpdate();
  }

  setDisabledPlugins(disabledPlugins: DisabledPlugin[]) {
    this._disabledPlugins = disabledPlugins;
    this._installedPlugins = [...this._plugins, ...disabledPlugins];
    this.notifyUpdate();
  }

  setPluginsLoaded() {
    this._pluginsLoaded = true;
    this.notifyUpdate();
  }

  setDividers(dividers: string[]) {
    this._dividers = dividers;
    this.notifyUpdate();
  }

  setPluginOrder(pluginOrder: string[]) {
    this._pluginOrder = pluginOrder;
    this.notifyUpdate();
  }

  setSortPlugins(sortPlugins: boolean) {
    this._sortPlugins = sortPlugins;
    this.notifyUpdate();
  }

  setFrozenPlugins(frozenPlugins: string[]) {
    this._frozenPlugins = frozenPlugins;
    this.notifyUpdate();
  }

  setHiddenPlugins(hiddenPlugins: string[]) {
    this._hiddenPlugins = hiddenPlugins;
    this.notifyUpdate();
  }

  setActivePlugin(name: string) {
    this._activePlugin = this._plugins.find((plugin) => plugin.name === name) ?? null;
    this.notifyUpdate();
  }

  closeActivePlugin() {
    this._activePlugin = null;
    this.notifyUpdate();
  }

  // Plugins replace this one to add their own updates: its arguments stay as they are in Decky
  setUpdates(updates: PluginUpdateMapping) {
    this._updates = updates;
    this.notifyUpdate();
  }

  setOtherUpdates(otherUpdates: OtherUpdateMapping) {
    this._otherUpdates = otherUpdates;
    this.notifyUpdate();
  }

  setPanelError(name: string, error: unknown, opened = false) {
    // The stack begins with the message. Enough to send to the author, not a wall of text
    const text = (error instanceof Error ? error.stack || `${error}` : String(error)).slice(0, 500);
    this._panelErrors = new Map(this._panelErrors).set(name, { text, opened });
    this.notifyUpdate();
  }

  // `onlyOpened`: the panel opened well, which says nothing about one that could not be loaded
  clearPanelError(name: string, onlyOpened = false) {
    const error = this._panelErrors.get(name);
    if (!error || (onlyOpened && !error.opened)) return;
    this._panelErrors = new Map(this._panelErrors);
    this._panelErrors.delete(name);
    this.notifyUpdate();
  }

  setHasLoaderUpdate(hasUpdate: boolean) {
    this._hasLoaderUpdate = hasUpdate;
    this.notifyUpdate();
  }

  setIsLoaderUpdating(isUpdating: boolean) {
    this._isLoaderUpdating = isUpdating;
    this.notifyUpdate();
  }

  setNotificationSettings(notificationSettings: NotificationSettings) {
    this._notificationSettings = notificationSettings;
    this.notifyUpdate();
  }

  setUserInfo(userInfo: UserInfo) {
    this._userInfo = userInfo;
    this.notifyUpdate();
  }

  private notifyUpdate() {
    this.eventBus.dispatchEvent(new Event('update'));
  }
}

interface DeckyStateContext extends PublicDeckyState {
  setVersionInfo(versionInfo: VerInfo): void;
  setIsLoaderUpdating(hasUpdate: boolean): void;
  setActivePlugin(name: string): void;
  setPanelError(name: string, error: unknown, opened?: boolean): void;
  clearPanelError(name: string, onlyOpened?: boolean): void;
  setPluginOrder(pluginOrder: string[]): void;
  setDividers(dividers: string[]): void;
  setDisabledPlugins(disabled: DisabledPlugin[]): void;
  setSortPlugins(sortPlugins: boolean): void;
  closeActivePlugin(): void;
}

const DeckyStateContext = createContext<DeckyStateContext | null>(null);

export const useDeckyState = () => {
  const deckyState = useContext(DeckyStateContext);

  if (deckyState === null) {
    throw new Error('useDeckyState needs a parent DeckyStateContext');
  }

  return deckyState;
};

interface Props {
  deckyState: DeckyState;
  children?: ReactNode;
}

export const DeckyStateContextProvider: FC<Props> = ({ children, deckyState }) => {
  const [publicDeckyState, setPublicDeckyState] = useState<PublicDeckyState>({ ...deckyState.publicState() });

  useEffect(() => {
    function onUpdate() {
      setPublicDeckyState({ ...deckyState.publicState() });
    }

    deckyState.eventBus.addEventListener('update', onUpdate);

    return () => deckyState.eventBus.removeEventListener('update', onUpdate);
  }, []);

  const setIsLoaderUpdating = deckyState.setIsLoaderUpdating.bind(deckyState);
  const setVersionInfo = deckyState.setVersionInfo.bind(deckyState);
  const setActivePlugin = deckyState.setActivePlugin.bind(deckyState);
  const setPanelError = deckyState.setPanelError.bind(deckyState);
  const clearPanelError = deckyState.clearPanelError.bind(deckyState);
  const closeActivePlugin = deckyState.closeActivePlugin.bind(deckyState);
  const setPluginOrder = deckyState.setPluginOrder.bind(deckyState);
  const setDividers = deckyState.setDividers.bind(deckyState);
  const setDisabledPlugins = deckyState.setDisabledPlugins.bind(deckyState);
  const setSortPlugins = deckyState.setSortPlugins.bind(deckyState);

  return (
    <DeckyStateContext.Provider
      value={{
        ...publicDeckyState,
        setIsLoaderUpdating,
        setVersionInfo,
        setActivePlugin,
        setPanelError,
        clearPanelError,
        closeActivePlugin,
        setPluginOrder,
        setDividers,
        setDisabledPlugins,
        setSortPlugins,
      }}
    >
      {children}
    </DeckyStateContext.Provider>
  );
};
