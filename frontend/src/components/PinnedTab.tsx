import { Focusable, staticClasses } from '@decky/ui';
import { FC } from 'react';

import { useDeckyState } from './DeckyState';
import PluginPanel from './PluginPanel';

/** What is in a pinned plugin's own Quick Access tab. */
const PinnedTab: FC<{ name: string }> = ({ name }) => {
  const plugin = useDeckyState().plugins.find((p) => p.name === name);
  if (!plugin) return null;
  return (
    <Focusable>
      <div className={staticClasses.Title}>{plugin.titleView || plugin.name}</div>
      <PluginPanel plugin={plugin} onDisabled={() => {}} />
    </Focusable>
  );
};

export default PinnedTab;
