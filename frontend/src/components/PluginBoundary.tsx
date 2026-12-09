import { ErrorBoundary } from '@decky/ui';
import { FC, PropsWithChildren, createElement } from 'react';

// Error boundary around UI a plugin added through the loader API. A crash stays inside it, so the crash guard in
// errorboundary-hook.tsx does not turn the plugin off for it. `quiet` renders nothing on a crash: for UI drawn over
// Steam's own (global components, toasts, icons), where the full crash screen would cover the whole interface.
const PluginBoundary: FC<PropsWithChildren<{ quiet?: boolean }>> = ({ children, quiet }) =>
  createElement(ErrorBoundary as any, { _deckyContained: true, fallback: quiet ? null : undefined }, children);

export default PluginBoundary;
