import {
  DialogBody,
  DialogButton,
  DialogControlsSection,
  Focusable,
  GamepadEvent,
  Menu,
  MenuItem,
  NavEntryPositionPreferences,
  ReorderableEntry,
  ReorderableList,
  showContextMenu,
  showModal,
} from '@decky/ui';
import { TFunction } from 'i18next';
import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaDownload, FaEllipsisH, FaRecycle } from 'react-icons/fa';

import { InstallType, enablePlugin } from '../../../../plugin';
import {
  pluginOrigin,
  pluginRepo,
  reposDiffer,
  sourceLabel,
  updateSource,
  versionFromTag,
} from '../../../../sources/sources';
import {
  OtherUpdateMapping,
  SourceLoadResult,
  StorePluginVersion,
  findRelease,
  getOrigins,
  getUpdateSources,
  listsFor,
  loadSources,
  requestMultiplePluginInstalls,
  requestPluginInstall,
} from '../../../../store';
import { useSetting } from '../../../../utils/hooks/useSetting';
import { getPluginDisplayName } from '../../../../utils/pluginHelpers';
import { PanelError, useDeckyState } from '../../../DeckyState';
import { originPlace } from '../../../modals/PluginFacts';
import PluginInfoModal from '../../../modals/PluginInfoModal';
import PluginListLabel, { PluginSourceInfo } from './PluginListLabel';
import { usePluginStates } from './usePluginStates';

async function reinstallPlugin(pluginName: string, currentVersion: string | undefined, t: TFunction) {
  const say = (body: string) => DeckyPluginLoader.toaster.toast({ title: pluginName, body });
  const [loaded, origins, sources] = await Promise.all([loadSources(), getOrigins(), getUpdateSources()]);
  const origin = pluginOrigin(origins, pluginName);
  const { lists } = await listsFor(pluginName, origin, loaded.lists, sources);
  const source = updateSource(pluginName, origin, lists);
  if (source.state === 'unavailable') {
    return say(t('PluginSource.unavailable_short', { source: sourceLabel(source.source) }));
  }
  if (source.state === 'found' && (!source.moved || !reposDiffer(source.repo, pluginRepo(source.plugin)))) {
    let { plugin } = source;
    let versions = plugin.versions;
    if (source.plugin.hub) {
      try {
        const release = await findRelease(plugin, lists, pluginName);
        if (!release) return say(t('PluginCard.plugin_release_failed'));
        plugin = release.plugin;
        versions = plugin.hub ? [release.version] : plugin.versions;
      } catch (error) {
        console.error(`Could not look up the release of ${pluginName}`, error);
        return say(t('PluginCard.plugin_release_failed'));
      }
    }
    const current = versions.find((version) => versionFromTag(version.name) == currentVersion);
    if (current) {
      return requestPluginInstall(pluginName, { ...current, source: plugin.source }, InstallType.REINSTALL);
    }
  }
  say(t('PluginSource.version_gone', { version: currentVersion }));
}

type PluginTableData = PluginData & {
  name: string;
  disabled: boolean;
  frozen: boolean;
  onFreeze(): void;
  onUnfreeze(): void;
  hidden: boolean;
  onHide(): void;
  onShow(): void;
  isDeveloper: boolean;
  otherUpdate?: StorePluginVersion;
  panelError?: PanelError;
};

const reloadPluginBackend = DeckyBackend.callable<[pluginName: string], void>('loader/reload_plugin');

function PluginInteractables(props: { entry: ReorderableEntry<PluginTableData> }) {
  const { t } = useTranslation();

  // nothing to display without this data...
  if (!props.entry.data) {
    return null;
  }

  const {
    name,
    update,
    otherUpdate,
    panelError,
    version,
    onHide,
    onShow,
    hidden,
    onFreeze,
    onUnfreeze,
    frozen,
    isDeveloper,
    disabled,
  } = props.entry.data;

  const showCtxMenu = (e: MouseEvent | GamepadEvent) => {
    showContextMenu(
      <Menu label={t('PluginListIndex.plugin_actions')}>
        {!disabled && (
          <MenuItem
            onSelected={async () => {
              try {
                await reloadPluginBackend(name);
              } catch (err) {
                console.error(`Error Reloading Plugin Backend for ${getPluginDisplayName(name, version)}`, err);
              }
            }}
          >
            {t('PluginListIndex.reload')}
          </MenuItem>
        )}
        <MenuItem onSelected={() => showModal(<PluginInfoModal name={name} panelError={panelError} />)}>
          {t('PluginFacts.information')}
        </MenuItem>
        <MenuItem
          onSelected={() =>
            DeckyPluginLoader.uninstallPlugin(
              name,
              t('PluginLoader.plugin_uninstall.title', { name }),
              t('PluginLoader.plugin_uninstall.button'),
              t('PluginLoader.plugin_uninstall.desc', { name }),
            )
          }
        >
          {t('PluginListIndex.uninstall')}
        </MenuItem>
        {disabled ? (
          <MenuItem onSelected={() => enablePlugin(name)}>{t('PluginListIndex.enable')}</MenuItem>
        ) : (
          <MenuItem
            onSelected={() =>
              DeckyPluginLoader.disablePlugin(
                name,
                t('PluginLoader.plugin_disable.title', { name }),
                t('PluginLoader.plugin_disable.button'),
                t('PluginLoader.plugin_disable.desc', { name }),
              )
            }
          >
            {t('PluginListIndex.disable')}
          </MenuItem>
        )}
        {!disabled &&
          (hidden ? (
            <MenuItem onSelected={onShow}>{t('PluginListIndex.show')}</MenuItem>
          ) : (
            <MenuItem onSelected={onHide}>{t('PluginListIndex.hide')}</MenuItem>
          ))}
        {frozen ? (
          <MenuItem onSelected={onUnfreeze}>{t('PluginListIndex.unfreeze')}</MenuItem>
        ) : (
          isDeveloper && <MenuItem onSelected={onFreeze}>{t('PluginListIndex.freeze')}</MenuItem>
        )}
      </Menu>,
      e.currentTarget ?? window,
    );
  };

  return (
    <Focusable navEntryPreferPosition={NavEntryPositionPreferences.MAINTAIN_X} style={{ display: 'flex' }}>
      {update ? (
        <DialogButton
          style={{ height: '40px', minWidth: '60px', marginRight: '10px' }}
          onClick={() => requestPluginInstall(name, update, InstallType.UPDATE)}
          onOKButton={() => requestPluginInstall(name, update, InstallType.UPDATE)}
        >
          <div style={{ display: 'flex', minWidth: '180px', justifyContent: 'space-between', alignItems: 'center' }}>
            {t('PluginListIndex.update_to', { name: update.name })}
            <FaDownload style={{ paddingLeft: '1rem' }} />
          </div>
        </DialogButton>
      ) : otherUpdate ? (
        <DialogButton
          style={{ height: '40px', minWidth: '60px', marginRight: '10px' }}
          onClick={() => requestPluginInstall(name, otherUpdate, InstallType.UPDATE)}
          onOKButton={() => requestPluginInstall(name, otherUpdate, InstallType.UPDATE)}
        >
          <div style={{ minWidth: '180px' }}>{t('PluginSource.show')}</div>
        </DialogButton>
      ) : (
        <DialogButton
          style={{ height: '40px', minWidth: '60px', marginRight: '10px' }}
          onClick={() => reinstallPlugin(name, version, t)}
          onOKButton={() => reinstallPlugin(name, version, t)}
        >
          <div style={{ display: 'flex', minWidth: '180px', justifyContent: 'space-between', alignItems: 'center' }}>
            {t('PluginListIndex.reinstall')}
            <FaRecycle style={{ paddingLeft: '1rem' }} />
          </div>
        </DialogButton>
      )}
      <DialogButton
        style={{
          height: '40px',
          width: '40px',
          padding: '10px 12px',
          minWidth: '40px',
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'center',
        }}
        onClick={showCtxMenu}
        onOKButton={showCtxMenu}
      >
        <FaEllipsisH />
      </DialogButton>
    </Focusable>
  );
}

type PluginData = {
  update?: StorePluginVersion;
  version?: string;
};

interface PluginSources {
  lists: Map<string, SourceLoadResult['lists']>; // by plugin
  origins: unknown;
}

// What the list says about where a plugin comes from and where its updates do
function sourceInfo(
  name: string,
  { lists, origins }: PluginSources,
  update: StorePluginVersion | undefined,
  other: ReturnType<OtherUpdateMapping['get']>,
  t: TFunction,
): PluginSourceInfo {
  const origin = pluginOrigin(origins, name);
  const updates = updateSource(name, origin, lists.get(name) ?? []);
  const from = origin && (originPlace(origin) ?? t('PluginSource.zip'));
  // The newest version can be in another list than the plugin's own
  const nextSource = (other ?? update)?.source ?? (updates.state === 'found' && updates.plugin.source);
  const next = nextSource && nextSource !== origin?.source ? sourceLabel(nextSource) : null;
  return {
    place: [
      from && t('PluginCard.plugin_source', { source: from }),
      next && t(from ? 'PluginSource.updates_from' : 'PluginSource.updates_only', { source: next }),
    ]
      .filter(Boolean)
      .join(' · '),
    unavailable:
      updates.state === 'unavailable' && !update
        ? t('PluginSource.unavailable', { source: sourceLabel(updates.source) })
        : undefined,
    other:
      other &&
      (other.author
        ? t('PluginSource.other_author', { version: other.name, author: other.author })
        : t('PluginSource.other_source', { version: other.name, source: sourceLabel(other.source ?? '') })),
  };
}

export default function PluginList({ isDeveloper }: { isDeveloper: boolean }) {
  const {
    installedPlugins,
    disabledPlugins,
    updates,
    otherUpdates,
    panelErrors,
    pluginOrder,
    setPluginOrder,
    frozenPlugins,
    hiddenPlugins,
    sortPlugins,
  } = useDeckyState();
  const [_, setPluginOrderSetting] = useSetting<string[]>(
    'pluginOrder',
    installedPlugins.map((plugin) => plugin.name),
  );
  const { t } = useTranslation();
  const pluginStates = usePluginStates();

  useEffect(() => {
    DeckyPluginLoader.checkPluginUpdates();
  }, [installedPlugins, frozenPlugins]);

  const [sources, setSources] = useState<PluginSources | null>(null);
  useEffect(() => {
    Promise.all([loadSources(), getOrigins(), getUpdateSources()])
      .then(async ([{ lists }, origins, sources]) => {
        const own = installedPlugins.map(async ({ name }) => {
          const { lists: all } = await listsFor(name, pluginOrigin(origins, name), lists, sources);
          return [name, all] as const;
        });
        setSources({ lists: new Map(await Promise.all(own)), origins });
      })
      .catch((error) => console.error('Failed to load plugin sources', error));
  }, [installedPlugins]);

  const [pluginEntries, setPluginEntries] = useState<ReorderableEntry<PluginTableData>[]>([]);
  const hiddenPluginsService = DeckyPluginLoader.hiddenPluginsService;
  const frozenPluginsService = DeckyPluginLoader.frozenPluginsService;

  const sortedPlugins = useMemo(() => {
    return sortPlugins
      ? [...installedPlugins].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }))
      : installedPlugins;
  }, [installedPlugins, sortPlugins]);

  useEffect(() => {
    setPluginEntries(
      installedPlugins.map(({ name, version }) => {
        const frozen = frozenPlugins.includes(name);
        const hidden = hiddenPlugins.includes(name);
        const otherUpdate = frozen ? undefined : otherUpdates?.get(name);

        return {
          label: (
            <PluginListLabel
              name={name}
              frozen={frozen}
              hidden={hidden}
              version={version}
              disabled={disabledPlugins.find((p) => p.name == name) !== undefined}
              source={sources && sourceInfo(name, sources, updates?.get(name), otherUpdate, t)}
              state={pluginStates[name]}
              panelError={panelErrors.get(name)}
            />
          ),
          position: sortPlugins ? sortedPlugins.findIndex((p) => p.name === name) : pluginOrder.indexOf(name),
          data: {
            name,
            disabled: disabledPlugins.some((disabledPlugin) => disabledPlugin.name === name),
            frozen,
            hidden,
            isDeveloper,
            version,
            update: updates?.get(name),
            otherUpdate,
            panelError: panelErrors.get(name),
            onFreeze: () => frozenPluginsService.update([...frozenPlugins, name]),
            onUnfreeze: () => frozenPluginsService.update(frozenPlugins.filter((pluginName) => name !== pluginName)),
            onHide: () => hiddenPluginsService.update([...hiddenPlugins, name]),
            onShow: () => hiddenPluginsService.update(hiddenPlugins.filter((pluginName) => name !== pluginName)),
          },
        };
      }),
    );
  }, [
    installedPlugins,
    updates,
    otherUpdates,
    panelErrors,
    hiddenPlugins,
    disabledPlugins,
    sortPlugins,
    sortedPlugins,
    sources,
    pluginStates,
  ]);

  if (installedPlugins.length === 0) {
    return (
      <div>
        <p>{t('PluginListIndex.no_plugin')}</p>
      </div>
    );
  }

  function onSave(entries: ReorderableEntry<PluginTableData>[]) {
    if (sortPlugins) {
      return;
    }
    const newOrder = entries.map((entry) => entry.data!.name);
    console.log(newOrder);
    setPluginOrder(newOrder);
    setPluginOrderSetting(newOrder);
  }

  return (
    <DialogBody>
      {updates && updates.size > 0 && (
        <DialogButton
          onClick={() =>
            requestMultiplePluginInstalls(
              [...updates.entries()].map(([plugin, selectedVer]) => ({
                installType: InstallType.UPDATE,
                plugin,
                selectedVer,
              })),
            )
          }
          style={{
            position: 'absolute',
            top: '57px',
            right: '2.8vw',
            width: 'auto',
            display: 'flex',
            alignItems: 'center',
          }}
        >
          {t('PluginListIndex.update_all', { count: updates.size })}
          <FaDownload style={{ paddingLeft: '1rem' }} />
        </DialogButton>
      )}
      <DialogControlsSection style={{ marginTop: 0 }}>
        <ReorderableList<PluginTableData>
          entries={pluginEntries}
          onSave={onSave}
          interactables={PluginInteractables}
          disableReordering={sortPlugins}
        />
      </DialogControlsSection>
    </DialogBody>
  );
}
