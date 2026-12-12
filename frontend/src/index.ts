// Sets up DFL, then loads start.ts which starts up the loader.
// Two Steam UI builds exist: webpack (stable) and Vite ES modules (beta). Each needs its own @decky/ui major:
// 4.x for webpack, 5.x for ES modules. The loader code itself reads @decky/ui from window.DFL (see rollup config).
//
// No static imports here: Steam loads this file as index.js?v=<version>. Code shared with other chunks would be
// imported by them as ./index.js, a second module for the browser, and all of this would run twice.
export {}; // still a module for TypeScript

declare global {
  interface Window {
    _deckyModuleResolverInternals: {
      scopes: Map<number, Record<string, any>>;
      scopedObjects: Map<number, any>;
    };
  }
}

interface SteamAppInitialization {
  BFinishedInitBeforeLogin?: () => boolean;
  BFinishedInitStageOne?: () => boolean;
}

interface ModuleFinder {
  findModule: (filter: (m: any) => boolean) => any;
}

const isSteamAppInitialized = () => {
  const app = window.App as unknown as SteamAppInitialization | undefined;
  return app?.BFinishedInitBeforeLogin?.() ?? app?.BFinishedInitStageOne?.() ?? false;
};

async function setupEsmModules(ws: import('./wsrouter').WSRouter): Promise<ModuleFinder> {
  let moduleId = 0;
  const int = (window._deckyModuleResolverInternals = {
    scopes: new Map(),
    scopedObjects: new Map(),
  });
  const resolveThroughBackend = ws.callable<[objectKey: number]>('instrumentation/resolve_scope');
  async function resolveModuleScope(objectFromScope: any, moduleForDebug?: string) {
    let ret;
    const id = ++moduleId;
    try {
      int.scopedObjects.set(id, objectFromScope);
      await resolveThroughBackend(id);
      ret = int.scopes.get(id);
    } catch (e) {
      console.debug(`[Decky:Instrumentation] Scope resolution failed for module ${moduleForDebug}`, e);
    } finally {
      int.scopes.delete(id);
      int.scopedObjects.delete(id);
    }
    return ret;
  }

  // deliberate partial import
  const DFLModules = await import('@decky/ui-esm/dist/module-system');
  // When Steam reloads its context during startup, scope resolution fails and only a few modules load; React is
  // then missing. Start over a few times before giving up.
  for (let attempt = 1; attempt <= 3; attempt++) {
    await DFLModules.initModules(resolveModuleScope);
    if (attempt == 3 || DFLModules.findModule((m) => m.Component && m.PureComponent && m.useLayoutEffect)) break;
    console.warn(`[Decky:Boot] Steam modules incomplete (${DFLModules.modules.size} loaded), attempt ${attempt} of 3`);
    DFLModules.modules.clear();
    DFLModules.moduleScopes.clear();
    DFLModules.processedModules.length = 0;
    await new Promise((r) => setTimeout(r, 1000));
  }
  // @ts-ignore
  window.DFLModules = DFLModules;
  return DFLModules;
}

(async () => {
  console.debug('[Decky:Boot] Frontend init');

  console.debug('[Decky:Boot] Authenticating with Decky backend...');
  window.deckyAuthToken = await fetch('http://127.0.0.1:1337/auth/token').then((r) => r.text());
  console.debug('[Decky:Boot] Connecting to Decky backend...');
  const ws = (window.DeckyBackend = new (await import('./wsrouter')).WSRouter());
  await ws.connect();

  console.time('[Decky:Boot] Waiting for SteamApp init stage 1 to finish...');

  while (!isSteamAppInitialized()) {
    // about once a frame: a zero timeout spins while Steam is still loading. Can't use DFL sleep here.
    await new Promise((r) => setTimeout(r, 16));
  }

  console.timeEnd('[Decky:Boot] Waiting for SteamApp init stage 1 to finish...');

  const esm = (await import('./steam-ui')).isEsmSteam();
  console.debug(`[Decky:Boot] Steam UI build: ${esm ? 'ES modules' : 'webpack'}`);

  if (!window.SP_REACT) {
    console.debug('[Decky:Boot] Setting up module system & React globals...');
    // deliberate partial import
    const finder: ModuleFinder = esm ? await setupEsmModules(ws) : await import('@decky/ui/dist/webpack');
    window.SP_REACT = finder.findModule((m) => m.Component && m.PureComponent && m.useLayoutEffect);
    window.SP_REACTDOM =
      finder.findModule((m) => m.createPortal && m.createRoot) ||
      finder.findModule((m) => m.createPortal && m.__DOM_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE);

    console.debug('[Decky:Boot] Setting up JSX internals...');
    const jsxModule = finder.findModule((m) => (m.jsx && m.jsxs) || (m.jsx && Object.keys(m).length == 1));
    if (jsxModule?.jsxs) {
      window.SP_JSX = jsxModule;
    } else {
      window.SP_JSX = {
        jsx: jsxModule.jsx,
        jsxs: jsxModule.jsx,
        Fragment: window.SP_REACT.Fragment,
      };
    }
  }
  console.debug('[Decky:Boot] Setting up @decky/ui...');
  // The bare '@decky/ui' specifier is mapped to window.DFL, so the full packages are imported by path.
  window.DFL = esm
    ? await import('@decky/ui-esm/dist/index')
    : (await import('./dfl-stable')).withScopeFinders(
        await import('@decky/ui/dist/index'),
        await import('@decky/ui-esm/dist/module-system'),
      );
  console.debug('[Decky:Boot] Starting Decky!');
  await import('./start');
})();
