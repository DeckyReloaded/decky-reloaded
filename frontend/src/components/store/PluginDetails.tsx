import {
  DialogBody,
  DialogButton,
  DialogHeader,
  Dropdown,
  Field,
  Focusable,
  ModalRoot,
  Navigation,
  SingleDropdownOption,
  Spinner,
} from '@decky/ui';
import { CSSProperties, FC } from 'react';
import { useTranslation } from 'react-i18next';
import { FaCheck } from 'react-icons/fa';

import { InstallType } from '../../plugin';
import { pluginRepo, sourceLabel, versionFromTag } from '../../sources/sources';
import ExternalLink from '../ExternalLink';
import { StoreItem, useStoreInstall } from './useStoreInstall';

const labels: Partial<Record<InstallType, string>> = {
  [InstallType.INSTALL]: 'PluginCard.plugin_install',
  [InstallType.REINSTALL]: 'PluginCard.plugin_reinstall',
  [InstallType.UPDATE]: 'PluginCard.plugin_update',
  [InstallType.DOWNGRADE]: 'PluginCard.plugin_downgrade',
  [InstallType.OVERWRITE]: 'PluginCard.plugin_overwrite',
};

const value: CSSProperties = { textAlign: 'right', overflowWrap: 'anywhere' };

// Everything a list says about a plugin, and the choice of a version.
const PluginDetails: FC<StoreItem & { closeModal?(): void }> = ({ closeModal, ...item }) => {
  const { storePlugin, installedPlugin } = item;
  const { versions, version, selected, setSelected, installedIndex, installType, source, busy, failure, install } =
    useStoreInstall(item);
  const { t } = useTranslation();
  const repo = pluginRepo(source);
  const newest = version?.name ?? item.update?.name;

  const facts: [string, string | undefined][] = [
    [t('PluginDetails.author'), storePlugin.author],
    [t('PluginDetails.source'), sourceLabel(source.source)],
    [t('PluginDetails.installed'), installedPlugin?.version],
    [t('PluginDetails.tags'), storePlugin.tags.join(', ')],
  ];

  return (
    <ModalRoot closeModal={closeModal}>
      <DialogHeader>{storePlugin.name}</DialogHeader>
      <DialogBody>
        <Field
          focusable
          childrenLayout="below"
          description={
            <span dir="auto" style={{ display: 'block', fontSize: '1rem', color: '#dcdedf' }}>
              {storePlugin.description || t('PluginCard.plugin_no_desc')}
            </span>
          }
        />
        {storePlugin.root && (
          <div style={{ color: '#fee75c', fontSize: '0.8rem', padding: '8px 0' }}>
            {t('PluginCard.plugin_full_access')} {/* the D-pad does not stop at a plain link */}
            <Focusable
              style={{ display: 'inline-block' }}
              onActivate={() => {}} // a tap is the link's own
              onOKButton={() => Navigation.NavigateToExternalWeb('https://deckbrew.xyz/root')}
            >
              <ExternalLink href="https://deckbrew.xyz/root" target="_blank" style={{ color: '#fee75c' }}>
                deckbrew.xyz/root
              </ExternalLink>
            </Focusable>
          </div>
        )}
        {failure && (
          <div role="alert" style={{ color: '#ff6b6b', padding: '8px 0' }}>
            {failure}
          </div>
        )}
        <Focusable flow-children="row" style={{ display: 'flex', gap: '10px', margin: '12px 0' }}>
          <DialogButton
            style={{ flex: 2 }}
            disabled={busy}
            onClick={async () => {
              if (await install()) closeModal?.();
            }}
          >
            {busy ? (
              <Spinner width="20px" height="20px" />
            ) : installType === InstallType.UPDATE && newest ? (
              t('PluginListIndex.update_to', { name: versionFromTag(newest) })
            ) : (
              t(labels[installType]!)
            )}
          </DialogButton>
          {versions.length > 0 && (
            <div className="deckyStoreCardVersionContainer" style={{ flex: 1 }}>
              <Dropdown
                rgOptions={
                  versions.map(({ name }, index) => ({
                    data: index,
                    label: (
                      <div style={{ display: 'flex', alignItems: 'center', gap: '5px' }}>
                        {name}
                        {installedIndex === index && <FaCheck />}
                      </div>
                    ),
                  })) as SingleDropdownOption[]
                }
                menuLabel={t('PluginCard.plugin_version_label')}
                selectedOption={selected}
                onChange={({ data }) => setSelected(data)}
              />
            </div>
          )}
          <DialogButton style={{ flex: 1 }} onClick={closeModal}>
            {t('PluginFacts.close')}
          </DialogButton>
        </Focusable>
        {facts.map(
          ([label, text]) =>
            text && (
              <Field key={label} label={label} focusable>
                <div style={value}>{text}</div>
              </Field>
            ),
        )}
        {repo && (
          <Field label={t('PluginDetails.repo')} focusable>
            <div style={value}>github.com/{repo}</div>
          </Field>
        )}
        {(storePlugin.ai || (version && !version.hash)) && (
          <div style={{ fontSize: '0.8rem', color: '#a7abb3', padding: '8px 0' }}>
            {[
              storePlugin.ai && t(`PluginCard.plugin_ai.${storePlugin.ai}`),
              version && !version.hash && t('PluginCard.plugin_no_checksum'),
            ]
              .filter(Boolean)
              .join(' · ')}
          </div>
        )}
      </DialogBody>
    </ModalRoot>
  );
};

export default PluginDetails;
