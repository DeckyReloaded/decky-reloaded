// Lookups into Steam go through findInSteam, so a Steam update that breaks one of them costs one feature, not the whole
// loader, and the fix is one more entry in its list: in the code, or as data in DeckyReloaded/steam-watch lookups.json
// (see steam-lookups.ts), which needs no loader release.
// steam-watch/needles.json checks these lookups on every Steam update: keep it in step.
import Logger from './logger';
import { Lookups, compileWay, readCachedLookups, refreshLookups } from './steam-lookups';

const logger = new Logger('SteamUI');

let dataLookups: Lookups | undefined;

function dataWays(id: string): Array<() => any> {
  dataLookups ??= readCachedLookups(localStorage);
  return (dataLookups[id] ?? []).map((way) => compileWay(way, window.DFL ?? {}));
}

/**
 * Tries each way of finding lookup `id` in order and returns the first truthy result: first the ways built into the
 * loader, then the ones from lookups.json, so data can only repair a lookup, never break one that works. A way may
 * throw; that counts as "not found".
 */
export function findInSteam<T>(id: string, ways: Array<() => T | undefined | null>): T | undefined {
  for (const [i, way] of [...ways, ...dataWays(id)].entries()) {
    try {
      const found = way();
      if (found) {
        if (i >= ways.length) logger.log(`${id}: found with lookups.json way ${i - ways.length}`);
        return found;
      }
    } catch {
      // try the next way
    }
  }
  logger.error(`Not found in this Steam build: ${id}`);
  return undefined;
}

/**
 * Downloads newer lookups. In the background they apply from the loader's next start; with `now`, for something that is
 * not found, at once. Whether there are lookups to try again with.
 */
export async function refreshSteamLookups(now = false): Promise<boolean> {
  const { result, errors } = await refreshLookups(
    { fetch: window.fetch.bind(window), storage: localStorage, now: Date.now() },
    now,
  );
  if (result != 'fresh') logger.debug(`lookups.json: ${result}`, ...errors);
  if (!now || result != 'updated') return false;
  dataLookups = undefined; // read them again
  return true;
}

/** Runs one loader feature's setup; a failure is logged and the rest of the loader keeps going. */
export function startFeature(name: string, setup: () => void) {
  try {
    setup();
  } catch (e) {
    logger.error(`${name} is unavailable on this Steam build`, e);
  }
}
