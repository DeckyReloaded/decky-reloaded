import { DeckyState } from './components/DeckyState';
import { getSetting, setSetting } from './utils/settings';

/** The plugins that have a Quick Access tab of their own (docs/design/pinning.md). */
export class PinnedPluginsService {
  constructor(private deckyState: DeckyState) {}

  async init() {
    this.deckyState.setPinnedPlugins(await getSetting<string[]>('pinnedPlugins', []));
  }

  async update(pinned: string[]) {
    await setSetting('pinnedPlugins', pinned);
    this.deckyState.setPinnedPlugins(pinned);
  }
}
