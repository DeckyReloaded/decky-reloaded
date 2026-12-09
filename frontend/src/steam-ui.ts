// Steam ships its UI in two builds: webpack (stable client) and Vite ES modules (beta client).
// src/index.ts loads @decky/ui 4 or 5 to match. Lookups into Steam go through findInSteam, so a Steam update that
// breaks one of them costs one feature, not the whole loader, and the fix is one more entry in its list: in the code,
// or as data in DeckyReloaded/steam-watch lookups.json (see steam-lookups.ts), which needs no loader release.
// steam-watch/needles.json checks these lookups on every Steam update: keep it in step.
import Logger from './logger';
import { Lookups, compileWay, readCachedLookups, refreshLookups } from './steam-lookups';

const logger = new Logger('SteamUI');

export const isEsmSteam = () => !window.webpackChunksteamui;

let dataLookups: Lookups | undefined;

function dataWays(id: string): Array<() => any> {
  dataLookups ??= readCachedLookups(localStorage);
  const build = isEsmSteam() ? 'esm' : 'webpack';
  return (dataLookups[id] ?? []).map((way) => compileWay(way, window.DFL ?? {}, build));
}

/**
 * Tries each way of finding lookup `id` in order and returns the first truthy result: first the ways from
 * lookups.json, then the ones built into the loader. A way may throw (e.g. a @decky/ui 5 function on webpack
 * Steam); that counts as "not found".
 */
export function findInSteam<T>(id: string, ways: Array<() => T | undefined | null>): T | undefined {
  const fromData = dataWays(id);
  for (const [i, way] of [...fromData, ...ways].entries()) {
    try {
      const found = way();
      if (found) {
        if (i < fromData.length) logger.log(`${id}: found with lookups.json way ${i}`);
        return found;
      }
    } catch {
      // try the next way
    }
  }
  logger.error(`Not found in this Steam build: ${id}`);
  return undefined;
}

/** Downloads newer lookups in the background; they apply from the loader's next start. */
export async function refreshSteamLookups() {
  const { result, errors } = await refreshLookups({
    fetch: window.fetch.bind(window),
    storage: localStorage,
    now: Date.now(),
  });
  if (result != 'fresh') logger.debug(`lookups.json: ${result}`, ...errors);
}

/** Runs one loader feature's setup; a failure is logged and the rest of the loader keeps going. */
export function startFeature(name: string, setup: () => void) {
  try {
    setup();
  } catch (e) {
    logger.error(`${name} is unavailable on this Steam build`, e);
  }
}
