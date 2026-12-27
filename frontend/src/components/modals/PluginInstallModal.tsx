import { ConfirmModal, Navigation, QuickAccessTab } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { InstallType, InstallTypeTranslationMapping } from '../../plugin';
import { versionFromTag } from '../../sources/sources';
import Checking from './Checking';
import InstallError from './InstallError';
import PluginFacts from './PluginFacts';
import PluginInstallProgress from './PluginInstallProgress';
import { useInstallCheck } from './useInstallCheck';
import WhatsNew from './WhatsNew';

interface PluginInstallModalProps {
  artifact: string;
  version: string;
  requestId: string;
  installType: InstallType;
  disabled?: boolean;
  onOK(): void;
  onCancel(): void;
  closeModal?(): void;
}

const PluginInstallModal: FC<PluginInstallModalProps> = ({
  artifact,
  version,
  requestId,
  installType,
  disabled,
  onOK,
  onCancel,
  closeModal,
}) => {
  const [loading, setLoading] = useState<boolean>(false);
  const [percentage, setPercentage] = useState<number>(0);
  const [downloadInfo, setDownloadInfo] = useState<string | null>(null);
  const { t } = useTranslation();

  function updateDownloadState(percent: number, trans_text: string | undefined, trans_info: Record<string, string>) {
    setPercentage(percent);
    if (trans_text === undefined) {
      setDownloadInfo(null);
    } else {
      setDownloadInfo(t(trans_text, trans_info));
    }
  }

  useEffect(() => {
    DeckyBackend.addEventListener('loader/plugin_download_info', updateDownloadState);
    return () => {
      DeckyBackend.removeEventListener('loader/plugin_download_info', updateDownloadState);
    };
  }, []);

  const installTypeTranslationKey = InstallTypeTranslationMapping[installType];
  const { checks, outside, wait, agree } = useInstallCheck(requestId, [version], closeModal);
  const check = checks?.[0];

  if (check?.error) {
    return (
      <ConfirmModal
        bAlertDialog
        closeModal={closeModal}
        onOK={onCancel}
        onCancel={onCancel}
        strTitle={t('PluginFacts.refused')}
        strOKButtonText={t('PluginFacts.close')}
      >
        <InstallError error={check.error} />
      </ConfirmModal>
    );
  }

  return (
    <ConfirmModal
      bOKDisabled={loading || !check || wait > 0}
      bCancelDisabled={loading} // the install goes on
      closeModal={closeModal}
      onOK={async () => {
        if ((await agree()) === null) {
          await onCancel();
          closeModal?.();
          return;
        }
        setLoading(true);
        await onOK();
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
            // t('PluginInstallModal.install.title')
            // t('PluginInstallModal.reinstall.title')
            // t('PluginInstallModal.update.title')
            // t('PluginInstallModal.downgrade.title')
            // t('PluginInstallModal.overwrite.title')
            // t('PluginInstallModal.install.desc')
            // t('PluginInstallModal.reinstall.desc')
            // t('PluginInstallModal.update.desc')
            // t('PluginInstallModal.downgrade.desc')
            // t('PluginInstallModal.overwrite.desc')
            check
              ? t(`PluginInstallModal.${installTypeTranslationKey}.desc`, {
                  artifact: check.name,
                  // a release's tag, "v1.1.0", as the list of plugins writes it: "1.1.0"
                  version: versionFromTag(check.version ?? version),
                })
              : t(`PluginInstallModal.${installTypeTranslationKey}.title`, { artifact: artifact })
          }
        </div>
      }
      strOKButtonText={
        loading ? (
          <div>
            {
              // IMPORTANT! These comments are not cosmetic and are needed for `extracttext` task to work
              // t('PluginInstallModal.install.button_processing')
              // t('PluginInstallModal.reinstall.button_processing')
              // t('PluginInstallModal.update.button_processing')
              // t('PluginInstallModal.downgrade.button_processing')
              // t('PluginInstallModal.overwrite.button_processing')
              t(`PluginInstallModal.${installTypeTranslationKey}.button_processing`)
            }
          </div>
        ) : (
          <div>
            {
              // IMPORTANT! These comments are not cosmetic and are needed for `extracttext` task to work
              // t('PluginInstallModal.install.button_idle')
              // t('PluginInstallModal.reinstall.button_idle')
              // t('PluginInstallModal.update.button_idle')
              // t('PluginInstallModal.downgrade.button_idle')
              // t('PluginInstallModal.overwrite.button_idle')
              t(`PluginInstallModal.${installTypeTranslationKey}.button_idle`)
            }
            {wait > 0 && ` (${wait})`}
          </div>
        )
      }
    >
      {check ? <PluginFacts info={check} outside={outside(0)} /> : <Checking />}
      {check && installType === InstallType.UPDATE && (
        <WhatsNew
          name={check.name}
          artifact={check.artifact}
          to={check.version ?? version}
          from={check.installed?.version}
        />
      )}
      {disabled && <div style={{ marginTop: '10px' }}>{t('PluginInstallModal.disabled')}</div>}
      {loading && <PluginInstallProgress percentage={percentage} operationText={downloadInfo} />}
    </ConfirmModal>
  );
};

export default PluginInstallModal;
