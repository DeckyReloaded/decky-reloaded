import { ConfirmModal, DialogButton, Focusable, Navigation, QuickAccessTab, showModal } from '@decky/ui';
import { FC, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FaCheck, FaDownload } from 'react-icons/fa';

import { DisabledPlugin, InstallType, InstallTypeTranslationMapping } from '../../plugin';
import { versionFromTag } from '../../sources/sources';
import Checking from './Checking';
import InstallError from './InstallError';
import PluginFacts from './PluginFacts';
import PluginInstallProgress from './PluginInstallProgress';
import { useInstallCheck } from './useInstallCheck';
import { WhatsNewModal } from './WhatsNew';

interface MultiplePluginsInstallModalProps {
  requestId: string;
  requests: { name: string; version: string; install_type: InstallType }[];
  disabledPlugins: DisabledPlugin[];
  onOK(skip: number[]): void | Promise<void>;
  onCancel(): void | Promise<void>;
  closeModal?(): void;
}

// IMPORTANT! Keep in sync with `t(...)` comments below
type TitleTranslationMapping = 'mixed' | (typeof InstallTypeTranslationMapping)[InstallType];

const MultiplePluginsInstallModal: FC<MultiplePluginsInstallModalProps> = ({
  requestId,
  requests,
  disabledPlugins,
  onOK,
  onCancel,
  closeModal,
}) => {
  const [loading, setLoading] = useState<boolean>(false);
  const [percentage, setPercentage] = useState<number>(0);
  const [pluginsCompleted, setPluginsCompleted] = useState<string[]>([]);
  const [pluginInProgress, setInProgress] = useState<string | null>();
  const [downloadInfo, setDownloadInfo] = useState<string | null>(null);
  const { t } = useTranslation();

  const { checks, outside, wait, agree, refused } = useInstallCheck(
    requestId,
    requests.map((r) => r.version),
    closeModal,
  );

  function updateDownloadState(percent: number, trans_text: string | undefined, trans_info: Record<string, string>) {
    setPercentage(percent);
    if (trans_text === undefined) {
      setDownloadInfo(null);
    } else {
      setDownloadInfo(t(trans_text, trans_info));
    }
  }

  function startDownload(name: string) {
    setInProgress(name);
    setPercentage(0);
  }

  function finishDownload(name: string) {
    setPluginsCompleted((list) => [...list, name]);
  }

  useEffect(() => {
    DeckyBackend.addEventListener('loader/plugin_download_info', updateDownloadState);
    DeckyBackend.addEventListener('loader/plugin_download_start', startDownload);
    DeckyBackend.addEventListener('loader/plugin_download_finish', finishDownload);

    return () => {
      DeckyBackend.removeEventListener('loader/plugin_download_info', updateDownloadState);
      DeckyBackend.removeEventListener('loader/plugin_download_start', startDownload);
      DeckyBackend.removeEventListener('loader/plugin_download_finish', finishDownload);
    };
  }, []);

  // used as part of the title translation
  // if we know all operations are of a specific type, we can show so in the title to make decision easier
  const installTypeGrouped = useMemo((): TitleTranslationMapping => {
    if (requests.every(({ install_type }) => install_type === InstallType.INSTALL)) return 'install';
    if (requests.every(({ install_type }) => install_type === InstallType.REINSTALL)) return 'reinstall';
    if (requests.every(({ install_type }) => install_type === InstallType.UPDATE)) return 'update';
    if (requests.every(({ install_type }) => install_type === InstallType.DOWNGRADE)) return 'downgrade';
    if (requests.every(({ install_type }) => install_type === InstallType.OVERWRITE)) return 'overwrite';
    return 'mixed';
  }, [requests]);

  return (
    <ConfirmModal
      bOKDisabled={loading || !checks || wait > 0}
      bCancelDisabled={loading} // the install goes on
      bAlertDialog={refused}
      closeModal={closeModal}
      onOK={async () => {
        if (refused) return onCancel();
        const skip = await agree();
        if (!skip) {
          await onCancel();
          closeModal?.();
          return;
        }
        setLoading(true);
        await onOK(skip);
        setTimeout(() => Navigation.OpenQuickAccessMenu(QuickAccessTab.Decky), 250);
        setTimeout(() => DeckyPluginLoader.checkPluginUpdates(), 1000);
      }}
      onCancel={async () => {
        await onCancel();
      }}
      strTitle={
        <div>
          {
            // IMPORTANT! These comments are not cosmetic and are needed for `extracttext` task to work
            // t('MultiplePluginsInstallModal.title.install', { count: n })
            // t('MultiplePluginsInstallModal.title.reinstall', { count: n })
            // t('MultiplePluginsInstallModal.title.update', { count: n })
            // t('MultiplePluginsInstallModal.title.downgrade', { count: n })
            // t('MultiplePluginsInstallModal.title.overwrite', { count: n })
            // t('MultiplePluginsInstallModal.title.mixed', { count: n })
            refused
              ? t('PluginFacts.refused')
              : t(`MultiplePluginsInstallModal.title.${installTypeGrouped}`, { count: requests.length })
          }
        </div>
      }
      strOKButtonText={
        refused
          ? t('PluginFacts.close')
          : loading
            ? t('MultiplePluginsInstallModal.ok_button.loading')
            : t('MultiplePluginsInstallModal.ok_button.idle') + (wait > 0 ? ` (${wait})` : '')
      }
    >
      <div>
        {checks ? !refused && t('MultiplePluginsInstallModal.confirm') : <Checking />}
        <ul style={{ listStyle: 'none', display: 'flex', flexDirection: 'column', gap: '14px' }}>
          {requests.map(({ name, version, install_type }, i) => {
            const check = checks?.[i];
            const installTypeStr = InstallTypeTranslationMapping[install_type];
            // IMPORTANT! These comments are not cosmetic and are needed for `extracttext` task to work
            // t('MultiplePluginsInstallModal.description.install')
            // t('MultiplePluginsInstallModal.description.reinstall')
            // t('MultiplePluginsInstallModal.description.update')
            // t('MultiplePluginsInstallModal.description.downgrade')
            // t('MultiplePluginsInstallModal.description.overwrite')
            const description = t(`MultiplePluginsInstallModal.description.${installTypeStr}`, {
              name: check?.name || name,
              version: versionFromTag(check?.version ?? version),
            });
            const disabled = disabledPlugins.some((p) => p.name === name);
            return (
              <li key={i}>
                {/* A row takes the focus, so a long list can be read with the D-pad */}
                <Focusable {...{ focusable: true }} style={{ padding: '8px', margin: '-8px' }}>
                  <span>
                    {disabled ? `${description} - ${t('PluginInstallModal.disabled')}` : description}{' '}
                    {(pluginsCompleted.includes(name) && <FaCheck />) || (name === pluginInProgress && <FaDownload />)}
                  </span>
                  {check &&
                    (check.error ? (
                      <InstallError error={check.error} />
                    ) : (
                      <PluginFacts info={check} outside={outside(i)} />
                    ))}
                  {check && !check.error && install_type === InstallType.UPDATE && (
                    <DialogButton
                      style={{ marginTop: '8px', width: 'auto', minWidth: '0', padding: '4px 16px' }}
                      onClick={() =>
                        showModal(
                          <WhatsNewModal
                            name={check.name}
                            artifact={check.artifact}
                            to={check.version ?? version}
                            from={check.installed?.version}
                          />,
                        )
                      }
                    >
                      {t('WhatsNew.header')}
                    </DialogButton>
                  )}
                </Focusable>
              </li>
            );
          })}
        </ul>
        {loading && (
          <PluginInstallProgress
            // when the key changes, react considers this a new component so resets the progress without the smoothing animation
            key={pluginInProgress}
            percentage={percentage}
            operationText={downloadInfo}
          />
        )}
      </div>
    </ConfirmModal>
  );
};

export default MultiplePluginsInstallModal;
