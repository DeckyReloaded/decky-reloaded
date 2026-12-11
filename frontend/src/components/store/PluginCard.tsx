import {
  DialogButton,
  Dropdown,
  Focusable,
  NavEntryPositionPreferences,
  PanelSectionRow,
  SingleDropdownOption,
  SuspensefulImage,
} from '@decky/ui';
import { CSSProperties, FC, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaArrowDown, FaArrowUp, FaCheck, FaDownload, FaRecycle } from 'react-icons/fa';

import logo from '../../../assets/plugin_store.png';
import { DisabledPlugin, InstallType, Plugin } from '../../plugin';
import { Release, SourceList, sourceLabel, versionFromTag } from '../../sources/sources';
import {
  GithubRateLimitError,
  SourcePlugin,
  StorePluginVersion,
  findRelease,
  installTarget,
  requestPluginInstall,
} from '../../store';
import { useDeckyState } from '../DeckyState';
import ExternalLink from '../ExternalLink';

interface PluginCardProps {
  storePlugin: SourcePlugin;
  installedPlugin: Plugin | DisabledPlugin | undefined;
  lists: SourceList[];
  repo?: string; // shown when another entry has the same name
  otherAuthor: boolean; // another plugin than the installed one, under the same name
}

const PluginCard: FC<PluginCardProps> = ({ storePlugin, lists, repo, installedPlugin, otherAuthor }) => {
  const [selectedOption, setSelectedOption] = useState<number>(0);
  // DeckyHub entries have no versions until the newest release is looked up on install.
  const [resolved, setResolved] = useState<Release | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const { updates } = useDeckyState();
  const versions = resolved ? [resolved.version] : storePlugin.versions;
  const source = resolved?.plugin ?? storePlugin;
  const hubPending = !!storePlugin.hub && !resolved;
  const installedVersionIndex = versions.findIndex(
    (version) => !otherAuthor && versionFromTag(version.name) === installedPlugin?.version,
  );
  const installType = otherAuthor
    ? InstallType.OVERWRITE
    : hubPending
      ? installedPlugin
        ? updates?.has(installedPlugin.name)
          ? InstallType.UPDATE
          : InstallType.REINSTALL
        : InstallType.INSTALL
      : // This assumes index in options is inverse to update order (i.e. newer updates are first)
        installedPlugin && selectedOption < installedVersionIndex
        ? InstallType.UPDATE
        : installedPlugin && selectedOption === installedVersionIndex
          ? InstallType.REINSTALL
          : installedPlugin && selectedOption > installedVersionIndex
            ? InstallType.DOWNGRADE
            : installedPlugin // can happen if installed version is not in store
              ? InstallType.OVERWRITE
              : InstallType.INSTALL;

  const root = storePlugin.root;
  const selectedVersion: StorePluginVersion | undefined = versions[selectedOption];

  const { t } = useTranslation();

  const install = async () => {
    setFailure(null);
    try {
      let release: Release | null = selectedVersion && { plugin: source, version: selectedVersion };
      if (!release) {
        setBusy(true);
        release = await findRelease(storePlugin, lists, installedPlugin?.name);
        setBusy(false);
        if (!release) throw new Error(`No release found for ${storePlugin.name}`);
        setResolved(release);
      }
      const { plugin, version } = release;
      const target = installTarget(plugin, version, installedPlugin?.name);
      await requestPluginInstall(target.name, { ...version, source: plugin.source }, installType, target.versionName);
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
    }
  };

  return (
    <div
      className="deckyStoreCard"
      style={{
        marginLeft: '20px',
        marginRight: '20px',
        marginBottom: '20px',
        display: 'flex',
      }}
    >
      <div
        className="deckyStoreCardImageContainer"
        style={{
          width: '320px',
          height: '200px',
          position: 'relative',
        }}
      >
        <SuspensefulImage
          className="deckyStoreCardImage"
          suspenseHeight="200px"
          suspenseWidth="320px"
          style={{
            width: '320px',
            height: '200px',
            objectFit: 'cover',
          }}
          src={storePlugin.image_url || logo}
        />
      </div>
      <div
        className="deckyStoreCardInfo"
        style={{
          width: 'calc(100% - 320px)', // The calc is here so that the info section doesn't expand into the image
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'space-between',
          marginLeft: '1em',
          gap: '10px',
        }}
      >
        <div style={{ display: 'flex', flexDirection: 'column', height: '100%' }}>
          <span
            className="deckyStoreCardTitle"
            style={{
              fontSize: '1.25em',
              fontWeight: 'bold',
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              width: '90%',
            }}
          >
            {storePlugin.name}
          </span>
          <span
            className="deckyStoreCardAuthor"
            style={{
              marginRight: 'auto',
              fontSize: '1em',
            }}
          >
            {storePlugin.author}
          </span>
          <span className="deckyStoreCardSource" style={{ fontSize: '13px', color: '#969696' }}>
            {t('PluginCard.plugin_source', { source: sourceLabel(source.source) })}
            {repo && ` · github.com/${repo}`}
            {storePlugin.ai && ` · ${t(`PluginCard.plugin_ai.${storePlugin.ai}`)}`}
            {selectedVersion && !selectedVersion.hash && ` · ${t('PluginCard.plugin_no_checksum')}`}
          </span>
          {failure && (
            <span role="alert" style={{ fontSize: '13px', color: '#ff6b6b' }}>
              {failure}
            </span>
          )}
          <span
            className="deckyStoreCardDescription"
            style={{
              fontSize: '13px',
              color: '#969696',
              WebkitLineClamp: root ? '2' : '3',
              WebkitBoxOrient: 'vertical',
              overflow: 'hidden',
              display: '-webkit-box',
            }}
          >
            {storePlugin.description ? (
              storePlugin.description
            ) : (
              <span>
                <i style={{ color: '#666' }}>{t('PluginCard.plugin_no_desc')}</i>
              </span>
            )}
          </span>
          {root && (
            <div
              className="deckyStoreCardDescription deckyStoreCardDescriptionRoot"
              style={{
                fontSize: '13px',
                color: '#fee75c',
                marginTop: 'auto',
              }}
            >
              <i>{t('PluginCard.plugin_full_access')}</i>{' '}
              <ExternalLink
                className="deckyStoreCardDescriptionRootLink"
                href="https://deckbrew.xyz/root"
                target="_blank"
                style={{
                  color: '#fee75c',
                  textDecoration: 'none',
                }}
              >
                deckbrew.xyz/root
              </ExternalLink>
            </div>
          )}
        </div>
        <div className="deckyStoreCardButtonRow">
          <PanelSectionRow>
            <Focusable
              style={{ display: 'flex', gap: '5px', padding: 0 }}
              navEntryPreferPosition={NavEntryPositionPreferences.MAINTAIN_X}
            >
              <div
                className="deckyStoreCardInstallContainer"
                style={
                  {
                    paddingTop: '0px',
                    paddingBottom: '0px',
                    flexGrow: 1,
                    '--field-negative-horizontal-margin': 0,
                  } as CSSProperties
                }
              >
                <DialogButton disabled={busy} onClick={install}>
                  <span
                    className="deckyStoreCardInstallText"
                    style={{ display: 'flex', justifyContent: 'center', alignItems: 'center', gap: '5px' }}
                  >
                    {installType === InstallType.UPDATE ? (
                      <>
                        <FaArrowUp /> {t('PluginCard.plugin_update')}
                      </>
                    ) : installType === InstallType.REINSTALL ? (
                      <>
                        <FaRecycle /> {t('PluginCard.plugin_reinstall')}
                      </>
                    ) : installType === InstallType.DOWNGRADE ? (
                      <>
                        <FaArrowDown /> {t('PluginCard.plugin_downgrade')}
                      </>
                    ) : installType === InstallType.OVERWRITE ? (
                      <>
                        <FaDownload /> {t('PluginCard.plugin_overwrite')}
                      </>
                    ) : (
                      // installType === InstallType.INSTALL (also fallback)
                      <>
                        <FaDownload /> {t('PluginCard.plugin_install')}
                      </>
                    )}
                  </span>
                </DialogButton>
              </div>
              {versions.length > 0 && (
                <div className="deckyStoreCardVersionContainer" style={{ minWidth: '130px' }}>
                  <Dropdown
                    rgOptions={
                      versions.map((version, index) => ({
                        data: index,
                        label: (
                          <div style={{ display: 'flex', alignItems: 'center', gap: '5px' }}>
                            {version.name}
                            {installedPlugin && installedVersionIndex === index ? <FaCheck /> : null}
                          </div>
                        ),
                      })) as SingleDropdownOption[]
                    }
                    menuLabel={t('PluginCard.plugin_version_label') as string}
                    selectedOption={selectedOption}
                    onChange={({ data }) => setSelectedOption(data)}
                  />
                </div>
              )}
            </Focusable>
          </PanelSectionRow>
        </div>
      </div>
    </div>
  );
};

export default PluginCard;
