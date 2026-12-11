import { ErrorBoundary } from '@decky/ui';
import { FC, Fragment, PropsWithChildren, ReactNode, createElement } from 'react';

// Error boundary around UI a plugin added through the loader API. A crash stays inside it, so the crash guard in
// errorboundary-hook.tsx does not turn the plugin off for it. `quiet` renders nothing on a crash: for UI drawn over
// Steam's own (global components, toasts, icons), where the full crash screen would cover the whole interface.
const PluginBoundary: FC<
  PropsWithChildren<{ quiet?: boolean; fallback?: ReactNode; onCrash?(error: unknown): void }>
> = ({ children, quiet, fallback, onCrash }) =>
  ErrorBoundary // not there: a new Steam moved it, then plugins' UI is better without one than not at all
    ? createElement(
        ErrorBoundary as any,
        { _deckyContained: true, _deckyOnCrash: onCrash, fallback: quiet ? null : fallback },
        children,
      )
    : createElement(Fragment, null, children);

export default PluginBoundary;
