import { useEffect, useState } from 'react';

/** A plugin that is not running normally, as the DeckyReloaded core's supervisor sees it (docs/design/plugin-host.md). */
export type PluginState =
  | { state: 'restarting'; at: number }
  | { state: 'stopped'; crashes: number }
  | { state: 'waiting' }; // its backend starts at the first call

/** `{name: state}` for plugins that crashed or wait, kept current by the core's `drl/plugin_state` events. A running plugin
 * has no entry. Without the core (plain backend) the route is missing and nothing is shown. */
export function usePluginStates(): Record<string, PluginState> {
  const [states, setStates] = useState<Record<string, PluginState>>({});

  useEffect(() => {
    const onChange = (name: string, state: PluginState | null) =>
      setStates((old) => {
        const { [name]: _, ...rest } = old;
        return state ? { ...rest, [name]: state } : rest;
      });
    DeckyBackend.addEventListener('drl/plugin_state', onChange);
    DeckyBackend.call<[], Record<string, PluginState>>('drl/plugin_states')
      .then(setStates)
      .catch(() => {});
    return () => DeckyBackend.removeEventListener('drl/plugin_state', onChange);
  }, []);

  return states;
}

/** Whole seconds until `at` (ms since the epoch), counting down while shown. */
export function useSecondsUntil(at: number | undefined): number {
  const left = () => (at === undefined ? 0 : Math.ceil((at - Date.now()) / 1000));
  const [seconds, setSeconds] = useState(left);
  useEffect(() => {
    setSeconds(left());
    if (at === undefined) return;
    const timer = setInterval(() => setSeconds(left()), 1000);
    return () => clearInterval(timer);
  }, [at]);
  return seconds;
}
