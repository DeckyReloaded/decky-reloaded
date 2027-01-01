import {
  DialogBody,
  DialogButton,
  DialogControlsSection,
  DropdownItem,
  Field,
  Focusable,
  GamepadButton,
  GamepadEvent,
  Menu,
  MenuItem,
  NavEntryPositionPreferences,
  showContextMenu,
  showModal,
} from '@decky/ui';
import { TFunction } from 'i18next';
import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaDownload, FaEllipsisH } from 'react-icons/fa';

import { confirmGoBack, getPreviousVersions } from '../../../../goBack';
import { DisabledPlugin, InstallType, Plugin, enablePlugin } from '../../../../plugin';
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
import { useMemory } from '../../../../utils/hooks/useMemory';
import { byOrder, droppedOnto, movedInOrder } from '../../../../utils/order';
import { MOST_PINNED } from '../../../../utils/pinned';
import { getPluginDisplayName } from '../../../../utils/pluginHelpers';
import { setSetting } from '../../../../utils/settings';
import { PanelError, useDeckyState } from '../../../DeckyState';
import PluginDisableModal from '../../../modals/PluginDisableModal';
import { originPlace } from '../../../modals/PluginFacts';
import PluginInfoModal from '../../../modals/PluginInfoModal';
import PluginListLabel, { PluginSourceInfo } from './PluginListLabel';
import { PluginState, usePluginStates } from './usePluginStates';

async function reinstallPlugin(pluginName: string, currentVersion: string | undefined, t: TFunction) {
  const say = (body: string) => DeckyPluginLoader.toaster.toast({ title: pluginName, body });
  const [loaded, origins, sources] = await Promise.all([loadSources(), getOrigins(), getUpdateSources()]);
  const origin = pluginOrigin(origins, pluginName);
  const { lists } = await listsFor(pluginName, origin, loaded.lists, sources);
  const source = updateSource(pluginName, origin, lists);
  if (source.state === 'unavailable') {
    return say(t('PluginSource.unavailable_short', { source: sourceLabel(source.source) }));
  }
  // one of that name by another author is another plugin
  const found = source.state === 'found' && !(source.moved && reposDiffer(source.repo, pluginRepo(source.plugin)));
  if (found) {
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
  // a source has the plugin, but not this version; or no source has it, as one installed from a file
  say(found ? t('PluginSource.version_gone', { version: currentVersion }) : t('PluginSource.none'));
}

const reloadPluginBackend = DeckyBackend.callable<[pluginName: string], void>('loader/reload_plugin');

interface PluginRowProps {
  plugin: Plugin | DisabledPlugin;
  disabled: boolean;
  frozen: boolean;
  hidden: boolean;
  isDeveloper: boolean;
  source: PluginSourceInfo | null;
  memory?: number;
  state?: PluginState;
  update?: StorePluginVersion;
  otherUpdate?: StorePluginVersion;
  panelError?: PanelError;
  previous?: string; // the version kept from before the last update
  moving: 'this' | 'other' | null;
  onMove?(): void; // not there while the list is sorted by name
  onDrop(): void;
}

function PluginRow(props: PluginRowProps) {
  const { t } = useTranslation();
  const {
    plugin,
    disabled,
    frozen,
    hidden,
    isDeveloper,
    update,
    otherUpdate,
    panelError,
    previous,
    moving,
    onMove,
    onDrop,
  } = props;
  const { name, version } = plugin;
  const { frozenPlugins, hiddenPlugins, pinnedPlugins, installedPlugins } = useDeckyState();
  const { frozenPluginsService, hiddenPluginsService, pinnedPluginsService } = DeckyPluginLoader;
  // without those that are gone, which would count toward the most
  const pinned = pinnedPlugins.filter((n) => installedPlugins.some((p) => p.name === n));

  const showCtxMenu = (e: MouseEvent | GamepadEvent) => {
    showContextMenu(
      <Menu label={name}>
        {onMove && <MenuItem onSelected={onMove}>{t('PluginListIndex.move')}</MenuItem>}
        <MenuItem onSelected={() => showModal(<PluginInfoModal name={name} panelError={panelError} />)}>
          {t('PluginFacts.information')}
        </MenuItem>
        {!disabled && (
          <MenuItem
            onSelected={async () => {
              DeckyPluginLoader.reloadAsked.add(name);
              // one that does not start again is only in the log: a later start must not say it was this one
              setTimeout(() => DeckyPluginLoader.reloadAsked.delete(name), 60000);
              try {
                await reloadPluginBackend(name);
              } catch (err) {
                DeckyPluginLoader.reloadAsked.delete(name);
                console.error(`Error Reloading Plugin Backend for ${getPluginDisplayName(name, version)}`, err);
              }
            }}
          >
            {t('PluginListIndex.reload')}
          </MenuItem>
        )}
        <MenuItem onSelected={() => reinstallPlugin(name, version, t)}>{t('PluginListIndex.reinstall')}</MenuItem>
        {previous && (
          <MenuItem onSelected={() => confirmGoBack(name, previous, version)}>
            {t('GoBack.menu', { version: previous })}
          </MenuItem>
        )}
        {pinned.includes(name) ? (
          <MenuItem onSelected={() => pinnedPluginsService.update(pinned.filter((n) => n !== name))}>
            {t('PluginListIndex.unpin')}
          </MenuItem>
        ) : (
          !disabled &&
          pinned.length < MOST_PINNED && (
            <MenuItem onSelected={() => pinnedPluginsService.update([...pinned, name])}>
              {t('PluginListIndex.pin')}
            </MenuItem>
          )
        )}
        {!disabled &&
          (hidden ? (
            <MenuItem onSelected={() => hiddenPluginsService.update(hiddenPlugins.filter((n) => n !== name))}>
              {t('PluginListIndex.show')}
            </MenuItem>
          ) : (
            <MenuItem onSelected={() => hiddenPluginsService.update([...hiddenPlugins, name])}>
              {t('PluginListIndex.hide')}
            </MenuItem>
          ))}
        {frozen ? (
          <MenuItem onSelected={() => frozenPluginsService.update(frozenPlugins.filter((n) => n !== name))}>
            {t('PluginListIndex.unfreeze')}
          </MenuItem>
        ) : (
          isDeveloper && (
            <MenuItem onSelected={() => frozenPluginsService.update([...frozenPlugins, name])}>
              {t('PluginListIndex.freeze')}
            </MenuItem>
          )
        )}
        {disabled ? (
          <MenuItem
            onSelected={() =>
              enablePlugin(name).catch((e) =>
                DeckyPluginLoader.toaster.toast({
                  title: t('PluginLoader.plugin_enable.error', { name }),
                  body: e instanceof Error ? e.message : `${e}`,
                }),
              )
            }
          >
            {t('PluginListIndex.enable')}
          </MenuItem>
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
      </Menu>,
      e.currentTarget ?? window,
    );
  };

  const offer = update ?? otherUpdate;
  return (
    <div
      style={{
        opacity: moving === 'other' ? 0.6 : 1,
        outline: moving === 'this' ? '2px solid #1a9fff' : undefined,
        borderRadius: '2px',
      }}
    >
      <Field
        focusable={false}
        childrenContainerWidth="min"
        label={
          <PluginListLabel
            name={name}
            version={version}
            disabled={disabled}
            frozen={frozen}
            hidden={hidden}
            source={props.source}
            memory={props.memory}
            state={props.state}
            panelError={panelError}
          />
        }
      >
        <Focusable
          navEntryPreferPosition={NavEntryPositionPreferences.MAINTAIN_X}
          style={{ display: 'flex', gap: '10px' }}
          // A row that is held is put down by the same button
          onSecondaryButton={moving ? onDrop : onMove}
          onSecondaryActionDescription={moving ? undefined : onMove && t('PluginListIndex.move')}
          onOKActionDescription={moving ? t('PluginListIndex.put_down') : undefined}
        >
          {offer && (
            <DialogButton
              style={{ height: '40px', width: 'auto', minWidth: '180px' }}
              onClick={moving ? onDrop : () => requestPluginInstall(name, offer, InstallType.UPDATE)}
            >
              {update ? t('PluginListIndex.update_to', { name: versionFromTag(update.name) }) : t('PluginSource.show')}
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
            onClick={moving ? onDrop : showCtxMenu}
          >
            <FaEllipsisH />
          </DialogButton>
        </Focusable>
      </Field>
    </div>
  );
}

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
    place: [from, next && (from ? t('PluginSource.updates_from', { source: next }) : next)].filter(Boolean).join(' · '),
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

/** Every plugin off, as when looking for the one that causes a problem, and on again. */
function AllOnOrOff({
  installed,
  disabled,
}: {
  installed: readonly { name: string }[];
  disabled: readonly DisabledPlugin[];
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const off = disabled.map((p) => p.name);
  const on = installed.map((p) => p.name).filter((name) => !off.includes(name));
  const enableAll = async () => {
    setBusy(true);
    for (const name of off) {
      await enablePlugin(name).catch((e) =>
        DeckyPluginLoader.toaster.toast({
          title: t('PluginLoader.plugin_enable.error', { name }),
          body: e instanceof Error ? e.message : `${e}`,
        }),
      );
    }
    setBusy(false);
  };
  return (
    <Field label={t('PluginListIndex.all.label')}>
      <Focusable style={{ display: 'flex', gap: '8px' }}>
        <DialogButton
          style={{ width: 'auto' }}
          disabled={busy || on.length === 0}
          onClick={() =>
            showModal(
              <PluginDisableModal
                names={on}
                title={t('PluginListIndex.all.off_title', { count: on.length })}
                buttonText={t('PluginListIndex.all.off')}
                description={t('PluginListIndex.all.off_desc')}
              />,
            )
          }
        >
          {t('PluginListIndex.all.off')}
        </DialogButton>
        <DialogButton style={{ width: 'auto' }} disabled={busy || off.length === 0} onClick={enableAll}>
          {t('PluginListIndex.all.on')}
        </DialogButton>
      </Focusable>
    </Field>
  );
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
    setSortPlugins,
  } = useDeckyState();
  const { t } = useTranslation();
  const pluginStates = usePluginStates();
  const memory = useMemory();

  useEffect(() => {
    DeckyPluginLoader.checkPluginUpdates();
  }, [installedPlugins, frozenPlugins]);

  // the versions kept from before the last updates; an install or going back changes the plugins
  const [previous, setPrevious] = useState<Record<string, string>>({});
  useEffect(() => {
    getPreviousVersions()
      .then((kept) => setPrevious(kept ?? {}))
      .catch((e) => console.warn('Could not read the kept versions', e));
  }, [installedPlugins]);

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

  // The plugin that is held, and the order as it would be when it is put down
  const [moving, setMoving] = useState<{ name: string; order: string[] } | null>(null);
  const order = useMemo(
    () =>
      [...installedPlugins]
        .sort((a, b) =>
          sortPlugins
            ? a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
            : byOrder(pluginOrder, a.name, b.name),
        )
        .map((plugin) => plugin.name),
    [installedPlugins, pluginOrder, sortPlugins],
  );
  // One that was installed or removed meanwhile ends the moving
  useEffect(() => setMoving(null), [installedPlugins]);

  // `onto`: by touch, the row that was tapped, whose place the held plugin takes
  const drop = (onto: string) => {
    if (!moving) return;
    const order = droppedOnto(moving.order, moving.name, onto);
    setMoving(null);
    setPluginOrder(order);
    setSetting('pluginOrder', order);
  };

  const onButtonDown = (e: GamepadEvent) => {
    const { button } = e.detail;
    if (!moving || (button !== GamepadButton.DIR_UP && button !== GamepadButton.DIR_DOWN)) return;
    const next = movedInOrder(moving.order, moving.name, button === GamepadButton.DIR_UP ? -1 : 1);
    // The focus moves on by itself and lands on the held plugin, as the rows are drawn by their place. At the ends it stays.
    if (next) setMoving({ ...moving, order: next });
    else e.stopPropagation();
  };

  if (installedPlugins.length === 0) {
    return (
      <div>
        <p>{t('PluginListIndex.no_plugin')}</p>
      </div>
    );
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
            insetInlineEnd: '2.8vw',
            width: 'auto',
            display: 'flex',
            alignItems: 'center',
          }}
        >
          {t('PluginListIndex.update_all', { count: updates.size })}
          <FaDownload style={{ paddingInlineStart: '1rem' }} />
        </DialogButton>
      )}
      <DialogControlsSection style={{ marginTop: 0 }}>
        <DropdownItem
          label={t('PluginListIndex.order.label')}
          rgOptions={[
            { data: false, label: t('PluginListIndex.order.own') },
            { data: true, label: t('PluginListIndex.order.name') },
          ]}
          selectedOption={sortPlugins}
          onChange={({ data }) => {
            setMoving(null);
            setSortPlugins(data);
            setSetting('sortPlugins', data);
          }}
        />
        <AllOnOrOff installed={installedPlugins} disabled={disabledPlugins} />
        <Focusable
          style={{ display: 'flex', flexDirection: 'column', gap: '6px', marginTop: '16px' }}
          onButtonDown={onButtonDown}
          onCancelButton={moving ? () => setMoving(null) : undefined}
          onCancelActionDescription={moving ? t('PluginListIndex.put_back') : undefined}
        >
          {(moving?.order ?? order).map((name, place) => {
            const plugin = installedPlugins.find((p) => p.name === name);
            if (!plugin) return null;
            const frozen = frozenPlugins.includes(name);
            const otherUpdate = frozen ? undefined : otherUpdates?.get(name);
            return (
              <PluginRow
                key={place}
                plugin={plugin}
                disabled={disabledPlugins.some((p) => p.name === name)}
                frozen={frozen}
                hidden={hiddenPlugins.includes(name)}
                isDeveloper={isDeveloper}
                source={sources && sourceInfo(name, sources, updates?.get(name), otherUpdate, t)}
                memory={memory?.plugins[name]}
                state={pluginStates[name]}
                update={updates?.get(name)}
                otherUpdate={otherUpdate}
                panelError={panelErrors.get(name)}
                previous={previous[name]}
                moving={moving && (moving.name === name ? 'this' : 'other')}
                onMove={sortPlugins ? undefined : () => setMoving({ name, order })}
                onDrop={() => drop(name)}
              />
            );
          })}
        </Focusable>
      </DialogControlsSection>
    </DialogBody>
  );
}
