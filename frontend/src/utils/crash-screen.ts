// What the crash screen says and offers (docs/design/crash-screen.md). No React and nothing of Steam.
import type { ErrorSource } from './errors';

export type CrashKind = 'steam' | 'steam_plugins' | 'loader' | 'plugin' | 'plugin_off';
export type MainAction = 'retry' | 'restart_steam' | 'turn_off' | 'all_off';

/**
 * `loaded`: whether the plugin runs; one that does not was turned off before, and that did not help. `any`: whether any
 * runs; one that changed Steam's own parts leaves no trace in an error of theirs.
 */
export function crashKind([, wasPlugin, isSteam]: ErrorSource, loaded: boolean, any: boolean): CrashKind {
  if (wasPlugin) return loaded ? 'plugin' : 'plugin_off';
  if (!isSteam) return 'loader';
  return any ? 'steam_plugins' : 'steam';
}

/** The main one first. */
export function mainActions(kind: CrashKind): MainAction[] {
  if (kind === 'plugin') return ['turn_off', 'retry', 'restart_steam'];
  if (kind === 'steam_plugins') return ['retry', 'restart_steam', 'all_off'];
  return kind === 'plugin_off' ? ['restart_steam', 'retry'] : ['retry', 'restart_steam'];
}

/**
 * The places of the updates the crash screen leaves out: refused ones, and those only the install window can tell about:
 * that they want more than the installed version has, or replace another plugin in the same folder.
 */
export function leftOut<T extends { error?: unknown; same_folder?: unknown }>(
  checks: T[],
  wantsMore: (check: T) => unknown,
): number[] {
  return checks.flatMap((check, i) => (check.error || check.same_folder || wantsMore(check) ? [i] : []));
}

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

export type Direction = 'up' | 'down' | 'left' | 'right';

/** The button next to `from` in a direction; `from` itself when there is none. */
export function nextButton(boxes: Box[], from: number, direction: Direction): number {
  const middle = (box: Box) => ({ x: box.left + box.width / 2, y: box.top + box.height / 2 });
  const start = middle(boxes[from]);
  const sideways = direction === 'left' || direction === 'right';
  const sign = direction === 'right' || direction === 'down' ? 1 : -1;
  let best = from;
  let shortest = Infinity;
  boxes.forEach((box, i) => {
    const { x, y } = middle(box);
    const sameRow = Math.abs(y - start.y) < Math.min(box.height, boxes[from].height) / 2;
    const along = sign * (sideways ? x - start.x : y - start.y);
    if (i === from || sameRow !== sideways || along <= 0) return;
    // the nearest row counts first, then the place in it
    const distance = sideways ? along : along * 1000 + Math.abs(x - start.x);
    if (distance < shortest) [best, shortest] = [i, distance];
  });
  return best;
}

// Also in the translations as `CrashScreen`, a test compares them. Here for when those cannot be read.
export const ENGLISH = {
  all_plugins: 'All plugins',
  cause_loader: 'The cause is probably DeckyReloaded itself.',
  cause_plugin: 'Probably because of the plugin {{name}}.',
  cause_plugin_off: 'The plugin {{name}} is already turned off, but the error is still there.',
  cause_steam: 'The cause is probably Steam itself, not a plugin.',
  cause_steam_plugins: 'The cause is probably Steam itself, but it can also be a plugin.',
  channel: 'Channel: {{name}}',
  check: 'Check',
  checking: 'Checking for updates…',
  confirm: 'Press again',
  debug: 'Remote debugging and SSH',
  debug_desc: 'For developers, until the device restarts.',
  debug_on: 'On. Debugger: http://{{ip}}:8081, SSH: {{ip}}',
  debug_on_no_ip: 'On.',
  details: 'Error details',
  failed: 'That did not work: {{reason}}',
  go_back: 'Back to {{version}}',
  go_back_to: 'Go back to {{name}}',
  going_back: 'Going back to {{version}}…',
  hint: 'If the error comes back, report it at github.com/DeckyReloaded/decky-reloaded/issues.',
  loader: 'DeckyReloaded',
  more: 'More options',
  no_answer: 'DeckyReloaded does not answer.',
  plugin: 'Plugin {{name}}',
  plugin_desc: 'Uninstalling keeps its data.',
  plugins_current: 'All plugins are up to date.',
  plugins_left: 'Not updated: {{names}}. Update them from the plugin list.',
  plugins_updated: 'Updated: {{count}}',
  restart: 'Restart',
  restart_steam: 'Restart Steam',
  restarting_loader: 'Restarting DeckyReloaded…',
  restarting_steam: 'Restarting Steam…',
  retry: 'Try again',
  save: 'Save report',
  saved: 'Saved: {{path}}',
  title: "Steam's interface stopped working",
  turn_off: 'Turn off',
  turn_off_all: 'Turn off all plugins',
  turn_off_name: 'Turn off {{name}}',
  turn_on: 'Turn on',
  turning_off: 'Turning off {{name}}…',
  uninstall: 'Uninstall',
  uninstalling: 'Uninstalling {{name}}…',
  until_next_start: 'DeckyReloaded until the device restarts',
  up_to_date: 'You have the newest version.',
  update_all: 'Update all',
  update_to: 'Update to {{name}}',
  updates: 'Updates',
  updating: 'Updating… {{percent}}%',
  updating_plugins: 'Updating plugins…',
  working: 'One moment…',
};

export type CrashText = keyof typeof ENGLISH;

/** A value with its own direction: in Arabic text `1.0.0-pre.3` is otherwise drawn as `pre.3-1.0.0`. */
export const isolate = (value: string) => `\u2068${value}\u2069`;

export function fill(text: string, values: Record<string, string | number> = {}): string {
  const arabic = /[\u0600-\u06ff]/.test(text);
  return text.replace(/{{(\w+)}}/g, (all, name) => {
    const value = String(values[name] ?? all);
    return arabic ? isolate(value) : value;
  });
}
