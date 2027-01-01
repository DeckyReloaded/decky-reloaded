// TabsHook for versions after the Desktop merge
import {
  Patch,
  QuickAccessTab,
  afterPatch,
  createReactTreePatcher,
  findInReactTree,
  findModuleScopeByVar,
  getReactRoot,
} from '@decky/ui';
import { ReactNode, cloneElement, createElement } from 'react';

import {
  DeckyQAMState,
  DeckyQAMStateContextProvider,
  Tab,
  TabData,
  TabPatch,
  useDeckyQAMState,
} from '../components/DeckyQAMState';
import PluginBoundary from '../components/PluginBoundary';
import { QuickAccessVisibleStateProvider } from '../components/QuickAccessVisibleState';
import Logger from '../logger';
import { findInSteam } from '../steam-ui';
import { putDeckyTabs, qamTabsOf } from '../utils/steam-guards';

declare global {
  interface Window {
    __TABS_HOOK_INSTANCE: any;
  }
}

const isPatched = Symbol('is patched');

class TabsHook extends Logger {
  private qamState: DeckyQAMState = new DeckyQAMState();
  private qamBrowserViewPatch?: Patch;
  private qamEmbeddedPatch?: Patch;
  private toReplace = new Map<QuickAccessTab | number, ReactNode>();
  private tabsMissingLogged = false;
  /** Steam's Quick Access menu was found, so the loader has its place in it. */
  public found = false;

  constructor() {
    super('TabsHook');

    this.log('Initialized');
    window.__TABS_HOOK_INSTANCE?.deinit?.();
    window.__TABS_HOOK_INSTANCE = this;
  }

  init() {
    const isQamRenderer = (e: any) => e?.type?.toString?.()?.includes('QuickAccessMenuBrowserView');
    const qamModule = findInSteam('quick-access-menu', [() => findModuleScopeByVar(isQamRenderer)]);
    if (!qamModule) return;
    const qamBrowserViewRenderer = Object.values(qamModule).find((e: any) =>
      e?.type?.toString?.()?.includes('QuickAccessMenuBrowserView'),
    );
    const qamEmbeddedRenderer = Object.values(qamModule).find((e: any) =>
      e?.type?.toString?.()?.includes('QuickAccessMenuEmbedded'),
    );

    const DeckyQAMWrapper = this.render.bind(this);

    const patchHandler = createReactTreePatcher(
      [(tree) => findInReactTree(tree, (node) => node?.props?.onFocusNavDeactivated)],
      (args, ret) => {
        if (ret._decky) {
          return ret;
        }
        const returnVal = (
          <DeckyQAMStateContextProvider deckyQAMState={this.qamState} visible={args[0].visible}>
            <DeckyQAMWrapper>{ret}</DeckyQAMWrapper>
          </DeckyQAMStateContextProvider>
        );
        (returnVal as any)._decky = true;
        return returnVal;
      },
      'TabsHook',
    );

    // a way from lookups.json may find something else: then there is no menu to patch
    if (!qamBrowserViewRenderer) return;
    this.qamBrowserViewPatch = afterPatch(qamBrowserViewRenderer, 'type', patchHandler);
    if (qamEmbeddedRenderer) this.qamEmbeddedPatch = afterPatch(qamEmbeddedRenderer, 'type', patchHandler);
    this.found = true;

    // Patch already rendered qam
    const root = getReactRoot(document.getElementById('root') as any);
    const qamNode =
      root &&
      findInReactTree(
        root,
        (n: any) =>
          n.elementType == qamBrowserViewRenderer ||
          (qamEmbeddedRenderer != null && n.elementType == qamEmbeddedRenderer),
      ); // need elementType, because type is actually mobx wrapper
    if (qamNode) {
      // Only affects this fiber node so we don't need to unpatch here
      qamNode.type = qamNode.elementType.type;
      if (qamNode?.alternate) {
        qamNode.alternate.type = qamNode.type;
      }
    }
  }

  deinit() {
    this.qamBrowserViewPatch?.unpatch();
    this.qamEmbeddedPatch?.unpatch();
  }

  add(tab: Tab) {
    return this.qamState.add(tab);
  }

  removeById(id: QuickAccessTab | number) {
    return this.qamState.removeById(id);
  }

  addPatch(tab: QuickAccessTab | number, patch: TabPatch) {
    return this.qamState.addPatch(tab, patch);
  }

  removePatch(tab: QuickAccessTab | number, patch: TabPatch) {
    return this.qamState.removePatch(tab, patch);
  }

  private render({ children }: { children: any[] }) {
    const { tabs, patches, visible } = useDeckyQAMState();
    const existingTabs = qamTabsOf(findInReactTree(children, (x) => x?.props?.tabs));
    if (!existingTabs) {
      // a throw here would crash Steam's Quick Access menu; without the tabs array there is only no Decky tab
      if (!this.tabsMissingLogged) this.error("Quick Access tabs not found in Steam's menu, no Decky tab");
      this.tabsMissingLogged = true;
      return children;
    }
    for (const tabKey in existingTabs) {
      let tab = existingTabs[tabKey];
      if (!tab) continue;

      const replaced = this.toReplace.get(tab.key);
      if (replaced) {
        existingTabs[tabKey].panel = replaced;
        this.toReplace.delete(tab.key);
      }
      if (tab.key && patches.has(tab.key)) {
        this.toReplace.set(
          tab.key,
          // @ts-ignore
          existingTabs[tabKey].panel,
        );
        patches.get(tab.key)?.forEach((patch) => {
          const oType = existingTabs[tabKey].panel.type;
          let patched;
          try {
            patched = patch({
              ...existingTabs[tabKey].props,
              panel: {
                ...cloneElement(existingTabs[tabKey].panel),
                type: existingTabs[tabKey].panel[isPatched] ? oType : (props) => createElement(oType, props),
              },
            }).panel;
          } catch (e) {
            // a broken plugin patch keeps the tab as it was instead of breaking the Quick Access menu
            this.error(`Tab patch for ${tab.key} failed`, e);
            return;
          }
          existingTabs[tabKey].panel = patched;
          existingTabs[tabKey].panel[isPatched] = true;
        });
      }

      if (patches.has(tab?.key)) {
        const patchList = patches.get(tab?.key)!;
        for (const patch of patchList) {
          try {
            existingTabs[tabKey] = tab = patch(tab);
          } catch (e) {
            this.error(`Tab patch for ${tab.key} failed`, e);
          }
        }
      }
    }
    const deckyTabs = tabs.map(({ title, icon, content, id }) => {
      const tab: TabData = {
        key: id,
        title,
        tab: icon,
        decky: true,
        initialVisibility: visible,
        panel: null,
      };
      tab.panel = (
        <PluginBoundary>
          <QuickAccessVisibleStateProvider tab={tab}>{content}</QuickAccessVisibleStateProvider>
        </PluginBoundary>
      );
      return tab;
    });
    putDeckyTabs(existingTabs, deckyTabs);
    for (let tab of existingTabs) {
      if (tab?.decky) {
        if (tab?.qAMVisibilitySetter) {
          tab?.qAMVisibilitySetter(visible);
        } else {
          tab.initialVisibility = visible;
        }
      }
    }
    return children;
  }
}

export default TabsHook;
