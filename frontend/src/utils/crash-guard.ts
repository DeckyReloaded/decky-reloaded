// Decides what to do when a plugin crashes Steam's interface: retry once, then turn the plugin off, then show the
// crash screen (turning it off did not help). Crashes of the same plugin more than CRASH_WINDOW_MS apart start over.
export type CrashAction = 'retry' | 'disable' | 'show';

export const CRASH_WINDOW_MS = 60_000;

export class CrashGuard {
  private last = new Map<string, { count: number; at: number }>();

  decide(plugin: string, now: number = Date.now()): CrashAction {
    const prev = this.last.get(plugin);
    const count = prev && now - prev.at < CRASH_WINDOW_MS ? prev.count + 1 : 1;
    this.last.set(plugin, { count, at: now });
    return count == 1 ? 'retry' : count == 2 ? 'disable' : 'show';
  }
}
