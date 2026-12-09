// Steam ships its UI in two builds: webpack (stable client) and Vite ES modules (beta client).
// src/index.ts loads @decky/ui 4 or 5 to match. Lookups into Steam go through findInSteam, so a Steam update that
// breaks one of them costs one feature, not the whole loader, and the fix is one more entry in its list.
// steam-watch/needles.json (DeckyReloaded/steam-watch) checks these lookups on every Steam update: keep it in step.
import Logger from './logger';

const logger = new Logger('SteamUI');

export const isEsmSteam = () => !window.webpackChunksteamui;

/**
 * Tries each way of finding `what` in order and returns the first truthy result.
 * A way may throw (e.g. a @decky/ui 5 function on webpack Steam); that counts as "not found".
 */
export function findInSteam<T>(what: string, ways: Array<() => T | undefined | null>): T | undefined {
  for (const way of ways) {
    try {
      const found = way();
      if (found) return found;
    } catch {
      // try the next way
    }
  }
  logger.error(`Not found in this Steam build: ${what}`);
  return undefined;
}

/** Runs one loader feature's setup; a failure is logged and the rest of the loader keeps going. */
export function startFeature(name: string, setup: () => void) {
  try {
    setup();
  } catch (e) {
    logger.error(`${name} is unavailable on this Steam build`, e);
  }
}
