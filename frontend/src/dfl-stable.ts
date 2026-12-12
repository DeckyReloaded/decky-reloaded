// @decky/ui 5.x adds finders for variables inside Steam's ES modules (beta). On webpack Steam (stable) there are none,
// so the same finders over no module scopes find nothing: a plugin built with 5.x that calls them without a check
// (TabMaster from DeckyHub) still loads, and the ones that check fall back to their webpack way as before.
export const SCOPE_FINDERS = [
  'findVar',
  'findScope',
  'findScopeDetailsByVar',
  'findModuleScopeByVar',
  'createScopeMapping',
  'createVarMapping',
] as const;

export function withScopeFinders<T extends object>(dfl: T, moduleSystem: Record<string, unknown>): T {
  const added = Object.fromEntries(SCOPE_FINDERS.filter((n) => !(n in dfl)).map((n) => [n, moduleSystem[n]]));
  return { ...dfl, ...added };
}
