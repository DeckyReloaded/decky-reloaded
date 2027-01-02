/** Steam's column of Quick Access tabs is short. */
export const MOST_PINNED = 3;

/** The plugins that get a tab of their own, in the order they were pinned: those that run and have a panel. */
export function pinnedTabs<T extends { name: string; content?: unknown }>(pinned: string[], plugins: T[]): T[] {
  return pinned
    .map((name) => plugins.find((plugin) => plugin.name === name && plugin.content))
    .filter((plugin): plugin is T => !!plugin)
    .slice(0, MOST_PINNED);
}
