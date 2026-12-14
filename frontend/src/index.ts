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

interface ModuleFinder {
  findModule: (filter: (m: any) => boolean) => any;
}

// Without drl/panel_ready (start.tsx) the core logs that the panel did not start; the reason is in Steam's console.
const bootFailed = (reason: string, e?: unknown) =>
  console.error(`[Decky:Boot] ${reason}, the panel does not start`, ...(e === undefined ? [] : [e]));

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
  try {
    window.deckyAuthToken = await fetch('http://127.0.0.1:1337/auth/token').then((r) => r.text());
  } catch (e) {
    return bootFailed('No answer from the loader at 127.0.0.1:1337', e);
  }
  console.debug('[Decky:Boot] Connecting to Decky backend...');
  const ws = (window.DeckyBackend = new (await import('./wsrouter')).WSRouter());
  await ws.connect();
  const guards = await import('./utils/steam-guards');

  console.time('[Decky:Boot] Waiting for SteamApp init stage 1 to finish...');
  // Can't use DFL sleep here
  const appState = await guards.waitForSteamApp(
    () => window.App,
    (ms) => new Promise((r) => setTimeout(r, ms)),
  );
  console.timeEnd('[Decky:Boot] Waiting for SteamApp init stage 1 to finish...');
  if (appState == 'no-methods')
    console.error('[Decky:Boot] Steam has no App.BFinishedInitBeforeLogin or BFinishedInitStageOne, going on anyway');
  else if (appState == 'still-starting')
    console.error('[Decky:Boot] Steam has not finished starting after 5 minutes, going on anyway');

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

    if (!window.SP_REACT) return bootFailed("React not found in Steam's modules");
    if (!window.SP_REACTDOM) console.error("[Decky:Boot] ReactDOM not found in Steam's modules");

    console.debug('[Decky:Boot] Setting up JSX internals...');
    const jsxModule = finder.findModule((m) => (m.jsx && m.jsxs) || (m.jsx && Object.keys(m).length == 1));
    if (!jsxModule) console.error("[Decky:Boot] JSX runtime not found in Steam's modules, using React.createElement");
    window.SP_JSX = guards.jsxRuntimeOf(jsxModule, window.SP_REACT);
  }
  console.debug('[Decky:Boot] Setting up @decky/ui...');
  // The bare '@decky/ui' specifier is mapped to window.DFL, so the full packages are imported by path.
  // A Steam module that @decky/ui needs while it loads can be missing after a Steam update.
  try {
    window.DFL = esm
      ? await import('@decky/ui-esm/dist/index')
      : (await import('./dfl-stable')).withScopeFinders(
          await import('@decky/ui/dist/index'),
          await import('@decky/ui-esm/dist/module-system'),
        );
  } catch (e) {
    return bootFailed('@decky/ui could not load on this Steam build', e);
  }
  console.debug('[Decky:Boot] Starting Decky!');
  try {
    await import('./start');
  } catch (e) {
    bootFailed('The loader could not load', e);
  }
})();
