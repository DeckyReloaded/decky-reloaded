import { useState } from 'react';
import { useTranslation } from 'react-i18next';

import { Github } from '../../hooks/useGithub';
import { DisabledPlugin, InstallType, Plugin } from '../../plugin';
import { Release, SourceList, installKind, versionFromTag } from '../../sources/sources';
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
  const { t, i18n } = useTranslation();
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
  const version: StorePluginVersion | undefined = versions[selected];
  const kind = installKind(
    installedPlugin && (installedPlugin.version ?? ''),
    versions.map((v) => v.name),
    hubPending ? undefined : version?.name ?? '',
    update?.name,
  );
  const installType = otherAuthor ? InstallType.OVERWRITE : InstallType[kind];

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
        // Not the version that is installed: the window now says what it is, and the user decides
        const [newest, current] = [release.version.name, installedPlugin?.version ?? ''].map(versionFromTag);
        if (installType === InstallType.REINSTALL && current && newest !== current) return false;
      }
      const { plugin, version: found } = release;
      const target = installTarget(plugin, found, installedPlugin?.name);
      await requestPluginInstall(target.name, { ...found, source: plugin.source }, installType, target.versionName);
      return true;
    } catch (error) {
      console.error('Plugin install request failed', error);
      setBusy(false);
      if (error instanceof GithubRateLimitError) {
        const time = error.resetAt?.toLocaleTimeString(i18n.language, { hour: '2-digit', minute: '2-digit' }) ?? '?';
        const github = await DeckyBackend.call<[], Github>('drl/github').catch(() => null);
        const hint = github && !github.connected ? ` ${t('Github.limit_hint')}` : '';
        setFailure(t('PluginCard.plugin_release_rate_limited', { time }) + hint);
      } else {
        setFailure(t('PluginCard.plugin_release_failed'));
      }
      return false;
    }
  };

  return { versions, version, selected, setSelected, installedIndex, installType, source, busy, failure, install };
}
