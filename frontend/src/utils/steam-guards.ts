// Checks around places where the panel relies on Steam's internals, so a Steam update that changes one costs as little
// as possible: a missing piece is logged and skipped instead of stopping the panel or crashing Steam's interface.
// When Steam is as expected, every one of them does exactly what the code did before.

export const APP_METHODS_MISSING_MS = 30_000;
export const APP_STILL_STARTING_MS = 5 * 60_000;

/**
 * Waits until Steam's App says its start is done. Without either known method (renamed) it goes on after
 * APP_METHODS_MISSING_MS; when they never answer true, after APP_STILL_STARTING_MS. The result says which.
 */
export async function waitForSteamApp(
  getApp: () => any,
  sleep: (ms: number) => Promise<unknown>,
  now: () => number = Date.now,
): Promise<'ready' | 'no-methods' | 'still-starting'> {
  const start = now();
  for (;;) {
    const app = getApp();
    if (app?.BFinishedInitBeforeLogin?.() ?? app?.BFinishedInitStageOne?.()) return 'ready';
    const known = typeof app?.BFinishedInitBeforeLogin == 'function' || typeof app?.BFinishedInitStageOne == 'function';
    if (now() - start >= (known ? APP_STILL_STARTING_MS : APP_METHODS_MISSING_MS))
      return known ? 'still-starting' : 'no-methods';
    await sleep(16); // about once a frame: a zero timeout spins while Steam is still loading
  }
}

/** The JSX runtime for window.SP_JSX from Steam's module; React.createElement does the same when it is not found. */
export function jsxRuntimeOf(jsxModule: any, React: any): { jsx: any; jsxs: any; Fragment: any } {
  if (jsxModule?.jsxs) return jsxModule;
  if (jsxModule?.jsx) return { jsx: jsxModule.jsx, jsxs: jsxModule.jsx, Fragment: React.Fragment };
  const jsx = (type: any, props: any, key?: any) =>
    React.createElement(type, key === undefined ? props : { ...props, key });
  return { jsx, jsxs: jsx, Fragment: React.Fragment };
}

/** Calls `check` every `stepMs` until it is true (true) or `timeoutMs` passed (false); a throw counts as false. */
export async function waitFor(
  check: () => unknown,
  timeoutMs: number,
  sleep: (ms: number) => Promise<unknown>,
  stepMs = 100,
  now: () => number = Date.now,
): Promise<boolean> {
  const start = now();
  for (;;) {
    try {
      if (check()) return true;
    } catch {
      // not there yet
    }
    if (now() - start >= timeoutMs) return false;
    await sleep(stepMs);
  }
}

/** Steam's gamepad window found before is no longer found and really closed, not only no longer matched by findSP. */
export const spWindowDied = (before: { closed?: boolean } | undefined, now: unknown) =>
  !!before && !now && before.closed === true;

/** The route lists in the gamepad router's render: main routes, and /appoverlay with /apprunning. */
export function gamepadRouteLists(children: any): { main?: any[]; ingame?: any[] } {
  const lists = children?.props?.children;
  const list = (i: number) => (Array.isArray(lists?.[i]?.props?.children) ? lists[i].props.children : undefined);
  return { main: list(0), ingame: list(1) };
}

/** The tabs array of the Quick Access menu, or undefined when Steam's tree has no such node. */
export const qamTabsOf = (node: any): any[] | undefined =>
  Array.isArray(node?.props?.tabs) ? node.props.tabs : undefined;

/**
 * Makes `tabs` the loader's only tabs in Steam's array, after Steam's own. One that is there already stays the same
 * object: its panel tells the content through it when the menu opens and closes.
 */
export function putDeckyTabs(steamTabs: any[], tabs: { key: unknown }[]) {
  const added = steamTabs.filter((tab) => tab?.decky);
  const old = [...added];
  // taken out one by one: two plugins can use the same id
  const now = tabs.map((tab) => {
    const at = old.findIndex((t) => t.key === tab.key);
    return at < 0 ? tab : old.splice(at, 1)[0];
  });
  if (!old.length && added.length == tabs.length) return;
  steamTabs.splice(0, steamTabs.length, ...steamTabs.filter((tab) => !tab?.decky), ...now);
}

/** Whether a game runs; no when Steam does not say. */
export function gameRuns(store: any): boolean {
  try {
    return !!store?.MainRunningApp;
  } catch {
    return false;
  }
}

/** The next notification id; 0 without Steam's NotificationStore (then ProcessNotification fails and is logged). */
export const nextNotificationId = (store: any): number => (store ? store.m_nNextTestNotificationID++ : 0);
