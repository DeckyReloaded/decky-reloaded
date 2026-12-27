import { DialogButton, Focusable, Spinner, showModal } from '@decky/ui';
import { CSSProperties, FC } from 'react';
import { useTranslation } from 'react-i18next';

import { InstallType } from '../../plugin';
import { sourceLabel, versionFromTag } from '../../sources/sources';
import PluginDetails from './PluginDetails';
import PluginPicture from './PluginPicture';
import { StoreItem, useStoreInstall } from './useStoreInstall';

const oneLine: CSSProperties = { whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' };

const PluginRow: FC<StoreItem> = (item) => {
  const { storePlugin, repo, update } = item;
  const { versions, installType, source, busy, failure, install } = useStoreInstall(item);
  const { t } = useTranslation();

  const open = () => showModal(<PluginDetails {...item} />);
  // Nothing to install: the plugin is there in the newest version, or in one the list does not have
  const settled = installType === InstallType.REINSTALL || installType === InstallType.DOWNGRADE;
  const newest = update?.name ?? versions[0]?.name;
  const label = settled
    ? t('PluginCard.plugin_installed')
    : installType === InstallType.UPDATE && newest
      ? t('PluginListIndex.update_to', { name: versionFromTag(newest) })
      : installType === InstallType.OVERWRITE
        ? t('PluginCard.plugin_overwrite')
        : t('PluginCard.plugin_install');

  return (
    <Focusable
      className="deckyStoreCard"
      flow-children="row"
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: '12px',
        padding: '8px 12px',
        marginBottom: '6px',
        borderRadius: '2px',
        background: '#23262e',
      }}
    >
      <Focusable
        className="deckyStoreCardInfo"
        onActivate={open}
        onClick={open}
        onOKActionDescription={t('PluginCard.details')}
        style={{ display: 'flex', alignItems: 'center', gap: '16px', flex: 1, minWidth: 0 }}
      >
        <PluginPicture plugin={storePlugin} />
        <div style={{ minWidth: 0 }}>
          <div style={{ ...oneLine, display: 'flex', alignItems: 'baseline', gap: '10px' }}>
            <span className="deckyStoreCardTitle" style={{ ...oneLine, fontSize: '1.05em', fontWeight: 'bold' }}>
              {storePlugin.name}
            </span>
            <span style={{ ...oneLine, fontSize: '13px', color: '#a7abb3', flexShrink: 2 }}>
              <span className="deckyStoreCardAuthor">{storePlugin.author}</span>
              {' · '}
              <span className="deckyStoreCardSource">
                {sourceLabel(source.source)}
                {repo && ` · github.com/${repo}`}
              </span>
            </span>
          </div>
          {failure ? (
            <div role="alert" style={{ fontSize: '13px', color: '#ff6b6b' }}>
              {failure}
            </div>
          ) : (
            <div
              className="deckyStoreCardDescription"
              dir="auto"
              style={{
                fontSize: '13px',
                color: '#a7abb3',
                WebkitLineClamp: 2,
                WebkitBoxOrient: 'vertical',
                overflow: 'hidden',
                display: '-webkit-box',
              }}
            >
              {storePlugin.description || t('PluginCard.plugin_no_desc')}
            </div>
          )}
        </div>
      </Focusable>
      <div className="deckyStoreCardInstallContainer" style={{ flexShrink: 0 }}>
        <DialogButton
          disabled={busy}
          onClick={settled ? open : install}
          style={{
            width: '210px',
            minWidth: 0,
            padding: '10px 12px',
            opacity: settled ? 0.6 : 1,
          }}
        >
          {busy ? <Spinner width="20px" height="20px" /> : <span className="deckyStoreCardInstallText">{label}</span>}
        </DialogButton>
      </div>
    </Focusable>
  );
};

export default PluginRow;
