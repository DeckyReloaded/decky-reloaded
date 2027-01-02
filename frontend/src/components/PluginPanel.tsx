import { FC, PropsWithChildren, useEffect, useState } from 'react';

import { Plugin } from '../plugin';
import { useDeckyState } from './DeckyState';
import PanelCrashed from './PanelCrashed';
import PluginBoundary from './PluginBoundary';
import { useQuickAccessVisible } from './QuickAccessVisibleState';

// Its effect runs only when the whole panel was drawn.
const Opened: FC<PropsWithChildren<{ onOpened(): void }>> = ({ children, onOpened }) => {
  useEffect(onOpened, []);
  return <>{children}</>;
};

/** A plugin's own panel, with what is shown when it fails. */
const PluginPanel: FC<{ plugin: Plugin; onDisabled(): void }> = ({ plugin, onDisabled }) => {
  const { setPanelError, clearPanelError } = useDeckyState();
  const visible = useQuickAccessVisible();
  const [attempt, setAttempt] = useState(0); // another key draws the panel from the start

  return (
    <PluginBoundary
      key={attempt}
      onCrash={(error) => setPanelError(plugin.name, error, true)}
      fallback={<PanelCrashed name={plugin.name} onRetry={() => setAttempt(attempt + 1)} onDisabled={onDisabled} />}
    >
      {(visible || plugin.alwaysRender) && (
        <Opened onOpened={() => clearPanelError(plugin.name, true)}>{plugin.content}</Opened>
      )}
    </PluginBoundary>
  );
};

export default PluginPanel;
