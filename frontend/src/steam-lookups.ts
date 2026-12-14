// Extra ways to find things in Steam's UI, delivered as data (DeckyReloaded/steam-watch, lookups.json), so a Steam
// update can be fixed without a loader release. Data only: where to look and what text or pattern to match, never
// code. A way that does not validate is dropped; the ways built into the loader always stay.

export const LOOKUPS_URL = 'https://raw.githubusercontent.com/DeckyReloaded/steam-watch/main/lookups.json';
export const LOOKUPS_FORMAT = 1;
export const LOOKUPS_MAX_BYTES = 256 * 1024;

const FINDS = ['var', 'export', 'moduleByExport', 'scopeByVar', 'module'] as const;
const SOURCES = ['fn', 'type', 'render', 'value'] as const;
const BUILDS = ['webpack', 'esm'] as const;

export interface Matcher {
  of?: (typeof SOURCES)[number];
  includes?: string;
  regex?: string;
  equals?: string;
  keys?: string[];
}

export interface Way {
  find: (typeof FINDS)[number];
  match: Matcher;
  minExports?: number;
  pick?: Matcher;
  get?: string;
  builds?: (typeof BUILDS)[number][];
}

export type Lookups = Record<string, Way[]>;

/** The @decky/ui functions a way can use; missing ones (e.g. findVar on webpack Steam) make the way fail. */
export interface Finder {
  findVar?: (f: (v: any) => boolean) => any;
  findModuleExport?: (f: (v: any) => boolean) => any;
  findModuleByExport?: (f: (v: any) => boolean, minExports?: number) => any;
  findModuleScopeByVar?: (f: (v: any) => boolean) => any;
  findModule?: (f: (v: any) => boolean) => any;
}

// Lookups whose result is not one found thing (toast-classes is a pair of class tables): a way from data would give
// them the wrong shape, so data cannot add ways for them.
export const CODE_ONLY_LOOKUPS = ['toast-classes'];

const isString = (v: unknown): v is string => typeof v == 'string' && v.length > 0 && v.length <= 1000;

function checkMatcher(m: any, where: string): string | null {
  if (!m || typeof m != 'object') return `${where}: not an object`;
  if (m.keys !== undefined) {
    if (!Array.isArray(m.keys) || !m.keys.length || !m.keys.every(isString)) return `${where}: bad keys`;
    return null;
  }
  if (!SOURCES.includes(m.of)) return `${where}: unknown "of"`;
  const tests = ['includes', 'regex', 'equals'].filter((k) => m[k] !== undefined);
  if (tests.length != 1 || !isString(m[tests[0]])) return `${where}: needs exactly one of includes, regex, equals`;
  if (m.regex !== undefined) {
    try {
      new RegExp(m.regex);
    } catch {
      return `${where}: bad regex`;
    }
  }
  return null;
}

function checkWay(w: any, where: string): string | null {
  if (!w || typeof w != 'object') return `${where}: not an object`;
  if (!FINDS.includes(w.find)) return `${where}: unknown "find"`;
  if (w.minExports !== undefined && !(Number.isInteger(w.minExports) && w.minExports >= 0))
    return `${where}: bad minExports`;
  if (w.get !== undefined && !isString(w.get)) return `${where}: bad get`;
  if (w.builds !== undefined && !(Array.isArray(w.builds) && w.builds.every((b: any) => BUILDS.includes(b))))
    return `${where}: bad builds`;
  return (
    checkMatcher(w.match, `${where}.match`) ?? (w.pick === undefined ? null : checkMatcher(w.pick, `${where}.pick`))
  );
}

/** Validates lookups.json; invalid ways are left out and reported. */
export function parseLookups(data: any): { lookups: Lookups; errors: string[] } {
  const lookups: Lookups = {};
  const errors: string[] = [];
  if (!data || data.format !== LOOKUPS_FORMAT || !data.lookups || typeof data.lookups != 'object')
    return { lookups, errors: [`not a format ${LOOKUPS_FORMAT} lookups file`] };
  for (const [id, ways] of Object.entries<any>(data.lookups)) {
    if (!Array.isArray(ways)) {
      errors.push(`${id}: not a list`);
      continue;
    }
    if (CODE_ONLY_LOOKUPS.includes(id)) {
      errors.push(`${id}: only the loader can find this`);
      continue;
    }
    ways.forEach((w, i) => {
      const error = checkWay(w, `${id}[${i}]`);
      if (error) errors.push(error);
      else (lookups[id] ??= []).push(w);
    });
  }
  return { lookups, errors };
}

function textOf(v: any, of: Matcher['of']): string | undefined {
  try {
    if (of == 'fn') return typeof v == 'function' ? Function.prototype.toString.call(v) : undefined;
    if (of == 'type') return typeof v?.type == 'function' ? Function.prototype.toString.call(v.type) : undefined;
    if (of == 'render') return typeof v?.render == 'function' ? Function.prototype.toString.call(v.render) : undefined;
    return typeof v == 'string' ? v : undefined;
  } catch {
    return undefined;
  }
}

export function compileMatcher(m: Matcher): (v: any) => boolean {
  if (m.keys) {
    const keys = m.keys;
    return (v) => (typeof v == 'object' || typeof v == 'function') && v != null && keys.every((k) => v[k]);
  }
  const regex = m.regex === undefined ? null : new RegExp(m.regex);
  return (v) => {
    const text = textOf(v, m.of);
    if (text === undefined) return false;
    if (regex) return regex.test(text);
    return m.includes !== undefined ? text.includes(m.includes) : text == m.equals;
  };
}

/** A way as a function for findInSteam; it throws when its @decky/ui function does not exist on this Steam. */
export function compileWay(way: Way, dfl: Finder, build: (typeof BUILDS)[number]): () => any {
  const match = compileMatcher(way.match);
  const pick = way.pick && compileMatcher(way.pick);
  return () => {
    if (way.builds && !way.builds.includes(build)) return undefined;
    let found;
    switch (way.find) {
      case 'var':
        found = dfl.findVar!(match);
        break;
      case 'export':
        found = dfl.findModuleExport!(match);
        break;
      case 'moduleByExport':
        found = dfl.findModuleByExport!(match, way.minExports);
        break;
      case 'scopeByVar':
        found = dfl.findModuleScopeByVar!(match);
        break;
      case 'module':
        found = dfl.findModule!(match);
        break;
    }
    if (found && pick) found = Object.values(found).find(pick);
    if (found && way.get) found = found[way.get];
    return found;
  };
}

export const LOOKUPS_CACHE_KEY = 'drl.steamLookups';
export const LOOKUPS_REFRESH_MS = 6 * 60 * 60 * 1000;

interface CachedLookups {
  fetchedAt: number;
  data: unknown;
}

export interface LookupsDeps {
  fetch: (url: string, init?: RequestInit) => Promise<Response>;
  storage: Pick<Storage, 'getItem' | 'setItem'>;
  now: number;
}

function readCache(storage: LookupsDeps['storage']): CachedLookups | null {
  try {
    const cached = JSON.parse(storage.getItem(LOOKUPS_CACHE_KEY) ?? 'null');
    return cached && typeof cached.fetchedAt == 'number' ? cached : null;
  } catch {
    return null;
  }
}

/** Lookups from the last download; used right away at startup, before any network request. */
export function readCachedLookups(storage: LookupsDeps['storage']): Lookups {
  const cached = readCache(storage);
  return cached ? parseLookups(cached.data).lookups : {};
}

/** Downloads lookups.json at most every LOOKUPS_REFRESH_MS; the loader uses it from its next start. */
export async function refreshLookups(
  deps: LookupsDeps,
): Promise<{ result: 'fresh' | 'updated' | 'failed'; errors: string[] }> {
  const cached = readCache(deps.storage);
  if (cached && deps.now - cached.fetchedAt < LOOKUPS_REFRESH_MS) return { result: 'fresh', errors: [] };
  try {
    const res = await deps.fetch(LOOKUPS_URL, { cache: 'no-store' });
    if (!res.ok) return { result: 'failed', errors: [`HTTP ${res.status}`] };
    const text = await res.text();
    if (text.length > LOOKUPS_MAX_BYTES) return { result: 'failed', errors: ['file too large'] };
    const data = JSON.parse(text);
    const { errors } = parseLookups(data);
    if (data?.format !== LOOKUPS_FORMAT) return { result: 'failed', errors };
    deps.storage.setItem(LOOKUPS_CACHE_KEY, JSON.stringify({ fetchedAt: deps.now, data }));
    return { result: 'updated', errors };
  } catch (e) {
    return { result: 'failed', errors: [String(e)] };
  }
}
