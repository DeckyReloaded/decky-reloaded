/**
 * Percent of one core a plugin used between two readings of its CPU time, which is in ticks of 1/100 s: one tick in a
 * second is 1 %. A plugin that was restarted starts over: 0.
 */
export function cpuPercent(
  before: Record<string, number>,
  after: Record<string, number>,
  seconds: number,
): Record<string, number> {
  return Object.fromEntries(
    Object.entries(after)
      .filter(([name]) => name in before)
      .map(([name, ticks]) => [name, Math.max(0, ticks - before[name]) / seconds]),
  );
}
