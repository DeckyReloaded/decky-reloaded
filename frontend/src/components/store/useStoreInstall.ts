import { useState } from 'react';
import { useTranslation } from 'react-i18next';

import { DisabledPlugin, InstallType, Plugin } from '../../plugin';
import { Release, SourceList, versionFromTag } from '../../sources/sources';
import {
  GithubRateLimitError,
  SourcePlugin,
  StorePluginVersion,
  findRelease,
  installTarget,
  requestPluginInstall,
} from '../../store';

export interface StoreItem {
  storePlugin: SourcePlugin;
  installedPlugin: Plugin | DisabledPlugin | undefined;
  lists: SourceList[];
  repo?: string; // shown when another entry has the same name
  otherAuthor: boolean; // another plugin than the installed one, under the same name
  update?: StorePluginVersion; // for the installed plugin
}

/** Installing a plugin from the store: which versions there are, what installing the chosen one means, and doing it. */
export function useStoreInstall({ storePlugin, installedPlugin, lists, otherAuthor, update }: StoreItem) {
  const { t } = useTranslation();
  const [selected, setSelected] = useState(0);
  // DeckyHub entries have no versions until the newest release is looked up on install.
  const [resolved, setResolved] = useState<Release | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const versions = resolved ? [resolved.version] : storePlugin.versions;
  const source = resolved?.plugin ?? storePlugin;
  const hubPending = !!storePlugin.hub && !resolved;
  const installedIndex = versions.findIndex(
    (version) => !otherAuthor && versionFromTag(version.name) === installedPlugin?.version,
  );
  const installType = otherAuthor
    ? InstallType.OVERWRITE
    : !installedPlugin
      ? InstallType.INSTALL
      : hubPending
        ? update
          ? InstallType.UPDATE
          : InstallType.REINSTALL
        : // This assumes index in options is inverse to update order (i.e. newer updates are first)
          selected < installedIndex
          ? InstallType.UPDATE
          : selected === installedIndex
            ? InstallType.REINSTALL
            : InstallType.DOWNGRADE;
  const version: StorePluginVersion | undefined = versions[selected];

  // `true`: the install window is open
  const install = async (): Promise<boolean> => {
    setFailure(null);
    try {
      let release: Release | null = version && { plugin: source, version };
      if (!release) {
        setBusy(true);
        release = await findRelease(storePlugin, lists, installedPlugin?.name);
        setBusy(false);
        if (!release) throw new Error(`No release found for ${storePlugin.name}`);
        setResolved(release);
      }
      const { plugin, version: found } = release;
      const target = installTarget(plugin, found, installedPlugin?.name);
      await requestPluginInstall(target.name, { ...found, source: plugin.source }, installType, target.versionName);
      return true;
    } catch (error) {
      console.error('Plugin install request failed', error);
      setBusy(false);
      setFailure(
        error instanceof GithubRateLimitError
          ? t('PluginCard.plugin_release_rate_limited', {
              time: error.resetAt?.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) ?? '?',
            })
          : t('PluginCard.plugin_release_failed'),
      );
      return false;
    }
  };

  return { versions, version, selected, setSelected, installedIndex, installType, source, busy, failure, install };
}
